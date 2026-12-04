//! facterm-rdesk: remote desktops.
//!
//! * [`vnc`]: an RFB (RFC 6143) client implemented here. facterm draws its
//!   [`vnc::Framebuffer`]; this crate has no UI code.
//! * [`rdp`]: RDP through the system client (mstsc, Windows App, FreeRDP,
//!   Remmina), launched with a generated `.rdp` file or FreeRDP arguments.
//! * [`provider`]: the small abstraction the app uses to list both.

pub mod keysym;
pub mod provider;
pub mod rdp;
pub mod vnc;

pub use provider::{Availability, Protocol, ProviderKind, RemoteDesktopProvider};
