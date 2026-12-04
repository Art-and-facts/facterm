//! Headless SSH connections (no terminal): run commands, keep tunnels open,
//! browse files. Used by the tunnel manager, monitoring, automation and
//! configuration backups. Authentication, jump hosts, proxies and host-key
//! checks are exactly those of interactive sessions; questions (passwords,
//! OTP codes) go to an optional [`Prompter`] or fail with a clear message.

use super::forward::TunnelManager;
use super::{Client, Fail, Hop, HostKeys, Io, Prompter, SshConfig, SshTransport};
use facterm_core::files::Files;
use facterm_core::transport::{Event, TermSize};
use facterm_core::tunnel::Tunnels;
use parking_lot::Mutex;
use russh::ChannelMsg;
use russh::Disconnect;
use russh::client::Handle;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;

/// Largest stdout or stderr kept from one command.
pub const MAX_OUTPUT: usize = 16 * 1024 * 1024;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExecOutput {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    /// `None` when the server sent no exit status (some network devices).
    pub exit: Option<u32>,
    /// Output was cut at [`MAX_OUTPUT`].
    pub truncated: bool,
}

impl ExecOutput {
    pub fn stdout_text(&self) -> String {
        String::from_utf8_lossy(&self.stdout).into_owned()
    }
    pub fn stderr_text(&self) -> String {
        String::from_utf8_lossy(&self.stderr).into_owned()
    }
    pub fn success(&self) -> bool {
        self.exit.is_none_or(|c| c == 0)
    }
}

pub struct SshConnection {
    target: Arc<Handle<Client>>,
    hops: Vec<Hop>,
    tunnels: Arc<TunnelManager>,
    notices: Arc<Mutex<Vec<String>>>,
    label: String,
}

fn strip_ansi(b: &[u8]) -> String {
    let s = String::from_utf8_lossy(b);
    let mut out = String::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            if chars.peek() == Some(&'[') {
                chars.next();
                for d in chars.by_ref() {
                    if d.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
            continue;
        }
        if c != '\r' {
            out.push(c);
        }
    }
    out
}

