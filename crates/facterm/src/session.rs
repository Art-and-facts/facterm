//! Owns every pane's live session: spawns transports, feeds their output into
//! the pane's terminal model and tracks connection status.

use facterm_core::files::{FileBackend, Files};
use facterm_core::layout::PaneId;
use facterm_core::transport::{ConnState, Control, Event, TermSize, Transport};
use facterm_term::model::TermModel;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::mpsc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaneStatus {
    Idle,
    Connecting,
    Connected,
    Closed,
    Error(String),
}

/// Most bytes fed to the model per lock, so the UI can render between batches.
const MAX_BATCH: usize = 512 * 1024;

struct Live {
    ctl: mpsc::UnboundedSender<Control>,
    model: Arc<Mutex<TermModel>>,
    status: Arc<Mutex<PaneStatus>>,
    #[allow(dead_code)] // read by the explorer (task 11)
    files: Arc<Mutex<Option<Files>>>,
}

pub struct SessionRuntime {
    rt: tokio::runtime::Handle,
    ctx: egui::Context,
    panes: HashMap<PaneId, Live>,
}

/// A transport that ends at once with `msg` (e.g. a profile that cannot open).
pub fn failed(msg: String) -> Box<dyn Transport> {
    Box::new(Failed(msg))
}

struct Failed(String);

#[async_trait::async_trait]
impl Transport for Failed {
    async fn run(
        self: Box<Self>,
        _size: TermSize,
        _ctl: mpsc::UnboundedReceiver<Control>,
        ev: mpsc::Sender<Event>,
    ) {
        let _ = ev
            .send(Event::Output(
                format!("\x1b[31m{}\x1b[0m\r\n", self.0).into_bytes(),
            ))
            .await;
        let _ = ev
            .send(Event::Exited {
                error: Some(self.0),
            })
            .await;
    }
}

impl SessionRuntime {
    pub fn new(rt: tokio::runtime::Handle, ctx: egui::Context) -> SessionRuntime {
        SessionRuntime {
            rt,
            ctx,
            panes: HashMap::new(),
        }
    }

    /// Start (or restart) `pane` on `transport`.
    pub fn start(&mut self, pane: PaneId, transport: Box<dyn Transport>, size: TermSize) {
        self.close(pane);
        let (ctl_tx, ctl_rx) = mpsc::unbounded_channel::<Control>();
        let (ev_tx, mut ev_rx) = mpsc::channel::<Event>(256);
        let model = Arc::new(Mutex::new(TermModel::new(size)));
        let status = Arc::new(Mutex::new(PaneStatus::Connecting));
        let files = Arc::new(Mutex::new(None));
        self.rt.spawn(transport.run(size.clamped(), ctl_rx, ev_tx));

        let (m, st, fs, ctx, reply) = (
            model.clone(),
            status.clone(),
            files.clone(),
            self.ctx.clone(),
            ctl_tx.clone(),
        );
        self.rt.spawn(async move {
            while let Some(first) = ev_rx.recv().await {
                let mut pending = vec![first];
                // Coalesce whatever is already queued into one model update.
                let mut bytes = 0;
                while bytes < MAX_BATCH {
                    match ev_rx.try_recv() {
                        Ok(e) => {
                            if let Event::Output(b) = &e {
                                bytes += b.len();
                            }
                            pending.push(e);
                        }
                        Err(_) => break,
                    }
                }
                let mut replies = Vec::new();
                {
                    let mut model = m.lock();
                    for e in pending {
                        match e {
                            Event::Output(b) => replies.extend(model.feed(&b)),
                            Event::State(ConnState::Connecting) => {
                                *st.lock() = PaneStatus::Connecting
                            }
                            Event::State(ConnState::Connected) => {
                                *st.lock() = PaneStatus::Connected
                            }
                            Event::Exited { error: None } => *st.lock() = PaneStatus::Closed,
                            Event::Exited { error: Some(e) } => *st.lock() = PaneStatus::Error(e),
                            Event::Files(f) => *fs.lock() = Some(f),
                        }
                    }
                }
                for r in replies {
                    let _ = reply.send(Control::Input(r));
                }
                ctx.request_repaint();
            }
            // Transport gone without an Exited event: treat as closed.
            let mut s = st.lock();
            if matches!(*s, PaneStatus::Connecting | PaneStatus::Connected) {
                *s = PaneStatus::Closed;
            }
            ctx.request_repaint();
        });

        self.panes.insert(
            pane,
            Live {
                ctl: ctl_tx,
                model,
                status,
                files,
            },
        );
    }

