//! SSH port forwarding on a live connection: local (`-L`), remote (`-R`)
//! and dynamic SOCKS4/5 (`-D`). Listeners bind to loopback unless the forward
//! names another address. Every forward can be stopped and restarted; its
//! state and counters are shared with the UI through [`TunnelControl`].

use super::Client;
use super::socks;
use facterm_core::profile::{ForwardKind, PortForward};
use facterm_core::tunnel::{TunnelControl, TunnelRow, TunnelState};
use parking_lot::Mutex;
use russh::client::Handle;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Weak};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;

/// Counters and state of one forward.
#[derive(Default)]
pub(crate) struct Stats {
    active: AtomicU32,
    total: AtomicU64,
    bytes_in: AtomicU64,
    bytes_out: AtomicU64,
    state: Mutex<Option<TunnelState>>,
    last_error: Mutex<Option<String>>,
}

impl Stats {
    fn set(&self, s: TunnelState) {
        *self.state.lock() = Some(s);
    }
    fn state(&self) -> TunnelState {
        self.state.lock().clone().unwrap_or(TunnelState::Starting)
    }
    fn error(&self, e: impl Into<String>) {
        *self.last_error.lock() = Some(e.into());
    }
}

/// Remote forwards the server may open channels for: (address, port) as
/// requested → where facterm connects them.
pub(crate) type RemoteRoutes = Arc<Mutex<HashMap<(String, u32), Route>>>;

#[derive(Clone)]
pub(crate) struct Route {
    pub host: String,
    pub port: u16,
    pub stats: Arc<Stats>,
}

struct Entry {
    id: u64,
    forward: PortForward,
    stats: Arc<Stats>,
    stop: Option<oneshot::Sender<()>>,
}

pub struct TunnelManager {
    handle: Weak<Handle<Client>>,
    rt: tokio::runtime::Handle,
    routes: RemoteRoutes,
    entries: Mutex<Vec<Entry>>,
    next: AtomicU64,
}

fn loopback_default(addr: &str) -> String {
    if addr.trim().is_empty() {
        "127.0.0.1".into()
    } else {
        addr.trim()
            .trim_start_matches('[')
            .trim_end_matches(']')
            .to_string()
    }
}

/// Copies both ways and adds the byte counts to `stats` (in = towards the
/// local side).
async fn pipe<A, B>(mut local: A, mut remote: B, stats: &Stats)
where
    A: AsyncRead + AsyncWrite + Unpin,
    B: AsyncRead + AsyncWrite + Unpin,
{
    match tokio::io::copy_bidirectional(&mut local, &mut remote).await {
        Ok((out, inn)) => {
            stats.bytes_out.fetch_add(out, Ordering::Relaxed);
            stats.bytes_in.fetch_add(inn, Ordering::Relaxed);
        }
        Err(e) if e.kind() != std::io::ErrorKind::NotConnected => stats.error(e.to_string()),
        Err(_) => {}
    }
}

impl TunnelManager {
    pub(crate) fn new(
        handle: Weak<Handle<Client>>,
        rt: tokio::runtime::Handle,
        routes: RemoteRoutes,
    ) -> Arc<TunnelManager> {
        Arc::new(TunnelManager {
            handle,
            rt,
            routes,
            entries: Mutex::new(Vec::new()),
            next: AtomicU64::new(1),
        })
    }

    fn launch(&self, id: u64, fw: PortForward, stats: Arc<Stats>) -> oneshot::Sender<()> {
        let (stop_tx, stop_rx) = oneshot::channel();
        stats.set(TunnelState::Starting);
        let handle = self.handle.clone();
        let routes = self.routes.clone();
        self.rt.spawn(async move {
            let r = match fw.kind {
                ForwardKind::Local | ForwardKind::Dynamic => {
                    run_listener(handle, fw, stats.clone(), stop_rx).await
                }
                ForwardKind::Remote => run_remote(handle, routes, fw, stats.clone(), stop_rx).await,
            };
            match r {
                Ok(()) => stats.set(TunnelState::Stopped),
                Err(e) => stats.set(TunnelState::Failed(e)),
            }
            let _ = id;
        });
        stop_tx
    }

    /// Stops every forward (the connection is closing).
    pub fn stop_all(&self) {
        for e in self.entries.lock().iter_mut() {
            if let Some(s) = e.stop.take() {
                let _ = s.send(());
            }
        }
    }
}

