use facterm_core::profile::ProxyKind;
use facterm_transports::proxy::{ProxyTarget, connect, substitute};
use std::net::SocketAddr;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const T: Duration = Duration::from_secs(5);

async fn echo_server() -> SocketAddr {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let a = l.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = l.accept().await {
            tokio::spawn(async move {
                let (mut r, mut w) = s.split();
                let _ = tokio::io::copy(&mut r, &mut w).await;
            });
        }
    });
    a
}

async fn read_n(s: &mut TcpStream, n: usize) -> Vec<u8> {
    let mut b = vec![0u8; n];
    s.read_exact(&mut b).await.unwrap();
    b
}

/// A SOCKS5 proxy; `creds` = required user/password.
async fn socks5(creds: Option<(&'static str, &'static str)>) -> SocketAddr {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let a = l.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = l.accept().await {
            tokio::spawn(async move {
                let hdr = read_n(&mut s, 2).await;
                let methods = read_n(&mut s, hdr[1] as usize).await;
                match creds {
                    Some((u, p)) => {
                        assert!(methods.contains(&2));
                        s.write_all(&[5, 2]).await.unwrap();
                        let v = read_n(&mut s, 2).await;
                        let user = read_n(&mut s, v[1] as usize).await;
                        let pl = read_n(&mut s, 1).await;
                        let pass = read_n(&mut s, pl[0] as usize).await;
                        let ok = user == u.as_bytes() && pass == p.as_bytes();
                        s.write_all(&[1, if ok { 0 } else { 1 }]).await.unwrap();
                        if !ok {
                            return;
                        }
                    }
                    None => s.write_all(&[5, 0]).await.unwrap(),
                }
                let req = read_n(&mut s, 4).await;
                let host = match req[3] {
                    1 => {
                        let b = read_n(&mut s, 4).await;
                        format!("{}.{}.{}.{}", b[0], b[1], b[2], b[3])
                    }
                    3 => {
                        let l = read_n(&mut s, 1).await;
                        String::from_utf8(read_n(&mut s, l[0] as usize).await).unwrap()
                    }
                    _ => panic!("atyp"),
                };
                let pb = read_n(&mut s, 2).await;
                let port = u16::from_be_bytes([pb[0], pb[1]]);
                let host = if host == "echo.test" {
                    "127.0.0.1".to_string()
                } else {
                    host
                };
                match TcpStream::connect((host.as_str(), port)).await {
                    Ok(mut up) => {
                        s.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).await.unwrap();
                        let _ = tokio::io::copy_bidirectional(&mut s, &mut up).await;
                    }
                    Err(_) => {
                        let _ = s.write_all(&[5, 5, 0, 1, 0, 0, 0, 0, 0, 0]).await;
                    }
                }
            });
        }
    });
    a
}

async fn socks4() -> SocketAddr {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let a = l.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = l.accept().await {
            tokio::spawn(async move {
                let h = read_n(&mut s, 8).await;
                let port = u16::from_be_bytes([h[2], h[3]]);
                let mut rest = Vec::new();
                let mut zeros = 0;
                let want = if h[4..7] == [0, 0, 0] && h[7] != 0 {
                    2
                } else {
                    1
                };
                while zeros < want {
                    let b = read_n(&mut s, 1).await[0];
                    if b == 0 {
                        zeros += 1;
                    }
                    rest.push(b);
                }
                let host = if want == 2 {
                    let name: Vec<u8> = rest.split(|b| *b == 0).nth(1).unwrap().to_vec();
                    assert_eq!(name, b"echo.test");
                    "127.0.0.1".to_string()
                } else {
                    format!("{}.{}.{}.{}", h[4], h[5], h[6], h[7])
                };
                let mut up = TcpStream::connect((host.as_str(), port)).await.unwrap();
                s.write_all(&[0, 0x5A, 0, 0, 0, 0, 0, 0]).await.unwrap();
                let _ = tokio::io::copy_bidirectional(&mut s, &mut up).await;
            });
        }
    });
    a
}

