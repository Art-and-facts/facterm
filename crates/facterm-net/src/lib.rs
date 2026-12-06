//! Backend of facterm's "Network Toolkit" screen.
//!
//! Every operation is asynchronous (tokio), bounded by a timeout and
//! cancellable by dropping its future (child processes are spawned with
//! `kill_on_drop`, sockets are closed on drop). Nothing here panics on bad
//! input or hostile network data: errors are reported as [`NetError`].
//!
//! Every result type implements [`serde::Serialize`] (JSON export) and the
//! [`Report`] trait which renders a plain-text view (`to_text`).
//!
//! The toolkit is deliberately non-aggressive: one target per call, no port
//! scanning and no raw sockets (ping/traceroute/MTU use the OS commands).

pub mod dns;
mod error;
pub mod http;
pub mod ip;
pub mod sysnet;
pub mod tcp;
pub mod tls;
mod tlsio;
mod util;
pub mod whois;
pub mod x509;

pub use error::{NetError, Result};

/// Common behaviour of every result type: plain-text and JSON export.
pub trait Report: serde::Serialize {
    /// Human readable, plain-text rendering (suitable for "copy"/"export").
    fn to_text(&self) -> String;

    /// Pretty-printed JSON rendering.
    fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_else(|e| format!("{{\"error\":\"{e}\"}}"))
    }
}
