//! Byte streams to a host, direct or through SOCKS4/4a, SOCKS5, HTTP CONNECT
//! or a local proxy command (stdin/stdout carry the connection).

use base64::Engine;
use facterm_core::profile::ProxyKind;
use std::net::{IpAddr, Ipv4Addr};
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio::net::TcpStream;

pub trait AsyncReadWrite: AsyncRead + AsyncWrite {}
impl<T: AsyncRead + AsyncWrite> AsyncReadWrite for T {}

pub type BoxStream = Box<dyn AsyncReadWrite + Send + Unpin>;

/// A proxy with its credentials resolved.
#[derive(Clone, Default)]
pub struct ProxyTarget {
    pub kind: ProxyKind,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub password: Option<String>,
    pub command: String,
}

impl std::fmt::Debug for ProxyTarget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProxyTarget")
            .field("kind", &self.kind)
            .field("host", &self.host)
            .field("port", &self.port)
            .field("username", &self.username)
            .field("command", &self.command)
            .finish_non_exhaustive()
    }
}

/// Replace `%host`, `%port` and `%user` in a proxy command.
pub fn substitute(command: &str, host: &str, port: u16, user: &str) -> String {
    command
        .replace("%host", host)
        .replace("%port", &port.to_string())
        .replace("%user", user)
}

fn hostport(host: &str, port: u16) -> String {
    if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

/// Connect to `host:port`, through `proxy` if given. `user` is the login
/// name, for `%user` in proxy commands. The whole setup obeys `timeout`.
pub async fn connect(
    host: &str,
    port: u16,
    proxy: Option<&ProxyTarget>,
    user: &str,
    timeout: Duration,
) -> Result<BoxStream, String> {
    let label = match proxy {
        None => String::new(),
        Some(p) if p.kind == ProxyKind::Command => "proxy command: ".to_string(),
        Some(p) => format!("proxy {}: ", hostport(&p.host, p.port)),
    };
    let fut = async {
        match proxy {
            None => {
                let s = TcpStream::connect((host, port))
                    .await
                    .map_err(|e| format!("Could not connect to {}: {e}", hostport(host, port)))?;
                let _ = s.set_nodelay(true);
                Ok(Box::new(s) as BoxStream)
            }
            Some(p) if p.kind == ProxyKind::Command => command(p, host, port, user).await,
            Some(p) => {
                let mut s = TcpStream::connect((p.host.as_str(), p.port))
                    .await
                    .map_err(|e| format!("cannot reach the proxy: {e}"))?;
                let _ = s.set_nodelay(true);
                match p.kind {
                    ProxyKind::Socks5 => socks5(&mut s, p, host, port).await?,
                    ProxyKind::Socks4 => socks4(&mut s, p, host, port).await?,
                    ProxyKind::Http => http_connect(&mut s, p, host, port).await?,
                    ProxyKind::Command => unreachable!("handled above"),
                }
                Ok(Box::new(s) as BoxStream)
            }
        }
    };
    match tokio::time::timeout(timeout, fut).await {
        Ok(Ok(s)) => Ok(s),
        Ok(Err(e)) => Err(format!("{label}{e}")),
        Err(_) => Err(format!(
            "{label}timed out after {} s reaching {}.",
            timeout.as_secs(),
            hostport(host, port)
        )),
    }
}

fn io(e: std::io::Error) -> String {
    format!("the proxy closed the connection ({e})")
}

async fn socks5(s: &mut TcpStream, p: &ProxyTarget, host: &str, port: u16) -> Result<(), String> {
    let with_auth = !p.username.is_empty();
    let greeting: &[u8] = if with_auth { &[5, 2, 0, 2] } else { &[5, 1, 0] };
    s.write_all(greeting).await.map_err(io)?;
    let mut r = [0u8; 2];
    s.read_exact(&mut r).await.map_err(io)?;
    if r[0] != 5 {
        return Err("this is not a SOCKS5 proxy".into());
    }
    match r[1] {
        0 => {}
        2 => {
            let pass = p.password.clone().unwrap_or_default();
            if p.username.len() > 255 || pass.len() > 255 {
                return Err("user name or password too long for SOCKS5".into());
            }
            let mut a = vec![1, p.username.len() as u8];
            a.extend_from_slice(p.username.as_bytes());
            a.push(pass.len() as u8);
            a.extend_from_slice(pass.as_bytes());
            s.write_all(&a).await.map_err(io)?;
            let mut v = [0u8; 2];
            s.read_exact(&mut v).await.map_err(io)?;
            if v[1] != 0 {
                return Err("the proxy rejected the user name or password".into());
            }
        }
        0xFF => {
            return Err(if with_auth {
                "the proxy accepts none of the offered login methods".into()
            } else {
                "the proxy needs a user name and password".into()
            });
        }
        m => return Err(format!("unsupported SOCKS5 login method {m}")),
    }
    let mut req = vec![5, 1, 0];
    match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(ip)) => {
            req.push(1);
            req.extend_from_slice(&ip.octets());
        }
        Ok(IpAddr::V6(ip)) => {
            req.push(4);
            req.extend_from_slice(&ip.octets());
        }
        Err(_) => {
            if host.len() > 255 {
                return Err("host name too long".into());
            }
            req.push(3);
            req.push(host.len() as u8);
            req.extend_from_slice(host.as_bytes());
        }
    }
    req.extend_from_slice(&port.to_be_bytes());
    s.write_all(&req).await.map_err(io)?;
    let mut h = [0u8; 4];
    s.read_exact(&mut h).await.map_err(io)?;
    if h[1] != 0 {
        let why = match h[1] {
            1 => "general failure",
            2 => "not allowed by the proxy's rules",
            3 => "network unreachable",
            4 => "host unreachable",
            5 => "connection refused",
            6 => "TTL expired",
            7 => "command not supported",
            8 => "address type not supported",
            _ => "unknown error",
        };
        return Err(format!("{} via the proxy: {why}", hostport(host, port)));
    }
    let skip = match h[3] {
        1 => 4,
        4 => 16,
        3 => {
            let mut l = [0u8; 1];
            s.read_exact(&mut l).await.map_err(io)?;
            l[0] as usize
        }
        _ => return Err("bad SOCKS5 reply".into()),
    };
    let mut rest = vec![0u8; skip + 2];
    s.read_exact(&mut rest).await.map_err(io)?;
    Ok(())
}

