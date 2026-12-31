//! Owns every pane's live session: spawns transports, feeds their output into
//! the pane's terminal model and tracks connection status.

use facterm_core::files::{FileBackend, Files};
use facterm_core::layout::PaneId;
use facterm_core::transport::{ConnState, Control, Event, TermSize, Transport};
use facterm_term::model::TermModel;
use facterm_term::palette::Palette;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::sync::mpsc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaneStatus {
    Idle,
    Connecting,
    Connected,
    Closed,
    Error(String),
}

impl PaneStatus {
    /// The state as agents read it. Part of the connector's interface: the
    /// wording on screen is `statusbar::status_word`.
    pub fn name(&self) -> &'static str {
        match self {
            PaneStatus::Idle => "idle",
            PaneStatus::Connecting => "connecting",
            PaneStatus::Connected => "connected",
            PaneStatus::Closed => "closed",
            PaneStatus::Error(_) => "error",
        }
    }
}

/// Most bytes fed to the model per lock, so the UI can render between batches.
const MAX_BATCH: usize = 512 * 1024;

struct Live {
    ctl: mpsc::UnboundedSender<Control>,
    model: Arc<Mutex<TermModel>>,
    status: Arc<Mutex<PaneStatus>>,
    files: Arc<Mutex<Option<Files>>>,
    tunnels: Arc<Mutex<Option<facterm_core::tunnel::Tunnels>>>,
    /// Output bytes received so far.
    output: Arc<AtomicU64>,
}

pub struct SessionRuntime {
    rt: tokio::runtime::Handle,
    ctx: egui::Context,
    palette: Palette,
    panes: HashMap<PaneId, Live>,
    notices: Arc<Mutex<Vec<String>>>,
}

