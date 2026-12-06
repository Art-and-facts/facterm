//! Path-MTU discovery by binary search with "don't fragment" pings.
//!
//! Search range: payload for a 1500-byte MTU down to the protocol minimum
//! (576 for IPv4, 1280 for IPv6). Jumbo frames are not probed. At most 12
//! probes: the 1500 MTU first, then the minimum, then ~10 bisection steps.
//!
//! Platform flags:
//! * Linux (iputils): `ping [-6] -M do -s N -c 1 -W 1`
//! * macOS / BSD IPv4: `ping -D -s N -c 1 -t 1`
//! * macOS IPv6: `ping6 -D -s N -c 1` (`-D` disables IPv6 fragmentation;
//!   ping6 has no per-probe timeout flag, the 2 s process limit is used)
//! * Windows IPv4: `ping -f -l N -n 1 -w 1000`; success requires a `TTL=`
//!   reply line because Windows may exit 0 on "needs to be fragmented".
//! * Windows IPv6: unsupported (no DF option for IPv6 in `ping.exe`).

use super::{Os, run, validate_host};
use crate::{NetError, Report, Result};
use serde::Serialize;
use std::fmt::Write as _;
use std::time::Duration;

/// One probe.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MtuProbe {
    pub payload: u32,
    pub ok: bool,
}

/// Result of [`mtu_probe`].
#[derive(Debug, Clone, Serialize)]
pub struct MtuReport {
    pub host: String,
    pub ipv6: bool,
    /// Largest ICMP payload that went through unfragmented.
    pub largest_payload: Option<u32>,
    /// `largest_payload` + 28 (IPv4) / + 48 (IPv6).
    pub path_mtu: Option<u32>,
    pub probes: Vec<MtuProbe>,
    pub note: Option<String>,
}

impl Report for MtuReport {
    fn to_text(&self) -> String {
        let mut s = format!(
            "Path MTU to {} ({})\n",
            self.host,
            if self.ipv6 { "IPv6" } else { "IPv4" }
        );
        for p in &self.probes {
            let _ = writeln!(
                s,
                "  payload {:>5}: {}",
                p.payload,
                if p.ok { "ok" } else { "failed" }
            );
        }
        match (self.largest_payload, self.path_mtu) {
            (Some(p), Some(m)) => {
                let _ = writeln!(s, "Largest payload {p} bytes -> path MTU {m} bytes");
            }
            _ => {
                let _ = writeln!(s, "Path MTU could not be determined");
            }
        }
        if let Some(n) = &self.note {
            let _ = writeln!(s, "Note: {n}");
        }
        s
    }
}

fn overhead(ipv6: bool) -> u32 {
    if ipv6 { 48 } else { 28 }
}

/// Command line for one DF probe of `payload` bytes.
pub fn mtu_ping_args(
    os: Os,
    host: &str,
    payload: u32,
    ipv6: bool,
) -> Result<(String, Vec<String>)> {
    let n = payload.to_string();
    let h = host.to_string();
    let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<String>>();
    Ok(match os {
        Os::Linux | Os::Other => {
            let mut a = Vec::new();
            if ipv6 {
                a.push("-6".to_string());
            }
            a.extend(v(&["-M", "do", "-s", &n, "-c", "1", "-W", "1", "-n", &h]));
            ("ping".into(), a)
        }
        Os::MacOs | Os::Bsd => {
            if ipv6 {
                ("ping6".into(), v(&["-D", "-s", &n, "-c", "1", "-n", &h]))
            } else {
                (
                    "ping".into(),
                    v(&["-D", "-s", &n, "-c", "1", "-t", "1", "-n", &h]),
                )
            }
        }
        Os::Windows => {
            if ipv6 {
                return Err(NetError::Unsupported(
                    "IPv6 path-MTU probing is not available with Windows ping (no DF flag for IPv6)"
                        .into(),
                ));
            }
            (
                "ping".into(),
                v(&["-f", "-l", &n, "-n", "1", "-w", "1000", "-4", &h]),
            )
        }
    })
}

async fn probe_once(os: Os, host: &str, payload: u32, ipv6: bool) -> Result<bool> {
    let (prog, args) = mtu_ping_args(os, host, payload, ipv6)?;
    let argv: Vec<&str> = args.iter().map(String::as_str).collect();
    match run::capture(&prog, &argv, Duration::from_secs(3)).await {
        Ok(out) => Ok(if os == Os::Windows {
            out.stdout.contains("TTL=")
        } else {
            out.success()
        }),
        Err(NetError::Timeout(_)) => Ok(false),
        Err(e) => Err(e),
    }
}

/// Discover the path MTU towards `host`.
pub async fn mtu_probe(host: &str, ipv6: bool) -> Result<MtuReport> {
    let host = validate_host(host)?;
    let os = Os::current();
    // Fail early on unsupported combinations.
    mtu_ping_args(os, &host, 0, ipv6)?;
    let oh = overhead(ipv6);
    let mut hi = 1500 - oh;
    let mut lo = if ipv6 { 1280 } else { 576 } - oh;
    let mut probes = Vec::new();
    let mut report = |payload, ok| probes.push(MtuProbe { payload, ok });

    let ok = probe_once(os, &host, hi, ipv6).await?;
    report(hi, ok);
    let largest = if ok {
        Some(hi)
    } else {
        let ok = probe_once(os, &host, lo, ipv6).await?;
        report(lo, ok);
        if !ok {
            None
        } else {
            while hi - lo > 1 {
                let mid = lo + (hi - lo) / 2;
                let ok = probe_once(os, &host, mid, ipv6).await?;
                report(mid, ok);
                if ok {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            Some(lo)
        }
    };
    let note = match largest {
        None => Some(
            "no answer even with minimum-size packets: host down, ICMP filtered or wrong address family"
                .into(),
        ),
        Some(p) if p == 1500 - oh => Some("full 1500-byte MTU (jumbo frames are not probed)".into()),
        _ => None,
    };
    Ok(MtuReport {
        host,
        ipv6,
        largest_payload: largest,
        path_mtu: largest.map(|p| p + oh),
        probes,
        note,
    })
}
