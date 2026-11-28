use facterm_core::transport::{Control, Event, TermSize, Transport};
use facterm_transports::local::LocalTransport;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

struct Running {
    ctl: mpsc::UnboundedSender<Control>,
    ev: mpsc::Receiver<Event>,
    task: JoinHandle<()>,
    seen: String,
}

fn start() -> Running {
    let (ctl_tx, ctl_rx) = mpsc::unbounded_channel();
    let (ev_tx, ev_rx) = mpsc::channel(256);
    let t: Box<dyn Transport> = Box::new(LocalTransport::new(None));
    let task = tokio::spawn(t.run(TermSize::new(80, 24), ctl_rx, ev_tx));
    Running {
        ctl: ctl_tx,
        ev: ev_rx,
        task,
        seen: String::new(),
    }
}

const NL: &str = if cfg!(windows) { "\r\n" } else { "\r" };

impl Running {
    async fn send_line(&self, line: &str) {
        self.ctl
            .send(Control::Input(format!("{line}{NL}").into_bytes()))
            .unwrap();
    }

    /// Wait until accumulated output contains `needle`.
    async fn wait_output(&mut self, needle: &str, secs: u64) -> bool {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(secs);
        loop {
            if self.seen.contains(needle) {
                return true;
            }
            match tokio::time::timeout_at(deadline, self.ev.recv()).await {
                Ok(Some(Event::Output(b))) => {
                    self.answer_queries(&b);
                    self.seen.push_str(&String::from_utf8_lossy(&b));
                }
                Ok(Some(_)) => {}
                Ok(None) | Err(_) => return false,
            }
        }
    }

    /// Answer cursor-position requests like a real terminal would. ConPTY
    /// (PSEUDOCONSOLE_INHERIT_CURSOR) asks once at startup and blocks the shell
    /// until it gets a reply.
    fn answer_queries(&self, out: &[u8]) {
        if out.windows(4).any(|w| w == b"\x1b[6n") {
            let _ = self.ctl.send(Control::Input(b"\x1b[1;1R".to_vec()));
        }
    }

    /// Wait for Exited; returns its error.
    async fn wait_exit(&mut self, secs: u64) -> Option<Option<String>> {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(secs);
        loop {
            match tokio::time::timeout_at(deadline, self.ev.recv()).await {
                Ok(Some(Event::Exited { error })) => return Some(error),
                Ok(Some(Event::Output(b))) => self.answer_queries(&b),
                Ok(Some(_)) => {}
                Ok(None) | Err(_) => return None,
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn echo_roundtrip() {
    let mut r = start();
    r.send_line("echo facterm-ok").await;
    // The command line itself is echoed too; wait for the output line.
    assert!(r.wait_output("facterm-ok", 15).await, "output: {}", r.seen);
    r.ctl.send(Control::Close).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn exit_emits_exited() {
    let mut r = start();
    r.send_line("exit").await;
    assert_eq!(r.wait_exit(15).await, Some(None));
    // After Exited, the channel closes with no further events.
    let next = tokio::time::timeout(Duration::from_secs(5), r.ev.recv())
        .await
        .unwrap();
    assert!(next.is_none(), "unexpected event after Exited: {next:?}");
    tokio::time::timeout(Duration::from_secs(5), r.task)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn close_kills_child() {
    let mut r = start();
    assert!(r.wait_output("", 1).await);
    r.ctl.send(Control::Close).unwrap();
    assert!(r.wait_exit(10).await.is_some());
    tokio::time::timeout(Duration::from_secs(5), r.task)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn dropping_control_closes_session() {
    let Running {
        ctl, mut ev, task, ..
    } = start();
    drop(ctl);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    let mut exited = false;
    while let Ok(Some(e)) = tokio::time::timeout_at(deadline, ev.recv()).await {
        if matches!(e, Event::Exited { .. }) {
            exited = true;
        }
    }
    assert!(exited);
    tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn resize_zero_is_clamped() {
    let mut r = start();
    r.ctl
        .send(Control::Resize(TermSize {
            cols: 0,
            rows: 0,
            px_w: 0,
            px_h: 0,
        }))
        .unwrap();
    // Back to a usable size: ConPTY re-wraps output at 2 columns, which would
    // split the marker across lines. The point is that size 0 did not kill it.
    r.ctl.send(Control::Resize(TermSize::new(80, 24))).unwrap();
    r.send_line("echo still-alive").await;
    assert!(r.wait_output("still-alive", 15).await, "output: {}", r.seen);
    r.ctl.send(Control::Close).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn bad_shell_reports_error() {
    let (ctl_tx, ctl_rx) = mpsc::unbounded_channel();
    let (ev_tx, mut ev_rx) = mpsc::channel(16);
    let t: Box<dyn Transport> = Box::new(LocalTransport::new(Some(
        "/definitely/not/a/shell-xyz".into(),
    )));
    tokio::spawn(t.run(TermSize::default(), ctl_rx, ev_tx));
    let mut err = None;
    while let Ok(Some(e)) = tokio::time::timeout(Duration::from_secs(10), ev_rx.recv()).await {
        if let Event::Exited { error } = e {
            err = error;
            break;
        }
    }
    assert!(err.is_some(), "expected a spawn error");
    drop(ctl_tx);
}

#[tokio::test(flavor = "multi_thread")]
async fn local_session_offers_local_files() {
    let mut r = start();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    let mut got = None;
    while let Ok(Some(e)) = tokio::time::timeout_at(deadline, r.ev.recv()).await {
        if let Event::Files(f) = e {
            got = Some(f);
            break;
        }
    }
    let info = got.expect("a Files event").0.info().await.unwrap();
    assert_eq!(info.label, facterm_core::files::FsLabel::Local);
    r.ctl.send(Control::Close).unwrap();
}
