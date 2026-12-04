//! Who can open a remote desktop, and whether it is usable on this machine.
//!
//! Two kinds: *embedded* providers render inside facterm (VNC, through
//! [`crate::vnc`]); *external* ones launch a system client (RDP, through
//! [`crate::rdp`]).

use crate::rdp::{self, RdpClient};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Protocol {
    Rdp,
    Vnc,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderKind {
    /// facterm draws the remote screen in a pane.
    Embedded,
    /// A separate application window opens.
    External,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Availability {
    Ready,
    /// Not usable; `hint` tells the user what to install.
    Missing {
        hint: String,
    },
}

pub trait RemoteDesktopProvider: Send + Sync {
    fn protocol(&self) -> Protocol;
    fn name(&self) -> String;
    fn kind(&self) -> ProviderKind;
    fn availability(&self) -> Availability;
}

/// The built-in VNC client: always available.
#[derive(Debug, Clone, Copy, Default)]
pub struct BuiltinVnc;

impl RemoteDesktopProvider for BuiltinVnc {
    fn protocol(&self) -> Protocol {
        Protocol::Vnc
    }
    fn name(&self) -> String {
        "facterm VNC".into()
    }
    fn kind(&self) -> ProviderKind {
        ProviderKind::Embedded
    }
    fn availability(&self) -> Availability {
        Availability::Ready
    }
}

/// RDP through the best client found on this system (see
/// [`rdp::detect_clients`]); missing when there is none.
#[derive(Debug, Clone)]
pub struct ExternalRdp {
    pub client: Option<RdpClient>,
}

impl ExternalRdp {
    /// Detect now (runs `--version` / `mdfind`; call off the UI thread).
    pub fn detect() -> Self {
        Self {
            client: rdp::detect_clients().into_iter().next(),
        }
    }
}

impl RemoteDesktopProvider for ExternalRdp {
    fn protocol(&self) -> Protocol {
        Protocol::Rdp
    }
    fn name(&self) -> String {
        match &self.client {
            Some(c) => c.name.clone(),
            None => "RDP client".into(),
        }
    }
    fn kind(&self) -> ProviderKind {
        ProviderKind::External
    }
    fn availability(&self) -> Availability {
        match self.client {
            Some(_) => Availability::Ready,
            None => Availability::Missing {
                hint: rdp::install_hint().into(),
            },
        }
    }
}

/// Every provider, VNC first.
pub fn providers() -> Vec<Box<dyn RemoteDesktopProvider>> {
    vec![Box::new(BuiltinVnc), Box::new(ExternalRdp::detect())]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rdp_missing_has_hint() {
        let p = ExternalRdp { client: None };
        assert_eq!(p.kind(), ProviderKind::External);
        assert!(matches!(p.availability(), Availability::Missing { hint } if !hint.is_empty()));
        assert_eq!(BuiltinVnc.availability(), Availability::Ready);
    }
}
