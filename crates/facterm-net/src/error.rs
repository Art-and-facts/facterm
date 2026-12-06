use serde::Serialize;
use std::fmt;

/// Error returned by every fallible operation of this crate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", content = "message", rename_all = "snake_case")]
pub enum NetError {
    /// The caller supplied an invalid argument (host name, URL, size...).
    InvalidInput(String),
    /// The operation did not complete within its time limit.
    Timeout(String),
    /// Socket / process I/O failure.
    Io(String),
    /// The peer answered something we could not understand.
    Protocol(String),
    /// TLS failure (handshake, configuration).
    Tls(String),
    /// No DNS server is known; the user must enter one.
    NoNameservers(String),
    /// A system command could not be run or failed.
    Command(String),
    /// Not available on this platform / configuration.
    Unsupported(String),
}

/// Crate-wide result alias.
pub type Result<T> = std::result::Result<T, NetError>;

impl fmt::Display for NetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NetError::InvalidInput(m) => write!(f, "invalid input: {m}"),
            NetError::Timeout(m) => write!(f, "timed out: {m}"),
            NetError::Io(m) => write!(f, "I/O error: {m}"),
            NetError::Protocol(m) => write!(f, "protocol error: {m}"),
            NetError::Tls(m) => write!(f, "TLS error: {m}"),
            NetError::NoNameservers(m) => write!(f, "no DNS server: {m}"),
            NetError::Command(m) => write!(f, "command failed: {m}"),
            NetError::Unsupported(m) => write!(f, "unsupported: {m}"),
        }
    }
}

impl std::error::Error for NetError {}

impl From<std::io::Error> for NetError {
    fn from(e: std::io::Error) -> Self {
        if e.kind() == std::io::ErrorKind::TimedOut {
            NetError::Timeout(e.to_string())
        } else {
            NetError::Io(e.to_string())
        }
    }
}

impl From<rustls::Error> for NetError {
    fn from(e: rustls::Error) -> Self {
        NetError::Tls(e.to_string())
    }
}