/// An HTTP CONNECT proxy requiring `Basic dTpw` (u:p) when `auth`.
async fn http(auth: bool) -> SocketAddr {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let a = l.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = l.accept().await {
            tokio::spawn(async move {
                let mut head = Vec::new();
                while !head.ends_with(b"\r\n\r\n") {
                    head.push(read_n(&mut s, 1).await[0]);
                }
                let head = String::from_utf8(head).unwrap();
                if auth && !head.contains("Proxy-Authorization: Basic dTpw") {
                    let _ = s
                        .write_all(b"HTTP/1.1 407 Proxy Authentication Required\r\n\r\n")
                        .await;
                    return;
                }
                let target = head.split_whitespace().nth(1).unwrap().to_string();
                let mut up = TcpStream::connect(target).await.unwrap();
                s.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
                    .await
                    .unwrap();
                let _ = tokio::io::copy_bidirectional(&mut s, &mut up).await;
            });
        }
    });
    a
}

fn proxy(kind: ProxyKind, a: SocketAddr, user: &str, pass: Option<&str>) -> ProxyTarget {
    ProxyTarget {
        kind,
        host: a.ip().to_string(),
        port: a.port(),
        username: user.into(),
        password: pass.map(str::to_string),
        command: String::new(),
    }
}

async fn ping(mut s: facterm_transports::proxy::BoxStream) {
    s.write_all(b"ping").await.unwrap();
    let mut b = [0u8; 4];
    tokio::time::timeout(T, s.read_exact(&mut b))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&b, b"ping");
}

#[tokio::test]
async fn direct_when_no_proxy() {
    let e = echo_server().await;
    ping(connect("127.0.0.1", e.port(), None, "me", T).await.unwrap()).await;
}

#[tokio::test]
async fn socks5_no_auth() {
    let e = echo_server().await;
    let p = proxy(ProxyKind::Socks5, socks5(None).await, "", None);
    ping(
        connect("echo.test", e.port(), Some(&p), "me", T)
            .await
            .unwrap(),
    )
    .await;
}

#[tokio::test]
async fn socks5_user_pass() {
    let e = echo_server().await;
    let p = proxy(
        ProxyKind::Socks5,
        socks5(Some(("alice", "s3cret"))).await,
        "alice",
        Some("s3cret"),
    );
    ping(
        connect("127.0.0.1", e.port(), Some(&p), "me", T)
            .await
            .unwrap(),
    )
    .await;
}

#[tokio::test]
async fn socks5_bad_password_is_named_error() {
    let e = echo_server().await;
    let a = socks5(Some(("alice", "s3cret"))).await;
    let p = proxy(ProxyKind::Socks5, a, "alice", Some("nope"));
    let err = connect("127.0.0.1", e.port(), Some(&p), "me", T)
        .await
        .err()
        .unwrap();
    assert!(
        err.starts_with(&format!("proxy 127.0.0.1:{}: ", a.port())),
        "{err}"
    );
    assert!(err.contains("rejected the user name or password"), "{err}");
}

#[tokio::test]
async fn socks5_target_refused_is_readable() {
    let a = socks5(None).await;
    let closed = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let p = proxy(ProxyKind::Socks5, a, "", None);
    let err = connect("127.0.0.1", closed, Some(&p), "me", T)
        .await
        .err()
        .unwrap();
    assert!(err.contains("connection refused"), "{err}");
}

#[tokio::test]
async fn socks4a_hostname() {
    let e = echo_server().await;
    let p = proxy(ProxyKind::Socks4, socks4().await, "me", None);
    ping(
        connect("echo.test", e.port(), Some(&p), "me", T)
            .await
            .unwrap(),
    )
    .await;
    ping(
        connect("127.0.0.1", e.port(), Some(&p), "me", T)
            .await
            .unwrap(),
    )
    .await;
}