impl TunnelControl for TunnelManager {
    fn rows(&self) -> Vec<TunnelRow> {
        self.entries
            .lock()
            .iter()
            .map(|e| TunnelRow {
                id: e.id,
                forward: e.forward.clone(),
                state: e.stats.state(),
                active: e.stats.active.load(Ordering::Relaxed),
                total: e.stats.total.load(Ordering::Relaxed),
                bytes_in: e.stats.bytes_in.load(Ordering::Relaxed),
                bytes_out: e.stats.bytes_out.load(Ordering::Relaxed),
                last_error: e.stats.last_error.lock().clone(),
            })
            .collect()
    }

    fn start(&self, forward: PortForward) -> u64 {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let stats = Arc::new(Stats::default());
        let problems = forward.validate();
        let stop = if problems.is_empty() {
            Some(self.launch(id, forward.clone(), stats.clone()))
        } else {
            stats.set(TunnelState::Failed(problems.join(" ")));
            None
        };
        self.entries.lock().push(Entry {
            id,
            forward,
            stats,
            stop,
        });
        id
    }

    fn stop(&self, id: u64) {
        if let Some(e) = self.entries.lock().iter_mut().find(|e| e.id == id)
            && let Some(s) = e.stop.take()
        {
            let _ = s.send(());
        }
    }

    fn restart(&self, id: u64) {
        let mut entries = self.entries.lock();
        let Some(e) = entries.iter_mut().find(|e| e.id == id) else {
            return;
        };
        if let Some(s) = e.stop.take() {
            let _ = s.send(());
        }
        let stats = Arc::new(Stats::default());
        e.stats = stats.clone();
        e.stop = Some(self.launch(id, e.forward.clone(), stats));
    }

    fn forget(&self, id: u64) {
        let mut entries = self.entries.lock();
        if let Some(i) = entries.iter().position(|e| e.id == id) {
            if let Some(s) = entries[i].stop.take() {
                let _ = s.send(());
            }
            entries.remove(i);
        }
    }
}

impl Drop for TunnelManager {
    fn drop(&mut self) {
        self.stop_all();
    }
}

/// Local and dynamic forwards: listen here, open `direct-tcpip` channels.
async fn run_listener(
    handle: Weak<Handle<Client>>,
    fw: PortForward,
    stats: Arc<Stats>,
    mut stop: oneshot::Receiver<()>,
) -> Result<(), String> {
    let bind = loopback_default(&fw.bind_address);
    let listener = TcpListener::bind((bind.as_str(), fw.bind_port))
        .await
        .map_err(|e| format!("cannot listen on {bind}:{}: {e}", fw.bind_port))?;
    let local = listener
        .local_addr()
        .map(|a| a.to_string())
        .unwrap_or_else(|_| format!("{bind}:{}", fw.bind_port));
    stats.set(TunnelState::Listening(local));
    loop {
        let (sock, peer) = tokio::select! {
            _ = &mut stop => return Ok(()),
            r = listener.accept() => r.map_err(|e| format!("accept failed: {e}"))?,
        };
        let Some(h) = handle.upgrade() else {
            return Err("the SSH connection has closed".into());
        };
        let stats = stats.clone();
        let fw = fw.clone();
        tokio::spawn(async move {
            stats.active.fetch_add(1, Ordering::Relaxed);
            stats.total.fetch_add(1, Ordering::Relaxed);
            serve_one(h, sock, peer, &fw, &stats).await;
            stats.active.fetch_sub(1, Ordering::Relaxed);
        });
    }
}

async fn serve_one(
    h: Arc<Handle<Client>>,
    mut sock: TcpStream,
    peer: std::net::SocketAddr,
    fw: &PortForward,
    stats: &Stats,
) {
    let _ = sock.set_nodelay(true);
    let (host, port, socks_version) = if fw.kind == ForwardKind::Dynamic {
        match socks::accept(&mut sock).await {
            Ok(r) => (r.host, r.port, Some(r.version)),
            Err(e) => {
                stats.error(format!("SOCKS from {peer}: {e}"));
                return;
            }
        }
    } else {
        (fw.dest_host.clone(), fw.dest_port, None)
    };
    let ch = h
        .channel_open_direct_tcpip(
            host.clone(),
            u32::from(port),
            peer.ip().to_string(),
            u32::from(peer.port()),
        )
        .await;
    match ch {
        Ok(ch) => {
            if let Some(v) = socks_version
                && socks::answer(&mut sock, v, true).await.is_err()
            {
                return;
            }
            pipe(sock, ch.into_stream(), stats).await;
        }
        Err(e) => {
            if let Some(v) = socks_version {
                let _ = socks::answer(&mut sock, v, false).await;
            }
            stats.error(format!("the server could not open {host}:{port}: {e}"));
        }
    }
}

