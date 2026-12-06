//! Read-only system network tools built on the OS commands.
//!
//! Every command is run with an explicit argument vector (never through a
//! shell), with a time limit and `kill_on_drop`. The target host is checked
//! by [`validate_host`] before it reaches a command line. All output parsers
//! are pure functions (tested with captured samples for each OS); when
//! parsing fails the raw output is still returned.

mod interfaces;
mod mtu;
mod neighbors;
mod ping;
mod routes;
pub(crate) mod run;
mod trace;

pub use crate::util::validate_host;
pub use interfaces::{IfAddr, Interface, InterfaceList, interfaces, parse_windows_interfaces};
pub use mtu::{MtuProbe, MtuReport, mtu_ping_args, mtu_probe};
pub use neighbors::{
    Neighbor, NeighborTable, neighbors, parse_arp_an, parse_arp_windows, parse_ip_neigh_json,
    parse_ndp_an, parse_windows_neighbors_json,
};
pub use ping::{PingReport, PingSummary, parse_ping_summary, ping, ping_args};
pub use routes::{
    Route, RouteTable, parse_ip_route_json, parse_netstat_rn, parse_windows_routes_json, routes,
};
pub use trace::{TraceHop, TraceReport, parse_traceroute, traceroute, traceroute_args};

use serde::Serialize;

/// Operating-system family, used to pick commands and parsers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Os {
    Linux,
    MacOs,
    Bsd,
    Windows,
    Other,
}

impl Os {
    /// The OS this binary was built for.
    pub fn current() -> Os {
        if cfg!(any(target_os = "linux", target_os = "android")) {
            Os::Linux
        } else if cfg!(target_os = "macos") {
            Os::MacOs
        } else if cfg!(any(
            target_os = "freebsd",
            target_os = "openbsd",
            target_os = "netbsd",
            target_os = "dragonfly"
        )) {
            Os::Bsd
        } else if cfg!(windows) {
            Os::Windows
        } else {
            Os::Other
        }
    }
}

/// Normalise a MAC address to lower-case, colon separated, two digits per
/// octet (`0:1b:2-...` forms accepted). Returns `None` for all-zero or
/// unparsable input.
pub fn normalize_mac(s: &str) -> Option<String> {
    let parts: Vec<&str> = s.trim().split([':', '-']).collect();
    if parts.len() != 6 {
        return None;
    }
    let mut out = Vec::with_capacity(6);
    for p in parts {
        if p.is_empty() || p.len() > 2 {
            return None;
        }
        out.push(u8::from_str_radix(p, 16).ok()?);
    }
    if out.iter().all(|b| *b == 0) {
        return None;
    }
    Some(
        out.iter()
            .map(|b| format!("{b:02x}"))
            .collect::<Vec<_>>()
            .join(":"),
    )
}

/// Items of a PowerShell `ConvertTo-Json` output (object or array).
pub(crate) fn json_items(text: &str) -> crate::Result<Vec<serde_json::Value>> {
    let t = text.trim().trim_start_matches('\u{feff}');
    if t.is_empty() {
        return Ok(Vec::new());
    }
    let v: serde_json::Value = serde_json::from_str(t)
        .map_err(|e| crate::NetError::Protocol(format!("invalid JSON from command: {e}")))?;
    Ok(match v {
        serde_json::Value::Array(a) => a,
        serde_json::Value::Null => Vec::new(),
        o => vec![o],
    })
}

pub(crate) fn jstr(v: &serde_json::Value, k: &str) -> Option<String> {
    match v.get(k)? {
        serde_json::Value::String(s) if !s.is_empty() => Some(s.clone()),
        serde_json::Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

pub(crate) fn jnum(v: &serde_json::Value, k: &str) -> Option<u32> {
    match v.get(k)? {
        serde_json::Value::Number(n) => n.as_u64().and_then(|x| u32::try_from(x).ok()),
        serde_json::Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

/// Run a fixed PowerShell script (no user input inside) and return stdout.
#[cfg(windows)]
pub(crate) async fn powershell(script: &str) -> crate::Result<String> {
    let out = run::capture(
        "powershell",
        &["-NoProfile", "-NonInteractive", "-Command", script],
        std::time::Duration::from_secs(20),
    )
    .await?;
    if !out.success() {
        return Err(crate::NetError::Command(format!(
            "PowerShell failed: {}",
            out.stderr.trim()
        )));
    }
    Ok(out.stdout)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn macs() {
        assert_eq!(
            normalize_mac("0:1b:2:a:b:c").as_deref(),
            Some("00:1b:02:0a:0b:0c")
        );
        assert_eq!(
            normalize_mac("AA-BB-CC-DD-EE-FF").as_deref(),
            Some("aa:bb:cc:dd:ee:ff")
        );
        assert_eq!(normalize_mac("00:00:00:00:00:00"), None);
        assert_eq!(normalize_mac("(incomplete)"), None);
        assert_eq!(normalize_mac("1:2:3"), None);
    }
}