    pub fn input(&self, pane: PaneId, bytes: Vec<u8>) {
        if let Some(l) = self.panes.get(&pane) {
            let _ = l.ctl.send(Control::Input(bytes));
        }
    }

    pub fn resize(&self, pane: PaneId, size: TermSize) {
        if let Some(l) = self.panes.get(&pane) {
            l.model.lock().resize(size);
            let _ = l.ctl.send(Control::Resize(size.clamped()));
        }
    }

    /// End the session and forget it; the pane becomes Idle.
    pub fn close(&mut self, pane: PaneId) {
        if let Some(l) = self.panes.remove(&pane) {
            let _ = l.ctl.send(Control::Close);
        }
    }

    pub fn close_all(&mut self) {
        let panes: Vec<PaneId> = self.panes.keys().copied().collect();
        for p in panes {
            self.close(p);
        }
    }

    pub fn status(&self, pane: PaneId) -> PaneStatus {
        self.panes
            .get(&pane)
            .map(|l| l.status.lock().clone())
            .unwrap_or(PaneStatus::Idle)
    }

    pub fn model(&self, pane: PaneId) -> Option<Arc<Mutex<TermModel>>> {
        self.panes.get(&pane).map(|l| l.model.clone())
    }

    /// The pane's file view, once its transport has offered one.
    #[allow(dead_code)] // used by the explorer (task 11)
    pub fn files(&self, pane: PaneId) -> Option<Arc<dyn FileBackend>> {
        self.panes
            .get(&pane)
            .and_then(|l| l.files.lock().as_ref().map(|f| f.0.clone()))
    }

