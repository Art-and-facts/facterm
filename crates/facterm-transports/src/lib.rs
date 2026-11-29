//! Session transports: everything that moves bytes between a terminal pane and
//! the outside world.

pub mod local;
pub mod localfs;
pub mod proxy;
pub mod serial;
pub mod sftp;
pub mod shell;
pub mod sim;
pub mod ssh;
pub mod telnet;
pub mod transfers;