#[tokio::test]
async fn http_connect_with_basic_auth() {
    let e = echo_server().await;
    let p = proxy(ProxyKind::Http, http(true).await, "u", Some("p"));
    ping(
        connect("127.0.0.1", e.port(), Some(&p), "me", T)
            .await
            .unwrap(),
    )
    .await;
}

#[tokio::test]
async fn http_407_is_readable() {
    let e = echo_server().await;
    let p = proxy(ProxyKind::Http, http(true).await, "", None);
    let err = connect("127.0.0.1", e.port(), Some(&p), "me", T)
        .await
        .err()
        .unwrap();
    assert!(err.contains("needs a user name and password"), "{err}");
}

#[tokio::test]
async fn proxy_refused() {
    let closed = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let p = proxy(ProxyKind::Socks5, closed, "", None);
    let err = connect("h", 22, Some(&p), "me", T).await.err().unwrap();
    assert!(
        err.starts_with(&format!("proxy 127.0.0.1:{}: ", closed.port())),
        "{err}"
    );
}

#[tokio::test]
async fn silent_proxy_times_out() {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let a = l.local_addr().unwrap();
    tokio::spawn(async move {
        let _c = l.accept().await;
        tokio::time::sleep(Duration::from_secs(30)).await;
    });
    let p = proxy(ProxyKind::Socks5, a, "", None);
    let err = connect("h", 22, Some(&p), "me", Duration::from_secs(1))
        .await
        .err()
        .unwrap();
    assert!(err.contains("timed out"), "{err}");
}

#[test]
fn substitution() {
    assert_eq!(
        substitute(
            "nc -X 5 -x proxy:1080 %host %port # %user",
            "10.0.0.1",
            22,
            "admin"
        ),
        "nc -X 5 -x proxy:1080 10.0.0.1 22 # admin"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn command_proxy_echo() {
    let mut p = proxy(ProxyKind::Command, "127.0.0.1:1".parse().unwrap(), "", None);
    p.command = "cat".into();
    ping(connect("h", 22, Some(&p), "me", T).await.unwrap()).await;
}

#[cfg(unix)]
#[tokio::test]
async fn command_exiting_is_error() {
    let mut p = proxy(ProxyKind::Command, "127.0.0.1:1".parse().unwrap(), "", None);
    p.command = "echo no route to %host >&2; exit 3".into();
    let err = connect("10.9.9.9", 22, Some(&p), "me", T)
        .await
        .err()
        .unwrap();
    assert!(err.starts_with("proxy command: "), "{err}");
    assert!(err.contains("no route to 10.9.9.9"), "{err}");
}

#[cfg(unix)]
#[tokio::test]
async fn command_failing_late_reports_its_stderr() {
    let mut p = proxy(ProxyKind::Command, "127.0.0.1:1".parse().unwrap(), "", None);
    p.command = "sleep 0.5; echo bastion: Permission denied >&2; exit 255".into();
    let mut s = connect("h", 22, Some(&p), "me", T).await.unwrap();
    let mut b = [0u8; 16];
    let err = tokio::time::timeout(T, s.read(&mut b))
        .await
        .unwrap()
        .unwrap_err();
    let m = err.to_string();
    assert!(m.starts_with("proxy command"), "{m}");
    assert!(m.contains("bastion: Permission denied"), "{m}");
}

#[cfg(unix)]
#[tokio::test]
async fn command_exiting_cleanly_with_warnings_is_not_an_error() {
    let mut p = proxy(ProxyKind::Command, "127.0.0.1:1".parse().unwrap(), "", None);
    p.command = "sleep 0.3; echo 'Warning: Permanently added host' >&2; exit 0".into();
    let mut s = connect("h", 22, Some(&p), "me", T).await.unwrap();
    let mut b = [0u8; 16];
    let n = tokio::time::timeout(T, s.read(&mut b))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(n, 0, "a clean exit is a normal end of stream");
}