/// Where a session's output is logged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogTarget {
    pub path: std::path::PathBuf,
    pub timestamps: bool,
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
            palette: facterm_term::palette::DARK,
            panes: HashMap::new(),
            notices: Arc::new(Mutex::new(Vec::new())),
        }
    }

    /// The colours of every terminal, also of those not on screen: the
    /// overview draws them, and their programs may ask for them.
    pub fn set_palette(&mut self, p: Palette) {
        if self.palette != p {
            self.palette = p;
            for live in self.panes.values() {
                live.model.lock().set_palette(p);
            }
        }
    }

    /// Start (or restart) `pane` on `transport`, without a log (tests).
    #[cfg(test)]
    pub fn start(&mut self, pane: PaneId, transport: Box<dyn Transport>, size: TermSize) {
        self.start_logged(pane, transport, size, None);
    }

    /// Like [`SessionRuntime::start`], also writing output to `log`.
    pub fn start_logged(
        &mut self,
        pane: PaneId,
        transport: Box<dyn Transport>,
        size: TermSize,
        log: Option<LogTarget>,
    ) {
        self.close(pane);
        let (ctl_tx, ctl_rx) = mpsc::unbounded_channel::<Control>();
        let (ev_tx, mut ev_rx) = mpsc::channel::<Event>(256);
        let mut model = TermModel::new(size);
        model.set_palette(self.palette);
        let model = Arc::new(Mutex::new(model));
        let status = Arc::new(Mutex::new(PaneStatus::Connecting));
        let files = Arc::new(Mutex::new(None));
        let tunnels = Arc::new(Mutex::new(None));
        self.rt.spawn(transport.run(size.clamped(), ctl_rx, ev_tx));

        let output = Arc::new(AtomicU64::new(0));
        let received = output.clone();
        let tn = tunnels.clone();
        let (m, st, fs, ctx, reply, notices) = (
            model.clone(),
            status.clone(),
            files.clone(),
            self.ctx.clone(),
            ctl_tx.clone(),
            self.notices.clone(),
        );
        self.rt.spawn(async move {
            let mut logger = log.and_then(|t| {
                let opened = t
                    .path
                    .parent()
                    .map_or(Ok(()), std::fs::create_dir_all)
                    .and_then(|_| {
                        std::fs::OpenOptions::new()
                            .create(true)
                            .append(true)
                            .open(&t.path)
                    });
                match opened {
                    Ok(f) => Some(facterm_core::logging::LogWriter::new(Box::new(f), t.timestamps)),
                    Err(e) => {
                        notices.lock().push(format!(
                            "The session log {} could not be written ({e}); logging is off for this pane.",
                            t.path.display()
                        ));
                        ctx.request_repaint();
                        None
                    }
                }
            });
            while let Some(first) = ev_rx.recv().await {
                let mut bytes = match &first {
                    Event::Output(b) => b.len(),
                    _ => 0,
                };
                let mut pending = vec![first];
                // Coalesce whatever is already queued into one model update.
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
                received.fetch_add(bytes as u64, Ordering::Relaxed);
                {
                    let mut model = m.lock();
                    for e in pending {
                        match e {
                            Event::Output(b) => {
                                if let Some(l) = &mut logger
                                    && l.feed(&b).is_err()
                                {
                                    logger = None;
                                    notices.lock().push(
                                        "A session log could not be written (disk full?); logging is off for this pane."
                                            .into(),
                                    );
                                }
                                replies.extend(model.feed(&b))
                            }
                            Event::State(ConnState::Connecting) => {
                                *st.lock() = PaneStatus::Connecting
                            }
                            Event::State(ConnState::Connected) => {
                                *st.lock() = PaneStatus::Connected
                            }
                            Event::Exited { error: None } => *st.lock() = PaneStatus::Closed,
                            Event::Exited { error: Some(e) } => *st.lock() = PaneStatus::Error(e),
                            Event::Files(f) => *fs.lock() = Some(f),
                            Event::Tunnels(t) => *tn.lock() = Some(t),
                        }
                    }
                }
                for r in replies {
                    let _ = reply.send(Control::Input(r));
                }
                // Keep the log file current (readable while the session runs).
                if let Some(l) = &mut logger
                    && l.flush().is_err()
                {
                    logger = None;
                    notices.lock().push(
                        "A session log could not be written (disk full?); logging is off for this pane.".into(),
                    );
                }
                ctx.request_repaint();
            }
            if let Some(l) = &mut logger {
                let _ = l.flush();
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
                tunnels,
                output,
            },
        );
    }

    /// Output bytes `pane` has received since it was started.
    pub fn output(&self, pane: PaneId) -> u64 {
        self.panes
            .get(&pane)
            .map_or(0, |l| l.output.load(Ordering::Relaxed))
    }

    pub fn input(&self, pane: PaneId, bytes: Vec<u8>) {
        if let Some(l) = self.panes.get(&pane) {
            let _ = l.ctl.send(Control::Input(bytes));
        }
    }

    pub fn send_break(&self, pane: PaneId) {
        if let Some(l) = self.panes.get(&pane) {
            let _ = l.ctl.send(Control::Break);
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
    /// Messages for the notice bar (e.g. a log file that stopped working).
    pub fn take_notices(&self) -> Vec<String> {
        std::mem::take(&mut *self.notices.lock())
    }

    pub fn files(&self, pane: PaneId) -> Option<Arc<dyn FileBackend>> {
        self.panes
            .get(&pane)
            .and_then(|l| l.files.lock().as_ref().map(|f| f.0.clone()))
    }

    /// The port forwards of a live SSH pane.
    pub fn tunnels(&self, pane: PaneId) -> Option<facterm_core::tunnel::Tunnels> {
        let l = self.panes.get(&pane)?;
        if matches!(*l.status.lock(), PaneStatus::Connected) {
            l.tunnels.lock().clone()
        } else {
            None
        }
    }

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
                    Control::Resize(_) | Control::Break => {}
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

    struct Says(&'static [u8]);

    #[async_trait::async_trait]
    impl Transport for Says {
        async fn run(
            self: Box<Self>,
            _size: TermSize,
            mut ctl: mpsc::UnboundedReceiver<Control>,
            ev: mpsc::Sender<Event>,
        ) {
            let _ = ev.send(Event::Output(self.0.to_vec())).await;
            while let Some(c) = ctl.recv().await {
                if c == Control::Close {
                    break;
                }
            }
        }
    }

    #[test]
    fn output_is_logged_as_plain_text() {
        let (_rt, mut sr) = runtime();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.log");
        sr.start_logged(
            PaneId(1),
            Box::new(Says(b"\x1b[31mhello\x1b[0m\r\n")),
            TermSize::default(),
            Some(LogTarget {
                path: path.clone(),
                timestamps: false,
            }),
        );
        assert!(wait_until(5, || sr
            .model(PaneId(1))
            .is_some_and(|m| m.lock().screen_text().contains("hello"))));
        sr.close(PaneId(1));
        let nl = if cfg!(windows) { "\r\n" } else { "\n" };
        assert!(wait_until(5, || std::fs::read_to_string(&path)
            .is_ok_and(|t| t == format!("hello{nl}"))));
    }

    #[test]
    fn unwritable_log_is_reported_and_session_continues() {
        let (_rt, mut sr) = runtime();
        let dir = tempfile::tempdir().unwrap();
        // A file where the log folder should be: the folder cannot exist.
        std::fs::write(dir.path().join("blocker"), b"").unwrap();
        let path = dir.path().join("blocker/s.log");
        sr.start_logged(
            PaneId(1),
            Box::new(Says(b"still here\r\n")),
            TermSize::default(),
            Some(LogTarget {
                path,
                timestamps: false,
            }),
        );
        assert!(wait_until(5, || sr
            .model(PaneId(1))
            .is_some_and(|m| m.lock().screen_text().contains("still here"))));
        let n = sr.take_notices();
        assert!(
            n.iter().any(|m| m.contains("could not be written")),
            "{n:?}"
        );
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
