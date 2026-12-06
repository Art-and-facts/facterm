//! `traceroute` / `traceroute6` / `tracert` wrapper.

use super::{Os, run, validate_host};
use crate::{NetError, Report, Result};
use serde::Serialize;
use std::fmt::Write as _;
use std::net::IpAddr;
use std::time::Duration;
use tokio::sync::mpsc;

/// One parsed hop.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TraceHop {
    pub hop: u32,
    /// First responding address (`None` when every probe timed out).
    pub address: Option<String>,
    /// One entry per probe; `None` = `*` (no answer). `<1 ms` is 1.0.
    pub rtts_ms: Vec<Option<f64>>,
    /// Annotations such as `!H`, `!N`, or Windows messages.
    pub notes: Vec<String>,
}

/// Result of [`traceroute`].
#[derive(Debug, Clone, Serialize)]
pub struct TraceReport {
    pub host: String,
    pub command: String,
    pub lines: Vec<String>,
    pub hops: Vec<TraceHop>,
    pub exit_code: Option<i32>,
}

impl Report for TraceReport {
    fn to_text(&self) -> String {
        let mut s = format!("$ {}\n", self.command);
        for h in &self.hops {
            let rtts: Vec<String> = h
                .rtts_ms
                .iter()
                .map(|r| r.map(|x| format!("{x} ms")).unwrap_or_else(|| "*".into()))
                .collect();
            let _ = writeln!(
                s,
                "{:>3}  {:<40} {} {}",
                h.hop,
                h.address.as_deref().unwrap_or("*"),
                rtts.join("  "),
                h.notes.join(" ")
            );
        }
        if self.hops.is_empty() {
            for l in &self.lines {
                let _ = writeln!(s, "{l}");
            }
        }
        s
    }
}

/// Command line used for traceroute on `os`.
pub fn traceroute_args(os: Os, host: &str, ipv6: bool, max_hops: u8) -> (String, Vec<String>) {
    let m = max_hops.to_string();
    match os {
        Os::Windows => {
            let mut a = vec!["-d".into(), "-h".into(), m, "-w".into(), "2000".into()];
            a.push(if ipv6 { "-6" } else { "-4" }.into());
            a.push(host.into());
            ("tracert".into(), a)
        }
        Os::MacOs | Os::Bsd => (
            if ipv6 { "traceroute6" } else { "traceroute" }.into(),
            vec![
                "-n".into(),
                "-q".into(),
                "1".into(),
                "-w".into(),
                "2".into(),
                "-m".into(),
                m,
                host.into(),
            ],
        ),
        Os::Linux | Os::Other => {
            let mut a = Vec::new();
            if ipv6 {
                a.push("-6".into());
            }
            a.extend([
                "-n".into(),
                "-q".into(),
                "1".into(),
                "-w".into(),
                "2".into(),
                "-m".into(),
                m,
                host.into(),
            ]);
            ("traceroute".into(), a)
        }
    }
}

/// Parse hop lines of Unix traceroute (`-n`) and Windows `tracert -d`.
/// Header and footer lines are ignored.
pub fn parse_traceroute(text: &str) -> Vec<TraceHop> {
    let mut hops = Vec::new();
    for line in text.lines() {
        let toks: Vec<&str> = line.split_whitespace().collect();
        let Some(first) = toks.first() else { continue };
        let Ok(hop) = first.parse::<u32>() else {
            continue;
        };
        let mut h = TraceHop {
            hop,
            address: None,
            rtts_ms: Vec::new(),
            notes: Vec::new(),
        };
        let mut i = 1;
        let mut words: Vec<&str> = Vec::new();
        while i < toks.len() {
            let t = toks[i];
            let next_is_ms = toks.get(i + 1).map(|n| *n == "ms").unwrap_or(false);
            let num = t.strip_prefix('<').unwrap_or(t);
            if t == "*" {
                h.rtts_ms.push(None);
            } else if let (true, Ok(v)) = (next_is_ms, num.parse::<f64>()) {
                h.rtts_ms.push(Some(v));
                i += 1;
            } else if let Some(v) = num.strip_suffix("ms").and_then(|n| n.parse::<f64>().ok()) {
                h.rtts_ms.push(Some(v));
            } else if let Ok(ip) = t.trim_matches(['[', ']', '(', ')']).parse::<IpAddr>() {
                if h.address.is_none() {
                    h.address = Some(ip.to_string());
                }
            } else if t.starts_with('!') {
                h.notes.push(t.to_string());
            } else {
                words.push(t);
            }
            i += 1;
        }
        if !words.is_empty() {
            h.notes.push(words.join(" "));
        }
        hops.push(h);
    }
    hops
}

/// Trace the route to `host` (max_hops 1..=64). Lines are streamed to
/// `lines` as they arrive.
pub async fn traceroute(
    host: &str,
    ipv6: bool,
    max_hops: u8,
    lines: Option<mpsc::Sender<String>>,
) -> Result<TraceReport> {
    let host = validate_host(host)?;
    if !(1..=64).contains(&max_hops) {
        return Err(NetError::InvalidInput(
            "max hops must be between 1 and 64".into(),
        ));
    }
    let (prog, args) = traceroute_args(Os::current(), &host, ipv6, max_hops);
    let argv: Vec<&str> = args.iter().map(String::as_str).collect();
    // Windows tracert sends 3 probes per hop with a 2 s wait each.
    let limit = Duration::from_secs(u64::from(max_hops) * 7 + 15);
    let out = run::stream(&prog, &argv, limit, lines).await?;
    let mut all: Vec<String> = out.stdout.lines().map(str::to_string).collect();
    all.extend(
        out.stderr
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(str::to_string),
    );
    Ok(TraceReport {
        hops: parse_traceroute(&out.stdout),
        command: format!("{prog} {}", args.join(" ")),
        host,
        lines: all,
        exit_code: out.code,
    })
}
