//! Port-forward (tunnel) status shared between the SSH engine and the UI.
//! The engine owns the listeners; the UI only reads rows and sends commands
//! through [`TunnelControl`].

use crate::profile::PortForward;
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TunnelState {
    Starting,
    /// Listening on this address (`host:port`, the real port when 0 was asked).
    Listening(String),
    Failed(String),
    Stopped,
}

impl TunnelState {
    pub fn label(&self) -> String {
        match self {
            TunnelState::Starting => "starting".into(),
            TunnelState::Listening(a) => format!("listening on {a}"),
            TunnelState::Failed(e) => format!("failed: {e}"),
            TunnelState::Stopped => "stopped".into(),
        }
    }

    pub fn is_active(&self) -> bool {
        matches!(self, TunnelState::Starting | TunnelState::Listening(_))
    }
}

/// One forward as the UI shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TunnelRow {
    pub id: u64,
    pub forward: PortForward,
    pub state: TunnelState,
    /// Connections open right now / since start.
    pub active: u32,
    pub total: u64,
    pub bytes_in: u64,
    pub bytes_out: u64,
    /// The last per-connection error (refused destination…), if any.
    pub last_error: Option<String>,
}

pub trait TunnelControl: Send + Sync {
    fn rows(&self) -> Vec<TunnelRow>;
    /// Starts a forward on the live connection; returns its id.
    fn start(&self, forward: PortForward) -> u64;
    fn stop(&self, id: u64);
    /// Restarts a stopped or failed forward with its settings.
    fn restart(&self, id: u64);
    /// Removes a stopped forward from the list.
    fn forget(&self, id: u64);
}

/// The tunnels of one live SSH connection.
#[derive(Clone)]
pub struct Tunnels(pub Arc<dyn TunnelControl>);

impl std::fmt::Debug for Tunnels {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Tunnels(..)")
    }
}

impl PartialEq for Tunnels {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for Tunnels {}

/// Human-readable byte count (`1.4 MB`).
pub fn bytes(n: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = n as f64;
    let mut u = 0;
    while v >= 1000.0 && u < UNITS.len() - 1 {
        v /= 1000.0;
        u += 1;
    }
    if u == 0 {
        format!("{n} B")
    } else {
        format!("{v:.1} {}", UNITS[u])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn byte_labels() {
        assert_eq!(bytes(0), "0 B");
        assert_eq!(bytes(999), "999 B");
        assert_eq!(bytes(1500), "1.5 KB");
        assert_eq!(bytes(2_000_000_000), "2.0 GB");
    }

    #[test]
    fn states() {
        assert!(TunnelState::Listening("127.0.0.1:80".into()).is_active());
        assert!(!TunnelState::Failed("x".into()).is_active());
        assert_eq!(TunnelState::Stopped.label(), "stopped");
    }
}
