//! A TFTP server (RFC 1350) with option negotiation: blksize (2348), tsize and
//! timeout (2349), windowsize (7440).

pub mod packet;
pub mod server;

pub use server::{ServerConfig, ServerHandle, TftpEvent, TftpState, safe_path};