async fn socks4(s: &mut TcpStream, p: &ProxyTarget, host: &str, port: u16) -> Result<(), String> {
    let mut req = vec![4, 1];
    req.extend_from_slice(&port.to_be_bytes());
    let name = match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(ip)) => {
            req.extend_from_slice(&ip.octets());
            None
        }
        Ok(IpAddr::V6(_)) => return Err("SOCKS4 cannot reach IPv6 addresses; use SOCKS5".into()),
        Err(_) => {
            // SOCKS4a: 0.0.0.x plus the name after the user id.
            req.extend_from_slice(&Ipv4Addr::new(0, 0, 0, 1).octets());
            Some(host)
        }
    };
    req.extend_from_slice(p.username.as_bytes());
    req.push(0);
    if let Some(n) = name {
        req.extend_from_slice(n.as_bytes());
        req.push(0);
    }
    s.write_all(&req).await.map_err(io)?;
    let mut r = [0u8; 8];
    s.read_exact(&mut r).await.map_err(io)?;
    match r[1] {
        0x5A => Ok(()),
        0x5B => Err(format!(
            "{} via the proxy: rejected or failed",
            hostport(host, port)
        )),
        0x5C | 0x5D => Err("the proxy could not confirm the user id (identd)".into()),
        c => Err(format!("bad SOCKS4 reply {c:#x}")),
    }
}

async fn http_connect(
    s: &mut TcpStream,
    p: &ProxyTarget,
    host: &str,
    port: u16,
) -> Result<(), String> {
    let target = hostport(host, port);
    let mut req = format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n");
    if !p.username.is_empty() {
        let token = base64::engine::general_purpose::STANDARD.encode(format!(
            "{}:{}",
            p.username,
            p.password.clone().unwrap_or_default()
        ));
        req.push_str(&format!("Proxy-Authorization: Basic {token}\r\n"));
    }
    req.push_str("\r\n");
    s.write_all(req.as_bytes()).await.map_err(io)?;
    let mut head = Vec::new();
    let mut b = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        if head.len() > 16 * 1024 {
            return Err("the proxy's reply is too long".into());
        }
        s.read_exact(&mut b).await.map_err(io)?;
        head.push(b[0]);
    }
    let head = String::from_utf8_lossy(&head);
    let status = head.lines().next().unwrap_or("").trim().to_string();
    let code = status.split_whitespace().nth(1).unwrap_or("");
    match code {
        "200" => Ok(()),
        "407" => Err("the proxy needs a user name and password (407)".into()),
        _ => Err(format!("the proxy refused: {status}")),
    }
}

