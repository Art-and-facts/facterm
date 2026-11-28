//! The TFTP server: one listening socket, one ephemeral socket per transfer.

use crate::packet::{
    ERR_ACCESS, ERR_DISK_FULL, ERR_ILLEGAL, ERR_NOT_FOUND, Opts, Packet, decode, encode,
};
use std::net::SocketAddr;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UdpSocket;
use tokio::sync::{broadcast, watch};

const RETRIES: u32 = 5;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerConfig {
    pub root: PathBuf,
    pub bind: SocketAddr,
    /// Accept uploads (WRQ). Off by default in the app.
    pub allow_write: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TftpState {
    Active,
    Done,
    Error(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TftpEvent {
    pub id: u64,
    pub peer: SocketAddr,
    pub file: String,
    /// True for uploads to this machine.
    pub write: bool,
    pub bytes: u64,
    pub total: Option<u64>,
    pub state: TftpState,
}

pub struct ServerHandle {
    addr: SocketAddr,
    stop: watch::Sender<bool>,
    events: broadcast::Sender<TftpEvent>,
}

impl ServerHandle {
    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    pub fn events(&self) -> broadcast::Receiver<TftpEvent> {
        self.events.subscribe()
    }

    pub fn stop(&self) {
        let _ = self.stop.send(true);
    }
}

impl Drop for ServerHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

/// `name` inside `root`, or `None` if it would escape (`..`, absolute paths,
/// drive letters, NUL bytes, empty names). Backslashes count as separators.
pub fn safe_path(root: &Path, name: &str) -> Option<PathBuf> {
    if name.is_empty() || name.contains('\0') {
        return None;
    }
    let unified = name.replace('\\', "/");
    if unified.starts_with('/') || unified.as_bytes().get(1) == Some(&b':') {
        return None;
    }
    let mut out = root.to_path_buf();
    let mut any = false;
    for part in unified.split('/') {
        match part {
            "" | "." => {}
            ".." => return None,
            p => {
                // Each part must be a plain name on this OS too.
                let mut comps = Path::new(p).components();
                match (comps.next(), comps.next()) {
                    (Some(Component::Normal(c)), None) => out.push(c),
                    _ => return None,
                }
                any = true;
            }
        }
    }
    any.then_some(out)
}

fn bind_error(addr: SocketAddr, e: &std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::PermissionDenied if cfg!(unix) && addr.port() < 1024 => format!(
            "Port {} needs administrator rights on this system. Use a port above 1023 (for example 6969) and point the device at it.",
            addr.port()
        ),
        std::io::ErrorKind::AddrInUse => format!(
            "Port {} is already in use (another TFTP server may be running).",
            addr.port()
        ),
        _ => format!("Could not start the TFTP server on {addr}: {e}"),
    }
}

impl crate::server::ServerConfig {
    /// Start listening. Errors are readable (privileged port, port in use).
    pub async fn start(self) -> Result<ServerHandle, String> {
        let sock = UdpSocket::bind(self.bind)
            .await
            .map_err(|e| bind_error(self.bind, &e))?;
        let addr = sock.local_addr().map_err(|e| e.to_string())?;
        let (stop, mut stopped) = watch::channel(false);
        let (events, _) = broadcast::channel(256);
        let ev = events.clone();
        let cfg = Arc::new(self);
        let ids = Arc::new(AtomicU64::new(1));
        tokio::spawn(async move {
            let mut buf = vec![0u8; 65536];
            loop {
                tokio::select! {
                    _ = stopped.changed() => break,
                    r = sock.recv_from(&mut buf) => {
                        let Ok((n, peer)) = r else { continue };
                        let pkt = decode(&buf[..n]);
                        let (cfg, ev, id) = (cfg.clone(), ev.clone(), ids.fetch_add(1, Ordering::SeqCst));
                        let mut stop_t = stopped.clone();
                        tokio::spawn(async move {
                            tokio::select! {
                                _ = transfer(cfg, peer, pkt, ev, id) => {}
                                _ = stop_t.changed() => {}
                            }
                        });
                    }
                }
            }
        });
        Ok(ServerHandle { addr, stop, events })
    }
}

struct Xfer {
    sock: UdpSocket,
    ev: broadcast::Sender<TftpEvent>,
    event: TftpEvent,
    last_emit: Instant,
}

impl Xfer {
    async fn send(&self, p: &Packet) {
        let _ = self.sock.send(&encode(p)).await;
    }

    async fn fail(&mut self, code: u16, msg: &str) {
        self.send(&Packet::Error {
            code,
            msg: msg.into(),
        })
        .await;
        self.finish(TftpState::Error(msg.into()));
    }

    fn progress(&mut self, force: bool) {
        if force || self.last_emit.elapsed() >= Duration::from_millis(100) {
            self.last_emit = Instant::now();
            let _ = self.ev.send(self.event.clone());
        }
    }

    fn finish(&mut self, state: TftpState) {
        self.event.state = state;
        let _ = self.ev.send(self.event.clone());
    }

    /// Next packet from the peer, or `None` on timeout.
    async fn recv(&self, timeout: Duration) -> Option<Packet> {
        let mut buf = vec![0u8; 65536 + 4];
        match tokio::time::timeout(timeout, self.sock.recv(&mut buf)).await {
            Ok(Ok(n)) => decode(&buf[..n]).ok(),
            _ => None,
        }
    }
}

/// Map a 16-bit block number to the full counter near `base`.
fn unwrap_block(base: u64, b: u16) -> u64 {
    let mut c = (base & !0xFFFF) | u64::from(b);
    if c + 0x8000 < base {
        c += 0x10000;
    } else if c > base + 0x8000 && c >= 0x10000 {
        c -= 0x10000;
    }
    c
}

async fn transfer(
    cfg: Arc<ServerConfig>,
    peer: SocketAddr,
    pkt: Result<Packet, String>,
    ev: broadcast::Sender<TftpEvent>,
    id: u64,
) {
    let local = if cfg.bind.is_ipv4() {
        "0.0.0.0:0"
    } else {
        "[::]:0"
    };
    let Ok(sock) = UdpSocket::bind(local).await else {
        return;
    };
    if sock.connect(peer).await.is_err() {
        return;
    }
    let (file, write, opts_req) = match &pkt {
        Ok(Packet::Rrq { file, opts, .. }) => (file.clone(), false, opts.clone()),
        Ok(Packet::Wrq { file, opts, .. }) => (file.clone(), true, opts.clone()),
        _ => {
            let _ = sock
                .send(&encode(&Packet::Error {
                    code: ERR_ILLEGAL,
                    msg: "Illegal TFTP operation".into(),
                }))
                .await;
            return;
        }
    };
    let mut x = Xfer {
        sock,
        ev,
        event: TftpEvent {
            id,
            peer,
            file: file.clone(),
            write,
            bytes: 0,
            total: None,
            state: TftpState::Active,
        },
        last_emit: Instant::now(),
    };
    let Some(path) = safe_path(&cfg.root, &file) else {
        return x
            .fail(ERR_ACCESS, "Access violation: path outside the TFTP folder")
            .await;
    };
    if write {
        if !cfg.allow_write {
            return x
                .fail(ERR_ACCESS, "Uploads are disabled on this server")
                .await;
        }
        upload(&mut x, &path, &opts_req).await;
    } else {
        download(&mut x, &path, &opts_req).await;
    }
}

async fn download(x: &mut Xfer, path: &Path, req: &[(String, String)]) {
    let mut f = match tokio::fs::File::open(path).await {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return x.fail(ERR_NOT_FOUND, "File not found").await;
        }
        Err(_) => return x.fail(ERR_ACCESS, "Access violation").await,
    };
    let size = match f.metadata().await {
        Ok(m) if m.is_file() => m.len(),
        _ => return x.fail(ERR_NOT_FOUND, "Not a file").await,
    };
    let (o, ack) = Opts::negotiate(req, Some(size));
    x.event.total = Some(size);
    x.progress(true);
    let timeout = Duration::from_secs(o.timeout_secs);
    if !ack.is_empty() {
        // OACK, then the client's ACK 0.
        let mut tries = 0;
        loop {
            x.send(&Packet::Oack { opts: ack.clone() }).await;
            match x.recv(timeout).await {
                Some(Packet::Ack { block: 0 }) => break,
                Some(Packet::Error { msg, .. }) => {
                    return x.finish(TftpState::Error(format!("client refused: {msg}")));
                }
                _ => {
                    tries += 1;
                    if tries > RETRIES {
                        return x.finish(TftpState::Error("client stopped answering".into()));
                    }
                }
            }
        }
    }
    // Blocks 1..=last; the last is shorter than blksize (possibly empty).
    let last = size / o.blksize as u64 + 1;
    let mut cache: std::collections::BTreeMap<u64, Vec<u8>> = std::collections::BTreeMap::new();
    let (mut acked, mut next, mut tries) = (0u64, 1u64, 0u32);
    // One resend deadline: only an advancing ACK pushes it back, so a client
    // repeating an old ACK cannot postpone the resend forever.
    let mut deadline = Instant::now() + timeout;
    while acked < last {
        while next <= last && next <= acked + o.windowsize as u64 {
            if let std::collections::btree_map::Entry::Vacant(slot) = cache.entry(next) {
                let mut data = vec![0u8; o.blksize];
                let mut filled = 0;
                while filled < o.blksize {
                    match f.read(&mut data[filled..]).await {
                        Ok(0) => break,
                        Ok(n) => filled += n,
                        Err(_) => return x.fail(ERR_ACCESS, "Read error").await,
                    }
                }
                data.truncate(filled);
                slot.insert(data);
            }
            let data = cache[&next].clone();
            x.send(&Packet::Data {
                block: (next & 0xFFFF) as u16,
                data,
            })
            .await;
            next += 1;
        }
        let wait = deadline.saturating_duration_since(Instant::now());
        match x.recv(wait).await {
            Some(Packet::Ack { block }) => {
                let b = unwrap_block(acked, block);
                if b > acked && b < next {
                    deadline = Instant::now() + timeout;
                    for k in acked + 1..=b {
                        if let Some(d) = cache.remove(&k) {
                            x.event.bytes += d.len() as u64;
                        }
                    }
                    acked = b;
                    tries = 0;
                    x.progress(false);
                }
            }
            Some(Packet::Error { msg, .. }) => {
                return x.finish(TftpState::Error(format!("client aborted: {msg}")));
            }
            Some(_) => {}
            None => {
                tries += 1;
                if tries > RETRIES {
                    return x.finish(TftpState::Error("client stopped answering".into()));
                }
                next = acked + 1; // resend the window
                deadline = Instant::now() + timeout;
            }
        }
    }
    x.finish(TftpState::Done);
}

async fn upload(x: &mut Xfer, path: &Path, req: &[(String, String)]) {
    let (o, ack) = Opts::negotiate(req, None);
    x.event.total = o.tsize;
    let Some(parent) = path.parent() else {
        return x.fail(ERR_ACCESS, "Access violation").await;
    };
    if !parent.is_dir() {
        return x.fail(ERR_NOT_FOUND, "Folder not found").await;
    }
    let part = path.with_extension(match path.extension() {
        Some(e) => format!("{}.part", e.to_string_lossy()),
        None => "part".into(),
    });
    let mut f = match tokio::fs::File::create(&part).await {
        Ok(f) => f,
        Err(_) => return x.fail(ERR_ACCESS, "Cannot create the file").await,
    };
    x.progress(true);
    let timeout = Duration::from_secs(o.timeout_secs);
    let mut reply = if ack.is_empty() {
        Packet::Ack { block: 0 }
    } else {
        Packet::Oack { opts: ack }
    };
    let (mut got, mut tries) = (0u64, 0u32);
    x.send(&reply).await;
    let mut deadline = Instant::now() + timeout;
    let ok = loop {
        let wait = deadline.saturating_duration_since(Instant::now());
        match x.recv(wait).await {
            Some(Packet::Data { block, data }) => {
                let b = unwrap_block(got, block);
                if b == got + 1 {
                    if f.write_all(&data).await.is_err() {
                        x.send(&Packet::Error {
                            code: ERR_DISK_FULL,
                            msg: "Write error".into(),
                        })
                        .await;
                        break Err("write error (disk full?)".to_string());
                    }
                    got = b;
                    tries = 0;
                    deadline = Instant::now() + timeout;
                    x.event.bytes += data.len() as u64;
                    x.progress(false);
                    let done = data.len() < o.blksize;
                    if done || got % o.windowsize as u64 == 0 {
                        reply = Packet::Ack {
                            block: (got & 0xFFFF) as u16,
                        };
                        x.send(&reply).await;
                    }
                    if done {
                        break Ok(());
                    }
                } else {
                    // Out of order or repeated: confirm what we have.
                    reply = Packet::Ack {
                        block: (got & 0xFFFF) as u16,
                    };
                    x.send(&reply).await;
                }
            }
            Some(Packet::Error { msg, .. }) => break Err(format!("client aborted: {msg}")),
            Some(_) => {}
            None => {
                tries += 1;
                if tries > RETRIES {
                    break Err("client stopped sending".into());
                }
                x.send(&reply).await;
                deadline = Instant::now() + timeout;
            }
        }
    };
    let _ = f.flush().await;
    drop(f);
    match ok {
        Ok(()) => match tokio::fs::rename(&part, path).await {
            Ok(()) => x.finish(TftpState::Done),
            Err(e) => {
                let _ = tokio::fs::remove_file(&part).await;
                x.finish(TftpState::Error(format!("could not save: {e}")));
            }
        },
        Err(e) => {
            let _ = tokio::fs::remove_file(&part).await;
            x.finish(TftpState::Error(e));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_path_refuses_escapes() {
        let root = Path::new("/srv/tftp");
        for bad in [
            "",
            "../x",
            "a/../../x",
            "/etc/passwd",
            "C:\\x",
            "c:x",
            "a\\..\\..\\x",
            "x\0y",
            "..",
            "./..",
        ] {
            assert_eq!(safe_path(root, bad), None, "{bad:?} must be refused");
        }
        assert_eq!(
            safe_path(root, "cfg/rtr1.cfg"),
            Some(root.join("cfg").join("rtr1.cfg"))
        );
        assert_eq!(safe_path(root, "./a"), Some(root.join("a")));
        assert_eq!(
            safe_path(root, "sub\\f.bin"),
            Some(root.join("sub").join("f.bin"))
        );
    }

    #[test]
    fn block_numbers_wrap() {
        assert_eq!(unwrap_block(65535, 0), 65536);
        assert_eq!(unwrap_block(65536, 65535), 65535);
        assert_eq!(unwrap_block(10, 11), 11);
        assert_eq!(unwrap_block(70000, 4465), 70001);
    }
}
