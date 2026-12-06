//! ARP / NDP neighbour tables.
//!
//! * Linux: `ip -j neigh show` (IPv4 + IPv6, JSON).
//! * macOS / BSD: `arp -an` + `ndp -an`.
//! * Windows: PowerShell `Get-NetNeighbor` as JSON (multicast/broadcast
//!   entries dropped); `arp -a` as a fallback (IPv4 only).

#[cfg(any(unix, windows))]
use super::run;
use super::{json_items, jstr, normalize_mac};
use crate::{Report, Result};
use serde::Serialize;
use std::fmt::Write as _;
use std::net::IpAddr;
#[cfg(any(unix, windows))]
use std::time::Duration;

/// One neighbour entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Neighbor {
    pub ip: String,
    pub mac: Option<String>,
    pub interface: Option<String>,
    pub state: Option<String>,
}

/// Result of [`neighbors`].
#[derive(Debug, Clone, Serialize)]
pub struct NeighborTable {
    pub entries: Vec<Neighbor>,
    pub raw: String,
    pub parsed: bool,
}

impl Report for NeighborTable {
    fn to_text(&self) -> String {
        if !self.parsed {
            return self.raw.clone();
        }
        let mut s = format!(
            "{:<42} {:<18} {:<16} {}\n",
            "Address", "MAC", "Interface", "State"
        );
        for n in &self.entries {
            let _ = writeln!(
                s,
                "{:<42} {:<18} {:<16} {}",
                n.ip,
                n.mac.as_deref().unwrap_or("(incomplete)"),
                n.interface.as_deref().unwrap_or("-"),
                n.state.as_deref().unwrap_or("")
            );
        }
        s
    }
}

fn strip_zone(ip: &str) -> String {
    ip.split('%').next().unwrap_or(ip).to_string()
}

/// Parse `ip -j neigh` output.
pub fn parse_ip_neigh_json(json: &str) -> Result<Vec<Neighbor>> {
    let mut out = Vec::new();
    for n in json_items(json)? {
        let Some(ip) = jstr(&n, "dst") else { continue };
        let state = match n.get("state") {
            Some(serde_json::Value::Array(a)) => {
                let v: Vec<&str> = a.iter().filter_map(|x| x.as_str()).collect();
                (!v.is_empty()).then(|| v.join(","))
            }
            Some(serde_json::Value::String(s)) => Some(s.clone()),
            _ => None,
        };
        out.push(Neighbor {
            ip,
            mac: jstr(&n, "lladdr").and_then(|m| normalize_mac(&m)),
            interface: jstr(&n, "dev"),
            state,
        });
    }
    Ok(out)
}

/// Parse macOS/BSD `arp -an`:
/// `? (192.168.1.1) at 0:11:22:33:44:55 on en0 ifscope [ethernet]`.
pub fn parse_arp_an(text: &str) -> Vec<Neighbor> {
    let mut out = Vec::new();
    for line in text.lines() {
        let (Some(o), Some(c)) = (line.find('('), line.find(')')) else {
            continue;
        };
        if c <= o {
            continue;
        }
        let ip = &line[o + 1..c];
        if ip.parse::<IpAddr>().is_err() {
            continue;
        }
        let toks: Vec<&str> = line[c + 1..].split_whitespace().collect();
        let after = |k: &str| {
            toks.iter()
                .position(|t| *t == k)
                .and_then(|i| toks.get(i + 1))
                .copied()
        };
        let mac_raw = after("at").unwrap_or("");
        let mac = normalize_mac(mac_raw);
        let state = if mac_raw.contains("incomplete") {
            Some("incomplete".to_string())
        } else if toks.contains(&"permanent") {
            Some("permanent".to_string())
        } else {
            None
        };
        out.push(Neighbor {
            ip: ip.to_string(),
            mac,
            interface: after("on").map(str::to_string),
            state,
        });
    }
    out
}

fn ndp_state(s: &str) -> Option<String> {
    Some(
        match s {
            "R" => "reachable",
            "S" => "stale",
            "D" => "delay",
            "P" => "probe",
            "I" => "incomplete",
            "N" => "nostate",
            "W" => "waitdelete",
            _ => return None,
        }
        .to_string(),
    )
}

/// Parse macOS/BSD `ndp -an`.
pub fn parse_ndp_an(text: &str) -> Vec<Neighbor> {
    let mut out = Vec::new();
    for line in text.lines() {
        let toks: Vec<&str> = line.split_whitespace().collect();
        if toks.len() < 3 || toks[0] == "Neighbor" {
            continue;
        }
        let ip = strip_zone(toks[0]);
        if ip.parse::<IpAddr>().is_err() {
            continue;
        }
        let state = toks.get(4).and_then(|s| ndp_state(s)).or_else(|| {
            toks[1]
                .contains("incomplete")
                .then(|| "incomplete".to_string())
        });
        out.push(Neighbor {
            ip,
            mac: normalize_mac(toks[1]),
            interface: Some(toks[2].to_string()),
            state,
        });
    }
    out
}