/// A child process whose stdout is read and stdin written.
struct ChildStream {
    child: tokio::process::Child,
    stdin: tokio::process::ChildStdin,
    stdout: tokio::process::ChildStdout,
    /// The last few KB the command wrote to stderr.
    stderr_tail: std::sync::Arc<std::sync::Mutex<Vec<u8>>>,
    line: String,
}

impl AsyncRead for ChildStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        let before = buf.filled().len();
        let r = Pin::new(&mut self.stdout).poll_read(cx, buf);
        if let Poll::Ready(Ok(())) = &r
            && buf.filled().len() == before
        {
            // End of output: if the command failed, say why.
            // stdout can close a moment before the process is reaped.
            let mut status = self.child.try_wait().ok().flatten();
            for _ in 0..10 {
                if status.is_some() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
                status = self.child.try_wait().ok().flatten();
            }
            let tail = self
                .stderr_tail
                .lock()
                .map(|t| String::from_utf8_lossy(&t).trim().to_string())
                .unwrap_or_default();
            // A clean exit is a normal end even if it printed warnings
            // (`ssh -W` says "Permanently added …").
            let failed = match status {
                Some(s) => !s.success(),
                None => !tail.is_empty(),
            };
            if failed {
                let mut msg = format!("proxy command `{}` ended", self.line);
                if let Some(s) = status {
                    msg.push_str(&format!(" ({s})"));
                }
                if !tail.is_empty() {
                    msg.push_str(&format!(": {tail}"));
                }
                return Poll::Ready(Err(std::io::Error::other(msg)));
            }
        }
        r
    }
}

impl AsyncWrite for ChildStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        Pin::new(&mut self.stdin).poll_write(cx, buf)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.stdin).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.stdin).poll_shutdown(cx)
    }
}

/// The command line run by the platform shell. On Windows the line goes to
/// `cmd /C` untouched (`raw_arg`): Rust's argument quoting would turn
/// `"C:\Program Files\PuTTY\plink.exe" …` into something cmd cannot parse.
fn shell_command(line: &str) -> tokio::process::Command {
    #[cfg(windows)]
    {
        let mut c = tokio::process::Command::new("cmd");
        c.arg("/C").raw_arg(line);
        c
    }
    #[cfg(not(windows))]
    {
        let mut c = tokio::process::Command::new("sh");
        c.arg("-c").arg(line);
        c
    }
}

async fn command(p: &ProxyTarget, host: &str, port: u16, user: &str) -> Result<BoxStream, String> {
    let line = substitute(&p.command, host, port, user);
    if line.trim().is_empty() {
        return Err("no command set".into());
    }
    let mut cmd = shell_command(&line);
    cmd.stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("could not start `{line}`: {e}"))?;
    // A command that fails at once (bad host, missing tool) is reported now.
    tokio::time::sleep(Duration::from_millis(150)).await;
    if let Ok(Some(status)) = child.try_wait() {
        let mut err = String::new();
        if let Some(mut e) = child.stderr.take() {
            let _ = e.read_to_string(&mut err).await;
        }
        let err = err.trim();
        return Err(if err.is_empty() {
            format!("`{line}` exited ({status})")
        } else {
            format!("`{line}` exited ({status}): {err}")
        });
    }
    // Keep reading stderr so a chatty command never blocks on a full pipe;
    // remember its tail to explain a failure later.
    let stderr_tail = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    if let Some(mut e) = child.stderr.take() {
        let tail = stderr_tail.clone();
        tokio::spawn(async move {
            let mut chunk = [0u8; 4096];
            while let Ok(n) = e.read(&mut chunk).await {
                if n == 0 {
                    break;
                }
                if let Ok(mut t) = tail.lock() {
                    t.extend_from_slice(&chunk[..n]);
                    let excess = t.len().saturating_sub(4096);
                    t.drain(..excess);
                }
            }
        });
    }
    let stdin = child.stdin.take().ok_or("no stdin")?;
    let stdout = child.stdout.take().ok_or("no stdout")?;
    Ok(Box::new(ChildStream {
        child,
        stdin,
        stdout,
        stderr_tail,
        line,
    }))
}