    #[allow(dead_code)] // used by the transfer engine (task 11)
    pub fn runtime(&self) -> tokio::runtime::Handle {
        self.rt.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use facterm_transports::local::LocalTransport;

    fn local() -> Box<dyn Transport> {
        Box::new(LocalTransport::new(None))
    }
    use std::time::{Duration, Instant};

    fn runtime() -> (tokio::runtime::Runtime, SessionRuntime) {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        let sr = SessionRuntime::new(rt.handle().clone(), egui::Context::default());
        (rt, sr)
    }

    fn wait_until(secs: u64, mut f: impl FnMut() -> bool) -> bool {
        let end = Instant::now() + Duration::from_secs(secs);
        while Instant::now() < end {
            if f() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        f()
    }

    const NL: &str = if cfg!(windows) { "\r\n" } else { "\r" };

    #[test]
    fn idle_before_start() {
        let (_rt, sr) = runtime();
        assert_eq!(sr.status(PaneId(1)), PaneStatus::Idle);
        assert!(sr.model(PaneId(1)).is_none());
    }

    #[test]
    fn runtime_echo_updates_model() {
        let (_rt, mut sr) = runtime();
        let pane = PaneId(1);
        sr.start(pane, local(), TermSize::new(100, 30));
        sr.input(pane, format!("echo rt-ok{NL}").into_bytes());
        let model = sr.model(pane).unwrap();
        // Output line (not just the echoed command) must appear: count >= 2.
        assert!(
            wait_until(15, || model.lock().screen_text().matches("rt-ok").count()
                >= 2),
            "{}",
            model.lock().screen_text()
        );
        assert_eq!(sr.status(pane), PaneStatus::Connected);
        sr.close(pane);
    }

    #[test]
    fn runtime_exit_sets_closed() {
        let (_rt, mut sr) = runtime();
        let pane = PaneId(2);
        sr.start(pane, local(), TermSize::default());
        sr.input(pane, format!("exit{NL}").into_bytes());
        assert!(
            wait_until(15, || sr.status(pane) == PaneStatus::Closed),
            "{:?}",
            sr.status(pane)
        );
    }

    #[test]
    fn restart_replaces_session() {
        let (_rt, mut sr) = runtime();
        let pane = PaneId(3);
        sr.start(pane, local(), TermSize::default());
        sr.input(pane, format!("exit{NL}").into_bytes());
        assert!(wait_until(15, || sr.status(pane) == PaneStatus::Closed));
        sr.start(pane, local(), TermSize::default());
        assert!(wait_until(15, || sr.status(pane) == PaneStatus::Connected));
        sr.close(pane);
        assert_eq!(sr.status(pane), PaneStatus::Idle);
    }

    #[cfg(unix)]
    #[test]
    fn replies_are_written_back() {
        let (_rt, mut sr) = runtime();
        let pane = PaneId(4);
        sr.start(pane, local(), TermSize::new(100, 30));
        // The shell asks the terminal for its cursor position; our reply must reach
        // the shell, which then prints what it read back as hex.
        sr.input(
            pane,
            b"printf '\\033[6n'; IFS= read -rs -d R x; printf 'got:%s\\n' \"${x:2}\"\r".to_vec(),
        );
        let model = sr.model(pane).unwrap();
        // The command line itself contains "got:", so look for a line that starts with it.
        let replied = || {
            model
                .lock()
                .screen_text()
                .lines()
                .any(|l| l.starts_with("got:") && l.contains(';'))
        };
        assert!(wait_until(15, replied), "{}", model.lock().screen_text());
        sr.close(pane);
    }

    /// Accepts input only after a delay, then reports how many inputs it got.
    struct SlowCounter;

    #[async_trait::async_trait]
    impl Transport for SlowCounter {
        async fn run(
            self: Box<Self>,
            _size: TermSize,
            mut ctl: mpsc::UnboundedReceiver<Control>,
            ev: mpsc::Sender<Event>,
        ) {
            let _ = ev.send(Event::State(ConnState::Connected)).await;
            tokio::time::sleep(Duration::from_millis(300)).await;
            let mut n = 0;
            while let Some(c) = ctl.recv().await {
                match c {
                    Control::Input(b) if b == b"END" => break,
                    Control::Input(_) => n += 1,
                    Control::Close => return,
                    Control::Resize(_) => {}
                }
            }
            let _ = ev.send(Event::Output(format!("n={n}").into_bytes())).await;
        }
    }

    #[test]
    fn input_burst_is_never_dropped() {
        let (_rt, mut sr) = runtime();
        let pane = PaneId(9);
        sr.start(pane, Box::new(SlowCounter), TermSize::default());
        for _ in 0..1000 {
            sr.input(pane, b"x".to_vec());
        }
        sr.input(pane, b"END".to_vec());
        let model = sr.model(pane).unwrap();
        assert!(
            wait_until(10, || model.lock().screen_text().contains("n=1000")),
            "{:?}",
            model.lock().screen_text()
        );
    }

    struct OffersFiles;

    #[async_trait::async_trait]
    impl Transport for OffersFiles {
        async fn run(
            self: Box<Self>,
            _size: TermSize,
            mut ctl: mpsc::UnboundedReceiver<Control>,
            ev: mpsc::Sender<Event>,
        ) {
            let fs: Arc<dyn FileBackend> = Arc::new(facterm_transports::localfs::LocalFs::new());
            let _ = ev.send(Event::Files(Files(fs))).await;
            while ctl.recv().await.is_some() {}
        }
    }

    #[test]
    fn files_event_is_kept_per_pane() {
        let (_rt, mut sr) = runtime();
        sr.start(PaneId(1), Box::new(OffersFiles), TermSize::default());
        sr.start(PaneId(2), Box::new(SlowCounter), TermSize::default());
        assert!(wait_until(5, || sr.files(PaneId(1)).is_some()));
        assert!(sr.files(PaneId(2)).is_none());
        sr.close(PaneId(1));
        assert!(sr.files(PaneId(1)).is_none());
    }

    #[test]
    fn failed_transport_shows_error() {
        let (_rt, mut sr) = runtime();
        sr.start(PaneId(1), failed("nope".into()), TermSize::default());
        assert!(wait_until(5, || sr.status(PaneId(1))
            == PaneStatus::Error("nope".into())));
        let m = sr.model(PaneId(1)).unwrap();
        assert!(m.lock().screen_text().contains("nope"));
    }
}
