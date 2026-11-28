//! Owns every pane's live session: spawns transports, feeds their output into
//! the pane's terminal model and tracks connection status.

use facterm_core::layout::PaneId;
use facterm_core::profile::{SessionKind, SessionProfile};
use facterm_core::transport::{ConnState, Control, Event, TermSize, Transport};
use facterm_term::model::TermModel;
use facterm_transports::local::LocalTransport;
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
}

pub struct SessionRuntime {
    rt: tokio::runtime::Handle,
    ctx: egui::Context,
    panes: HashMap<PaneId, Live>,
}

fn transport_for(profile: &SessionProfile) -> Box<dyn Transport> {
    match &profile.kind {
        SessionKind::Local { shell } => Box::new(LocalTransport::new(shell.clone())),
        _ => Box::new(Unavailable(format!(
            "{} sessions are not available in this build yet.",
            profile.type_label()
        ))),
    }
}

/// A transport that ends immediately with an error (session types not wired yet).
struct Unavailable(String);

#[async_trait::async_trait]
impl Transport for Unavailable {
    async fn run(
        self: Box<Self>,
        _size: TermSize,
        _ctl: tokio::sync::mpsc::UnboundedReceiver<facterm_core::transport::Control>,
        ev: tokio::sync::mpsc::Sender<facterm_core::transport::Event>,
    ) {
        let _ = ev
            .send(facterm_core::transport::Event::Exited {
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

    /// Start (or restart) the session for `pane`.
    pub fn start(&mut self, pane: PaneId, profile: &SessionProfile, size: TermSize) {
        self.start_transport(pane, transport_for(profile), size);
    }

    /// Start `pane` on an explicit transport.
    pub fn start_transport(&mut self, pane: PaneId, transport: Box<dyn Transport>, size: TermSize) {
        self.close(pane);
        let (ctl_tx, ctl_rx) = mpsc::unbounded_channel::<Control>();
        let (ev_tx, mut ev_rx) = mpsc::channel::<Event>(256);
        let model = Arc::new(Mutex::new(TermModel::new(size)));
        let status = Arc::new(Mutex::new(PaneStatus::Connecting));
        self.rt.spawn(transport.run(size.clamped(), ctl_rx, ev_tx));

        let (m, st, ctx, reply) = (
            model.clone(),
            status.clone(),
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
                            // Kept per pane once the explorer is wired (Task 9).
                            Event::Files(_) => {}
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use facterm_core::profile::SessionProfile;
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
        sr.start(
            pane,
            &SessionProfile::local_default(),
            TermSize::new(100, 30),
        );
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
        sr.start(pane, &SessionProfile::local_default(), TermSize::default());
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
        sr.start(pane, &SessionProfile::local_default(), TermSize::default());
        sr.input(pane, format!("exit{NL}").into_bytes());
        assert!(wait_until(15, || sr.status(pane) == PaneStatus::Closed));
        sr.start(pane, &SessionProfile::local_default(), TermSize::default());
        assert!(wait_until(15, || sr.status(pane) == PaneStatus::Connected));
        sr.close(pane);
        assert_eq!(sr.status(pane), PaneStatus::Idle);
    }

    #[cfg(unix)]
    #[test]
    fn replies_are_written_back() {
        let (_rt, mut sr) = runtime();
        let pane = PaneId(4);
        sr.start(
            pane,
            &SessionProfile::local_default(),
            TermSize::new(100, 30),
        );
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
        sr.start_transport(pane, Box::new(SlowCounter), TermSize::default());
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
}