/// Remote forwards: ask the server to listen; it opens `forwarded-tcpip`
/// channels that `Client` routes back here.
async fn run_remote(
    handle: Weak<Handle<Client>>,
    routes: RemoteRoutes,
    fw: PortForward,
    stats: Arc<Stats>,
    stop: oneshot::Receiver<()>,
) -> Result<(), String> {
    let h = handle
        .upgrade()
        .ok_or_else(|| "the SSH connection has closed".to_string())?;
    let addr = if fw.bind_address.trim().is_empty() {
        "localhost".to_string()
    } else {
        fw.bind_address.trim().to_string()
    };
    let port = h
        .tcpip_forward(addr.clone(), u32::from(fw.bind_port))
        .await
        .map_err(|e| {
            format!(
                "the server refused to listen on {addr}:{}: {e}",
                fw.bind_port
            )
        })?;
    let port = if fw.bind_port == 0 {
        port
    } else {
        u32::from(fw.bind_port)
    };
    routes.lock().insert(
        (addr.clone(), port),
        Route {
            host: fw.dest_host.clone(),
            port: fw.dest_port,
            stats: stats.clone(),
        },
    );
    stats.set(TunnelState::Listening(format!("server {addr}:{port}")));
    drop(h);
    // Wait for stop, or for the connection to go away.
    let mut stop = stop;
    loop {
        tokio::select! {
            _ = &mut stop => break,
            _ = tokio::time::sleep(std::time::Duration::from_secs(2)) => {
                match handle.upgrade() {
                    Some(h) if !h.is_closed() => {}
                    _ => {
                        routes.lock().remove(&(addr.clone(), port));
                        return Err("the SSH connection has closed".into());
                    }
                }
            }
        }
    }
    routes.lock().remove(&(addr.clone(), port));
    if let Some(h) = handle.upgrade() {
        let _ = h.cancel_tcpip_forward(addr, port).await;
    }
    Ok(())
}

/// Serves one `forwarded-tcpip` channel the server opened.
pub(crate) async fn serve_forwarded(route: Route, channel: russh::Channel<russh::client::Msg>) {
    let stats = route.stats.clone();
    stats.active.fetch_add(1, Ordering::Relaxed);
    stats.total.fetch_add(1, Ordering::Relaxed);
    match TcpStream::connect((route.host.as_str(), route.port)).await {
        Ok(sock) => {
            let _ = sock.set_nodelay(true);
            pipe(sock, channel.into_stream(), &stats).await;
        }
        Err(e) => {
            stats.error(format!("{}:{} refused: {e}", route.host, route.port));
            let _ = channel.close().await;
        }
    }
    stats.active.fetch_sub(1, Ordering::Relaxed);
}

/// Pipes an `auth-agent@openssh.com` channel to the local SSH agent.
pub(crate) async fn serve_agent(channel: russh::Channel<russh::client::Msg>) {
    #[cfg(unix)]
    {
        let Some(sock) = std::env::var_os("SSH_AUTH_SOCK").filter(|s| !s.is_empty()) else {
            let _ = channel.close().await;
            return;
        };
        if let Ok(mut s) = tokio::net::UnixStream::connect(sock).await {
            let mut ch = channel.into_stream();
            let _ = tokio::io::copy_bidirectional(&mut s, &mut ch).await;
        }
    }
    #[cfg(windows)]
    {
        use tokio::net::windows::named_pipe::ClientOptions;
        match ClientOptions::new().open(r"\\.\pipe\openssh-ssh-agent") {
            Ok(mut p) => {
                let mut ch = channel.into_stream();
                let _ = tokio::io::copy_bidirectional(&mut p, &mut ch).await;
            }
            Err(_) => {
                let _ = channel.close().await;
            }
        }
    }
}