const BROADCAST_MAC: &str = "ff:ff:ff:ff:ff:ff";

fn is_multicast_or_broadcast(ip: &str) -> bool {
    match ip.parse::<IpAddr>() {
        Ok(IpAddr::V4(v)) => v.is_multicast() || v.is_broadcast(),
        Ok(IpAddr::V6(v)) => v.is_multicast(),
        Err(_) => false,
    }
}

/// Parse PowerShell `Get-NetNeighbor | Select IPAddress,LinkLayerAddress,
/// InterfaceAlias,State | ConvertTo-Json`.
pub fn parse_windows_neighbors_json(json: &str) -> Result<Vec<Neighbor>> {
    let mut out = Vec::new();
    for n in json_items(json)? {
        let Some(ip) = jstr(&n, "IPAddress") else {
            continue;
        };
        let ip = strip_zone(&ip);
        let mac = jstr(&n, "LinkLayerAddress").and_then(|m| normalize_mac(&m));
        if is_multicast_or_broadcast(&ip) || mac.as_deref() == Some(BROADCAST_MAC) {
            continue;
        }
        out.push(Neighbor {
            ip,
            mac,
            interface: jstr(&n, "InterfaceAlias"),
            state: jstr(&n, "State"),
        });
    }
    Ok(out)
}

/// Parse Windows `arp -a` (English or not: only the layout is used).
pub fn parse_arp_windows(text: &str) -> Vec<Neighbor> {
    let mut out = Vec::new();
    let mut iface: Option<String> = None;
    for line in text.lines() {
        let toks: Vec<&str> = line.split_whitespace().collect();
        if toks.len() >= 2 && toks[0].ends_with(':') && toks[1].parse::<IpAddr>().is_ok() {
            // "Interface: 192.168.1.10 --- 0x4"
            iface = Some(toks[1].to_string());
            continue;
        }
        if toks.len() < 2 || toks[0].parse::<IpAddr>().is_err() {
            continue;
        }
        let mac = normalize_mac(toks[1]);
        if is_multicast_or_broadcast(toks[0]) || mac.as_deref() == Some(BROADCAST_MAC) {
            continue;
        }
        out.push(Neighbor {
            ip: toks[0].to_string(),
            mac,
            interface: iface.clone(),
            state: toks.get(2).map(|s| s.to_string()),
        });
    }
    out
}

/// Read the ARP/NDP neighbour table.
pub async fn neighbors() -> Result<NeighborTable> {
    platform().await
}

#[cfg(any(target_os = "linux", target_os = "android"))]
async fn platform() -> Result<NeighborTable> {
    let out = run::capture("ip", &["-j", "neigh", "show"], Duration::from_secs(10)).await?;
    match parse_ip_neigh_json(&out.stdout) {
        Ok(entries) => Ok(NeighborTable {
            entries,
            raw: out.stdout,
            parsed: true,
        }),
        Err(_) => {
            let p = run::capture("ip", &["neigh", "show"], Duration::from_secs(10)).await?;
            Ok(NeighborTable {
                entries: Vec::new(),
                raw: p.stdout,
                parsed: false,
            })
        }
    }
}

#[cfg(all(unix, not(any(target_os = "linux", target_os = "android"))))]
async fn platform() -> Result<NeighborTable> {
    let arp = run::capture("arp", &["-an"], Duration::from_secs(10)).await?;
    // ndp may be missing (or need privileges on some BSDs): IPv4 only then.
    let ndp = run::capture("ndp", &["-an"], Duration::from_secs(10))
        .await
        .map(|o| o.stdout)
        .unwrap_or_default();
    let mut entries = parse_arp_an(&arp.stdout);
    entries.extend(parse_ndp_an(&ndp));
    Ok(NeighborTable {
        parsed: !entries.is_empty() || arp.stdout.trim().is_empty(),
        entries,
        raw: format!("{}\n{}", arp.stdout, ndp),
    })
}

#[cfg(windows)]
async fn platform() -> Result<NeighborTable> {
    let ps = super::powershell(
        "Get-NetNeighbor | Select-Object IPAddress,LinkLayerAddress,InterfaceAlias,@{n='State';e={$_.State.ToString()}} | ConvertTo-Json -Compress",
    )
    .await;
    if let Ok(json) = &ps {
        if let Ok(entries) = parse_windows_neighbors_json(json) {
            return Ok(NeighborTable {
                entries,
                raw: json.clone(),
                parsed: true,
            });
        }
    }
    let out = run::capture("arp", &["-a"], Duration::from_secs(10)).await?;
    let entries = parse_arp_windows(&out.stdout);
    Ok(NeighborTable {
        parsed: !entries.is_empty(),
        entries,
        raw: out.stdout,
    })
}

#[cfg(not(any(unix, windows)))]
async fn platform() -> Result<NeighborTable> {
    Err(crate::NetError::Unsupported(
        "neighbours on this platform".into(),
    ))
}
