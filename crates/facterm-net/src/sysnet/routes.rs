//! Routing table.
//!
//! * Linux: `ip -j route show` and `ip -j -6 route show` (JSON).
//! * macOS / BSD: `netstat -rn`.
//! * Windows: PowerShell `Get-NetRoute` as JSON; `route print` raw output
//!   as a fallback.

#[cfg(any(unix, windows))]
use super::run;
use super::{jnum, json_items, jstr};
use crate::{Report, Result};
use serde::Serialize;
use std::fmt::Write as _;
#[cfg(any(unix, windows))]
use std::time::Duration;

/// One route.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Route {
    /// `inet` or `inet6`.
    pub family: String,
    pub destination: String,
    pub gateway: Option<String>,
    pub interface: Option<String>,
    pub metric: Option<u32>,
    pub flags: Option<String>,
}

/// Result of [`routes`].
#[derive(Debug, Clone, Serialize)]
pub struct RouteTable {
    pub routes: Vec<Route>,
    /// Raw command output (always kept).
    pub raw: String,
    /// False when the output could not be parsed (show `raw`).
    pub parsed: bool,
}

impl Report for RouteTable {
    fn to_text(&self) -> String {
        if !self.parsed {
            return self.raw.clone();
        }
        let mut s = format!(
            "{:<6} {:<44} {:<40} {:<16} {:>7} {}\n",
            "Family", "Destination", "Gateway", "Interface", "Metric", "Flags"
        );
        for r in &self.routes {
            let _ = writeln!(
                s,
                "{:<6} {:<44} {:<40} {:<16} {:>7} {}",
                r.family,
                r.destination,
                r.gateway.as_deref().unwrap_or("-"),
                r.interface.as_deref().unwrap_or("-"),
                r.metric
                    .map(|m| m.to_string())
                    .unwrap_or_else(|| "-".into()),
                r.flags.as_deref().unwrap_or("")
            );
        }
        s
    }
}

/// Parse `ip -j route` output; `family` is `inet` or `inet6`.
pub fn parse_ip_route_json(json: &str, family: &str) -> Result<Vec<Route>> {
    let mut out = Vec::new();
    for r in json_items(json)? {
        let Some(dst) = jstr(&r, "dst") else { continue };
        let mut flags: Vec<String> = Vec::new();
        if let Some(t) = jstr(&r, "type") {
            flags.push(t);
        }
        if let Some(p) = jstr(&r, "protocol") {
            flags.push(format!("proto {p}"));
        }
        if let Some(serde_json::Value::Array(a)) = r.get("flags") {
            flags.extend(a.iter().filter_map(|f| f.as_str().map(str::to_string)));
        }
        out.push(Route {
            family: family.into(),
            destination: dst,
            gateway: jstr(&r, "gateway"),
            interface: jstr(&r, "dev"),
            metric: jnum(&r, "metric"),
            flags: (!flags.is_empty()).then(|| flags.join(",")),
        });
    }
    Ok(out)
}

/// Parse BSD/macOS `netstat -rn` (sections `Internet:` / `Internet6:`).
pub fn parse_netstat_rn(text: &str) -> Vec<Route> {
    let mut out = Vec::new();
    let mut family: Option<&str> = None;
    let mut netif_col: Option<usize> = None;
    let mut flags_col: Option<usize> = None;
    for line in text.lines() {
        let t = line.trim();
        match t {
            "Internet:" => {
                family = Some("inet");
                continue;
            }
            "Internet6:" => {
                family = Some("inet6");
                continue;
            }
            "" => continue,
            _ => {}
        }
        let toks: Vec<&str> = t.split_whitespace().collect();
        if toks.first() == Some(&"Destination") {
            netif_col = toks.iter().position(|c| *c == "Netif" || *c == "Interface");
            flags_col = toks.iter().position(|c| *c == "Flags");
            continue;
        }
        let Some(fam) = family else { continue };
        if toks.len() < 2 {
            continue;
        }
        let gw = toks[1];
        out.push(Route {
            family: fam.into(),
            destination: toks[0].to_string(),
            gateway: (!gw.starts_with("link#")).then(|| gw.to_string()),
            interface: netif_col.and_then(|i| toks.get(i)).map(|s| s.to_string()),
            metric: None,
            flags: flags_col.and_then(|i| toks.get(i)).map(|s| s.to_string()),
        });
    }
    out
}

/// Parse PowerShell `Get-NetRoute | Select DestinationPrefix,NextHop,
/// InterfaceAlias,RouteMetric | ConvertTo-Json`.
pub fn parse_windows_routes_json(json: &str) -> Result<Vec<Route>> {
    let mut out = Vec::new();
    for r in json_items(json)? {
        let Some(dst) = jstr(&r, "DestinationPrefix") else {
            continue;
        };
        let gw = jstr(&r, "NextHop").filter(|g| g != "0.0.0.0" && g != "::");
        out.push(Route {
            family: if dst.contains(':') { "inet6" } else { "inet" }.into(),
            destination: dst,
            gateway: gw,
            interface: jstr(&r, "InterfaceAlias"),
            metric: jnum(&r, "RouteMetric"),
            flags: None,
        });
    }
    Ok(out)
}

/// Read the routing table.
pub async fn routes() -> Result<RouteTable> {
    platform().await
}

#[cfg(any(target_os = "linux", target_os = "android"))]
async fn platform() -> Result<RouteTable> {
    let v4 = run::capture("ip", &["-j", "route", "show"], Duration::from_secs(10)).await?;
    let v6 = run::capture(
        "ip",
        &["-j", "-6", "route", "show"],
        Duration::from_secs(10),
    )
    .await?;
    let raw = format!("{}\n{}", v4.stdout, v6.stdout);
    match (
        parse_ip_route_json(&v4.stdout, "inet"),
        parse_ip_route_json(&v6.stdout, "inet6"),
    ) {
        (Ok(mut a), Ok(b)) => {
            a.extend(b);
            Ok(RouteTable {
                routes: a,
                raw,
                parsed: true,
            })
        }
        _ => {
            // Very old iproute2 without -j: show plain output.
            let p = run::capture("ip", &["route", "show"], Duration::from_secs(10)).await?;
            Ok(RouteTable {
                routes: Vec::new(),
                raw: p.stdout,
                parsed: false,
            })
        }
    }
}

#[cfg(all(unix, not(any(target_os = "linux", target_os = "android"))))]
async fn platform() -> Result<RouteTable> {
    let out = run::capture("netstat", &["-rn"], Duration::from_secs(10)).await?;
    let routes = parse_netstat_rn(&out.stdout);
    Ok(RouteTable {
        parsed: !routes.is_empty(),
        routes,
        raw: out.stdout,
    })
}

#[cfg(windows)]
async fn platform() -> Result<RouteTable> {
    let ps = super::powershell(
        "Get-NetRoute | Select-Object DestinationPrefix,NextHop,InterfaceAlias,RouteMetric | ConvertTo-Json -Compress",
    )
    .await;
    if let Ok(json) = &ps {
        if let Ok(routes) = parse_windows_routes_json(json) {
            if !routes.is_empty() {
                return Ok(RouteTable {
                    routes,
                    raw: json.clone(),
                    parsed: true,
                });
            }
        }
    }
    let out = run::capture("route", &["print"], Duration::from_secs(10)).await?;
    Ok(RouteTable {
        routes: Vec::new(),
        raw: out.stdout,
        parsed: false,
    })
}

#[cfg(not(any(unix, windows)))]
async fn platform() -> Result<RouteTable> {
    Err(crate::NetError::Unsupported(
        "routes on this platform".into(),
    ))
}
