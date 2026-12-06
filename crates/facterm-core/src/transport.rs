//! The contract every session transport (local shell, SSH, Telnet, serial, sim) implements.
//!
//! A transport runs as one async task. The UI sends [`Control`] messages in and
//! receives [`Event`]s out. When the task returns, the session is over.

use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;

/// Terminal size in cells and, when known, pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TermSize {
    pub cols: u16,
    pub rows: u16,
    pub px_w: u16,
    pub px_h: u16,
}

impl TermSize {
    pub const MIN_COLS: u16 = 2;
    pub const MIN_ROWS: u16 = 1;

    pub fn new(cols: u16, rows: u16) -> Self {
        Self {
            cols,
            rows,
            px_w: 0,
            px_h: 0,
        }
    }

    /// The same size with cols/rows raised to at least 2x1, so a hidden or
    /// minimised pane never sends a zero size to a PTY or remote.
    pub fn clamped(self) -> Self {
        Self {
            cols: self.cols.max(Self::MIN_COLS),
            rows: self.rows.max(Self::MIN_ROWS),
            ..self
        }
    }
}

impl Default for TermSize {
    fn default() -> Self {
        Self::new(80, 24)
    }
}

/// UI → transport. Sent on an unbounded channel so input and `Close` are
/// never dropped; transports bound what they queue towards the remote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Control {
    Input(Vec<u8>),
    Resize(TermSize),
    /// Serial BREAK / Telnet IAC BRK (ignored by other transports).
    Break,
    Close,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnState {
    Connecting,
    Connected,
}

/// Transport → UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Output(Vec<u8>),
    State(ConnState),
    /// A file view for this session (SSH sends it once the shell is open).
    Files(crate::files::Files),
    /// The port forwards of this session (SSH sends it once connected).
    Tunnels(crate::tunnel::Tunnels),
    /// The session ended. `error` is `None` for a normal close.
    Exited {
        error: Option<String>,
    },
}

#[async_trait::async_trait]
pub trait Transport: Send + 'static {
    async fn run(
        self: Box<Self>,
        size: TermSize,
        ctl: mpsc::UnboundedReceiver<Control>,
        ev: mpsc::Sender<Event>,
    );
}
