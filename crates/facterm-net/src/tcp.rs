//! TCP connect probe ("is this port reachable?") for one host and one port.

use crate::util::{ms, resolve};
use crate::{NetError, Report, Result};
use serde::Serialize;
use std::fmt::Write as _;
use std::net::{IpAddr, SocketAddr};
use std::time::{Duration, Instant};
use tokio::net::TcpStream;

/// At most this many resolved addresses are tried.
const MAX_ADDRESSES: usize = 16;

/// Outcome of one connection attempt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "outcome", content = "detail", rename_all = "snake_case")]
pub enum ConnectOutcome {
    Connected,
    /// RST received: host reachable, nothing listening.
    Refused,
    /// No answer within the time limit (filtered / dropped).
    Timeout,
    /// No route / host or network unreachable (ICMP or local routing).
    Unreachable(String),
    Other(String),
}

impl ConnectOutcome {
    pub fn label(&self) -> String {
        match self {
            ConnectOutcome::Connected => "open (connected)".into(),
            ConnectOutcome::Refused => "closed (connection refused)".into(),
            ConnectOutcome::Timeout => "no answer (timeout / filtered)".into(),
            ConnectOutcome::Unreachable(m) => format!("unreachable ({m})"),
            ConnectOutcome::Other(m) => format!("error ({m})"),
        }
    }
}

/// One attempt to one resolved address.
#[derive(Debug, Clone, Serialize)]
pub struct TcpAttempt {
    pub address: SocketAddr,
    pub outcome: ConnectOutcome,
    pub elapsed_ms: f64,
}

/// Result of [`probe`].
#[derive(Debug, Clone, Serialize)]
pub struct TcpProbe {
    pub host: String,
    pub port: u16,
    pub resolved: Vec<IpAddr>,
    pub resolve_ms: f64,
    pub attempts: Vec<TcpAttempt>,
    /// First address (in resolution order) that accepted the connection.
    pub connected: Option<SocketAddr>,
    pub connect_ms: Option<f64>,
}

impl Report for TcpProbe {
    fn to_text(&self) -> String {
        let mut s = format!("TCP probe {}:{}\n", self.host, self.port);
        let ips: Vec<String> = self.resolved.iter().map(|i| i.to_string()).collect();
        let _ = writeln!(
            s,
            "Resolved ({:.1} ms): {}",
            self.resolve_ms,
            ips.join(", ")
        );
        for a in &self.attempts {
            let _ = writeln!(
                s,
                "  {:<45} {:<35} {:.1} ms",
                a.address.to_string(),
                a.outcome.label(),
                a.elapsed_ms
            );
        }
        match (self.connected, self.connect_ms) {
            (Some(a), Some(t)) => {
                let _ = writeln!(s, "Result: OPEN via {a} in {t:.1} ms");
            }
            _ => {
                let _ = writeln!(s, "Result: no address accepted the connection");
            }
        }
        s
    }
}

/// Classify a connect error.
pub fn classify_error(e: &std::io::Error) -> ConnectOutcome {
    use std::io::ErrorKind as K;
    match e.kind() {
        K::ConnectionRefused => ConnectOutcome::Refused,
        K::TimedOut => ConnectOutcome::Timeout,
        K::HostUnreachable => ConnectOutcome::Unreachable("host unreachable".into()),
        K::NetworkUnreachable => ConnectOutcome::Unreachable("network unreachable".into()),
        K::AddrNotAvailable => ConnectOutcome::Unreachable("address not available".into()),
        _ => {
            #[cfg(unix)]
            if let Some(code) = e.raw_os_error() {
                if code == libc::EHOSTUNREACH {
                    return ConnectOutcome::Unreachable("host unreachable".into());
                }
                if code == libc::ENETUNREACH {
                    return ConnectOutcome::Unreachable("network unreachable".into());
                }
            }
            ConnectOutcome::Other(e.to_string())
        }
    }
}

async fn attempt(addr: SocketAddr, timeout: Duration) -> TcpAttempt {
    let start = Instant::now();
    let outcome = match tokio::time::timeout(timeout, TcpStream::connect(addr)).await {
        Ok(Ok(_stream)) => ConnectOutcome::Connected,
        Ok(Err(e)) => classify_error(&e),
        Err(_) => ConnectOutcome::Timeout,
    };
    TcpAttempt {
        address: addr,
        outcome,
        elapsed_ms: ms(start.elapsed()),
    }
}

/// Resolve `host` and try a TCP connection to every resolved address
/// (IPv4 and IPv6, concurrently, each limited to `timeout`). The connection
/// is closed immediately; no data is sent.
pub async fn probe(host: &str, port: u16, timeout: Duration) -> Result<TcpProbe> {
    if port == 0 {
        return Err(NetError::InvalidInput("port must be 1-65535".into()));
    }
    let host_v = crate::util::validate_host(host)?;
    let start = Instant::now();
    let mut addrs = resolve(&host_v, port, timeout).await?;
    let resolve_ms = ms(start.elapsed());
    addrs.truncate(MAX_ADDRESSES);
    let attempts: Vec<TcpAttempt> = {
        let futs: Vec<_> = addrs.iter().map(|a| attempt(*a, timeout)).collect();
        join_all(futs).await
    };
    let first = attempts
        .iter()
        .find(|a| a.outcome == ConnectOutcome::Connected);
    Ok(TcpProbe {
        host: host_v,
        port,
        resolved: addrs.iter().map(|a| a.ip()).collect(),
        resolve_ms,
        connected: first.map(|a| a.address),
        connect_ms: first.map(|a| a.elapsed_ms),
        attempts,
    })
}

/// Await all futures concurrently, keeping their order. Uses a `JoinSet`
/// so that dropping the caller's future aborts the pending attempts.
async fn join_all<F>(futs: Vec<F>) -> Vec<F::Output>
where
    F: std::future::Future + Send + 'static,
    F::Output: Send + 'static,
{
    let mut set = tokio::task::JoinSet::new();
    let n = futs.len();
    for (i, f) in futs.into_iter().enumerate() {
        set.spawn(async move { (i, f.await) });
    }
    let mut slots: Vec<Option<F::Output>> = (0..n).map(|_| None).collect();
    while let Some(r) = set.join_next().await {
        // A JoinError (panic/cancellation) just leaves the slot empty.
        if let Ok((i, v)) = r {
            slots[i] = Some(v);
        }
    }
    slots.into_iter().flatten().collect()
}
