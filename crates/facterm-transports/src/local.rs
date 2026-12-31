//! Local shell sessions over a pseudo-terminal (ConPTY on Windows).

use crate::shell::{ShellSpec, default_shell};
use facterm_core::transport::{ConnState, Control, Event, TermSize, Transport};
use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use std::io::{Read, Write};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};

/// Most pending writes to the PTY. When the child stops reading stdin, further
/// input (including terminal replies) is dropped instead of queued forever.
const WRITE_QUEUE_CAP: usize = 256;

/// Bounded, non-blocking queue feeding the PTY writer thread.
pub(crate) struct WriteQueue {
    tx: std::sync::mpsc::SyncSender<Vec<u8>>,
}

impl WriteQueue {
    pub(crate) fn new(cap: usize) -> (WriteQueue, std::sync::mpsc::Receiver<Vec<u8>>) {
        let (tx, rx) = std::sync::mpsc::sync_channel(cap);
        (WriteQueue { tx }, rx)
    }

    /// Queue `bytes`; false (and dropped) when full or the writer is gone.
    pub(crate) fn push(&self, bytes: Vec<u8>) -> bool {
        self.tx.try_send(bytes).is_ok()
    }
}

pub struct LocalTransport {
    shell: Option<String>,
}

impl LocalTransport {
    /// `shell`: program to run, or `None` for the platform default.
    pub fn new(shell: Option<String>) -> LocalTransport {
        LocalTransport { shell }
    }

    fn spec(&self) -> ShellSpec {
        match &self.shell {
            Some(p) if !p.trim().is_empty() => {
                let def = default_shell();
                // Same login flag as the default when the user picks another Unix shell.
                let args = if cfg!(windows) { Vec::new() } else { def.args };
                ShellSpec {
                    program: p.clone(),
                    args,
                }
            }
            _ => default_shell(),
        }
    }
}

fn pty_size(s: TermSize) -> PtySize {
    let s = s.clamped();
    PtySize {
        rows: s.rows,
        cols: s.cols,
        pixel_width: s.px_w,
        pixel_height: s.px_h,
    }
}

#[async_trait::async_trait]
impl Transport for LocalTransport {
    async fn run(
        self: Box<Self>,
        size: TermSize,
        mut ctl: mpsc::UnboundedReceiver<Control>,
        ev: mpsc::Sender<Event>,
    ) {
        let _ = ev.send(Event::State(ConnState::Connecting)).await;
        let spec = self.spec();
        let pty = match native_pty_system().openpty(pty_size(size)) {
            Ok(p) => p,
            Err(e) => {
                let _ = ev
                    .send(Event::Exited {
                        error: Some(format!("Could not open a terminal: {e}")),
                    })
                    .await;
                return;
            }
        };
        let mut cmd = CommandBuilder::new(&spec.program);
        cmd.args(&spec.args);
        if let Some(home) = directories::BaseDirs::new().map(|b| b.home_dir().to_path_buf()) {
            cmd.cwd(home);
        }
        if let Some(lang) = utf8_lang(|k| std::env::var(k).ok()) {
            cmd.env("LANG", lang);
        }
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        cmd.env("TERM_PROGRAM", "facterm");
        let mut child = match pty.slave.spawn_command(cmd) {
            Ok(c) => c,
            Err(e) => {
                let _ = ev
                    .send(Event::Exited {
                        error: Some(format!("Could not start {}: {e}", spec.program)),
                    })
                    .await;
                return;
            }
        };
        drop(pty.slave);
        let master = pty.master;
        let mut killer = child.clone_killer();

        // Child waiter: tells us when the shell exits (ConPTY never EOFs on its own).
        let (exit_tx, mut exit_rx) = oneshot::channel::<()>();
        std::thread::Builder::new()
            .name("pty-wait".into())
            .spawn(move || {
                let _ = child.wait();
                let _ = exit_tx.send(());
            })
            .expect("spawn pty-wait thread");

        // Reader: PTY output → events.
        let (reader_done_tx, reader_done_rx) = oneshot::channel::<()>();
        match master.try_clone_reader() {
            Ok(mut reader) => {
                let ev = ev.clone();
                std::thread::Builder::new()
                    .name("pty-read".into())
                    .spawn(move || {
                        let mut buf = vec![0u8; 64 * 1024];
                        loop {
                            match reader.read(&mut buf) {
                                Ok(0) | Err(_) => break,
                                Ok(n) => {
                                    if ev.blocking_send(Event::Output(buf[..n].to_vec())).is_err() {
                                        break;
                                    }
                                }
                            }
                        }
                        let _ = reader_done_tx.send(());
                    })
                    .expect("spawn pty-read thread");
            }
            Err(e) => {
                let _ = killer.kill();
                let _ = ev
                    .send(Event::Exited {
                        error: Some(format!("Terminal read failed: {e}")),
                    })
                    .await;
                return;
            }
        }

        // Writer: a thread, so a child that stops reading never blocks the runtime.
        let (wtx, wrx) = WriteQueue::new(WRITE_QUEUE_CAP);
        match master.take_writer() {
            Ok(mut writer) => {
                std::thread::Builder::new()
                    .name("pty-write".into())
                    .spawn(move || {
                        while let Ok(bytes) = wrx.recv() {
                            if writer
                                .write_all(&bytes)
                                .and_then(|_| writer.flush())
                                .is_err()
                            {
                                break;
                            }
                        }
                    })
                    .expect("spawn pty-write thread");
            }
            Err(e) => {
                let _ = killer.kill();
                let _ = ev
                    .send(Event::Exited {
                        error: Some(format!("Terminal write failed: {e}")),
                    })
                    .await;
                return;
            }
        }

        let _ = ev.send(Event::State(ConnState::Connected)).await;
        let _ = ev
            .send(Event::Files(facterm_core::files::Files(
                std::sync::Arc::new(crate::localfs::LocalFs::new()),
            )))
            .await;

        let mut child_exited = false;
        loop {
            tokio::select! {
                _ = &mut exit_rx => { child_exited = true; break; }
                msg = ctl.recv() => match msg {
                    Some(Control::Input(bytes)) => { let _ = wtx.push(bytes); }
                    Some(Control::Resize(s)) => { let _ = master.resize(pty_size(s)); }
                    Some(Control::Break) => {}
                    Some(Control::Close) | None => break,
                }
            }
        }

        if !child_exited {
            let _ = killer.kill();
            let _ = tokio::time::timeout(Duration::from_secs(5), &mut exit_rx).await;
        }
        // Closing the master ends the reader on every OS; let it flush what's left.
        drop(wtx);
        close_master_off_runtime(master).await;
        let _ = tokio::time::timeout(Duration::from_secs(2), reader_done_rx).await;
        let _ = ev.send(Event::Exited { error: None }).await;
    }
}