impl SshConnection {
    /// Connects and authenticates every hop, then the target.
    pub async fn connect(
        cfg: SshConfig,
        host_keys: Arc<dyn HostKeys>,
        prompter: Option<Prompter>,
    ) -> Result<SshConnection, String> {
        let label = format!(
            "{}@{}:{}",
            cfg.target.username, cfg.target.host, cfg.target.port
        );
        let forwards = cfg.forwards.clone();
        let t = SshTransport::new(cfg, host_keys);
        // The control channel stays open for the whole connect: a dropped
        // sender would read as "closed by the user".
        let (_ctl_tx, ctl) = mpsc::unbounded_channel();
        let (ev, mut ev_rx) = mpsc::channel::<Event>(64);
        let notices = Arc::new(Mutex::new(Vec::new()));
        let sink = notices.clone();
        tokio::spawn(async move {
            while let Some(e) = ev_rx.recv().await {
                if let Event::Output(b) = e {
                    let text = strip_ansi(&b);
                    let mut n = sink.lock();
                    for l in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
                        if n.len() < 200 {
                            n.push(l.to_string());
                        }
                    }
                }
            }
        });
        let mut io = Io {
            ctl,
            ev,
            size: TermSize::default(),
            typed_ahead: Default::default(),
            step_limit: t.cfg.auth_timeout.max(t.cfg.connect_timeout),
            step_label: String::new(),
            prompter,
            headless: true,
        };
        let mut hops = match t.connect_all(&mut io).await {
            Ok(h) => h,
            Err(Fail::Closed) => return Err("Connection cancelled.".into()),
            Err(Fail::Msg(m)) => return Err(m),
        };
        let target = hops
            .pop()
            .ok_or_else(|| "No host to connect to.".to_string())?;
        let target = Arc::new(target.handle);
        let tunnels = TunnelManager::new(
            Arc::downgrade(&target),
            tokio::runtime::Handle::current(),
            t.routes.clone(),
        );
        for fw in forwards.into_iter().filter(|f| f.auto_start) {
            use facterm_core::tunnel::TunnelControl;
            tunnels.start(fw);
        }
        Ok(SshConnection {
            target,
            hops,
            tunnels,
            notices,
            label,
        })
    }

    /// `user@host:port` of the target.
    pub fn label(&self) -> &str {
        &self.label
    }

    /// Banners and notes printed while connecting (host key trusted…).
    pub fn notices(&self) -> Vec<String> {
        self.notices.lock().clone()
    }

    pub fn is_closed(&self) -> bool {
        self.target.is_closed()
    }

    pub fn tunnels(&self) -> Tunnels {
        Tunnels(self.tunnels.clone())
    }

    /// The SFTP file view of this connection.
    pub fn files(&self) -> Files {
        Files(Arc::new(crate::sftp::SftpBackend::new(super::sftp_opener(
            Arc::downgrade(&self.target),
        ))))
    }

    /// Runs one command with an `exec` request (no terminal).
    pub async fn exec(&self, command: &str, limit: Duration) -> Result<ExecOutput, String> {
        let run = async {
            let mut ch = self
                .target
                .channel_open_session()
                .await
                .map_err(|e| format!("{}: could not open a channel: {e}", self.label))?;
            ch.exec(true, command)
                .await
                .map_err(|e| format!("{}: the command was refused: {e}", self.label))?;
            let mut out = ExecOutput::default();
            while let Some(m) = ch.wait().await {
                match m {
                    ChannelMsg::Data { data } => {
                        push_capped(&mut out.stdout, &data, &mut out.truncated)
                    }
                    ChannelMsg::ExtendedData { data, .. } => {
                        push_capped(&mut out.stderr, &data, &mut out.truncated)
                    }
                    ChannelMsg::ExitStatus { exit_status } => out.exit = Some(exit_status),
                    ChannelMsg::Failure => {
                        return Err(format!(
                            "{}: the server does not run commands this way (no exec support).",
                            self.label
                        ));
                    }
                    _ => {}
                }
            }
            Ok(out)
        };
        tokio::time::timeout(limit, run).await.map_err(|_| {
            format!(
                "{}: the command did not finish within {} s.",
                self.label,
                limit.as_secs()
            )
        })?
    }

    /// Types `lines` into an interactive shell (for devices without exec
    /// support, or that need `terminal length 0` first) and returns what was
    /// printed. Each line waits until the output has been quiet for `idle`.
    pub async fn shell_script(
        &self,
        lines: &[String],
        idle: Duration,
        limit: Duration,
    ) -> Result<String, String> {
        let run = async {
            let mut ch = self
                .target
                .channel_open_session()
                .await
                .map_err(|e| format!("{}: could not open a channel: {e}", self.label))?;
            ch.request_pty(false, "vt100", 512, 48, 0, 0, &[])
                .await
                .map_err(|e| format!("{}: no terminal: {e}", self.label))?;
            ch.request_shell(true)
                .await
                .map_err(|e| format!("{}: no shell: {e}", self.label))?;
            let mut buf = Vec::new();
            let mut cut = false;
            // Wait for the banner / first prompt.
            drain_until_quiet(&mut ch, &mut buf, &mut cut, idle).await;
            for l in lines {
                ch.data(format!("{l}\n").as_bytes())
                    .await
                    .map_err(|e| format!("{}: {e}", self.label))?;
                drain_until_quiet(&mut ch, &mut buf, &mut cut, idle).await;
            }
            let _ = ch.data(&b"exit\n"[..]).await;
            let _ = ch.eof().await;
            drain_until_quiet(&mut ch, &mut buf, &mut cut, Duration::from_millis(300)).await;
            Ok(strip_ansi(&buf))
        };
        tokio::time::timeout(limit, run).await.map_err(|_| {
            format!(
                "{}: the script did not finish within {} s.",
                self.label,
                limit.as_secs()
            )
        })?
    }

    pub async fn close(&self) {
        use facterm_core::tunnel::TunnelControl;
        for r in self.tunnels.rows() {
            self.tunnels.stop(r.id);
        }
        let _ = self
            .target
            .disconnect(Disconnect::ByApplication, "", "en")
            .await;
        for hop in self.hops.iter().rev() {
            let _ = hop
                .handle
                .disconnect(Disconnect::ByApplication, "", "en")
                .await;
        }
    }
}

fn push_capped(dst: &mut Vec<u8>, data: &[u8], cut: &mut bool) {
    let room = MAX_OUTPUT.saturating_sub(dst.len());
    if data.len() > room {
        *cut = true;
    }
    dst.extend_from_slice(&data[..data.len().min(room)]);
}

async fn drain_until_quiet(
    ch: &mut russh::Channel<russh::client::Msg>,
    buf: &mut Vec<u8>,
    cut: &mut bool,
    idle: Duration,
) {
    loop {
        match tokio::time::timeout(idle, ch.wait()).await {
            Ok(Some(ChannelMsg::Data { data }))
            | Ok(Some(ChannelMsg::ExtendedData { data, .. })) => {
                push_capped(buf, &data, cut);
            }
            Ok(Some(ChannelMsg::Eof | ChannelMsg::Close)) | Ok(None) => return,
            Ok(Some(_)) => {}
            Err(_) => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ansi_and_cr_are_stripped() {
        assert_eq!(strip_ansi(b"\x1b[31mred\x1b[0m\r\nok"), "red\nok");
    }

    #[test]
    fn output_is_capped() {
        let mut v = vec![0u8; MAX_OUTPUT - 2];
        let mut cut = false;
        push_capped(&mut v, b"abcd", &mut cut);
        assert_eq!(v.len(), MAX_OUTPUT);
        assert!(cut);
    }

    #[test]
    fn success_rules() {
        let mut o = ExecOutput::default();
        assert!(o.success(), "no exit status counts as success");
        o.exit = Some(2);
        assert!(!o.success());
    }
}