/// Drop the PTY master on its own thread. On Windows this is ClosePseudoConsole,
/// which can block while conhost waits on its output pipe; it must never stall
/// a runtime worker, and the session ends regardless after a few seconds.
async fn close_master_off_runtime(master: Box<dyn portable_pty::MasterPty + Send>) {
    let (done_tx, done_rx) = oneshot::channel::<()>();
    let spawned = std::thread::Builder::new()
        .name("pty-close".into())
        .spawn(move || {
            drop(master);
            let _ = done_tx.send(());
        });
    if spawned.is_ok() {
        let _ = tokio::time::timeout(Duration::from_secs(3), done_rx).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_queue_is_bounded_and_never_blocks() {
        let (q, _rx) = WriteQueue::new(4);
        for _ in 0..4 {
            assert!(q.push(b"\x1b[?1;2c".to_vec()));
        }
        let start = std::time::Instant::now();
        assert!(
            !q.push(b"more".to_vec()),
            "a full queue must refuse, not grow"
        );
        assert!(
            start.elapsed() < Duration::from_millis(50),
            "push must not block"
        );
    }

    #[test]
    fn write_queue_delivers_in_order() {
        let (q, rx) = WriteQueue::new(4);
        q.push(b"a".to_vec());
        q.push(b"b".to_vec());
        assert_eq!(rx.recv().unwrap(), b"a");
        assert_eq!(rx.recv().unwrap(), b"b");
    }
}

/// A UTF-8 `LANG` for the shell when the environment has none. Apps started
/// from the Finder or a desktop launcher get no locale, so shells fall back
/// to the C locale and print accents, box drawing and emoji as `?` or
/// escapes. Returns `None` when a UTF-8 locale is already set.
pub fn utf8_lang(get: impl Fn(&str) -> Option<String>) -> Option<String> {
    for k in ["LC_ALL", "LC_CTYPE", "LANG"] {
        if let Some(v) = get(k).filter(|v| !v.is_empty()) {
            let l = v.to_ascii_lowercase();
            if l.contains("utf-8") || l.contains("utf8") {
                return None;
            }
            // LC_ALL / LC_CTYPE override LANG: only fix LANG if they're unset.
            if k != "LANG" {
                return None;
            }
            break;
        }
    }
    Some(system_utf8_locale().unwrap_or_else(|| {
        if cfg!(target_os = "macos") {
            "en_US.UTF-8"
        } else {
            "C.UTF-8"
        }
        .to_string()
    }))
}

/// The UTF-8 locale facterm's shells run with: the inherited one when it is
/// UTF-8, else the one [`utf8_lang`] picks.
pub fn session_lang() -> Option<String> {
    let get = |k: &str| std::env::var(k).ok();
    for k in ["LC_ALL", "LC_CTYPE", "LANG"] {
        if let Some(v) = get(k).filter(|v| {
            let l = v.to_ascii_lowercase();
            l.contains("utf-8") || l.contains("utf8")
        }) {
            return Some(v);
        }
    }
    utf8_lang(get)
}

/// The user's macOS region as a UTF-8 locale that exists (`fr_FR.UTF-8`).
fn system_utf8_locale() -> Option<String> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    let out = std::process::Command::new("defaults")
        .args(["read", "-g", "AppleLocale"])
        .output()
        .ok()?;
    let raw = String::from_utf8_lossy(&out.stdout);
    let base = raw.trim().split('@').next()?.to_string();
    let name = format!("{base}.UTF-8");
    std::path::Path::new("/usr/share/locale")
        .join(&name)
        .exists()
        .then_some(name)
}

#[cfg(test)]
mod lang_tests {
    use super::utf8_lang;

    fn env<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |k| pairs.iter().find(|p| p.0 == k).map(|p| p.1.to_string())
    }

    #[test]
    fn sets_utf8_only_when_missing() {
        assert!(utf8_lang(env(&[])).unwrap().ends_with("UTF-8"));
        assert!(utf8_lang(env(&[("LANG", "C")])).is_some());
        assert_eq!(utf8_lang(env(&[("LANG", "fr_FR.UTF-8")])), None);
        assert_eq!(utf8_lang(env(&[("LC_ALL", "en_US.utf8")])), None);
        assert_eq!(utf8_lang(env(&[("LC_CTYPE", "C"), ("LANG", "C")])), None);
    }
}
