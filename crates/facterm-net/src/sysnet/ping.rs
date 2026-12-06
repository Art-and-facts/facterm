//! `ping` wrapper with streamed output and a parsed summary.

use super::{Os, run, validate_host};
use crate::{NetError, Report, Result};
use serde::Serialize;
use std::fmt::Write as _;
use std::time::Duration;
use tokio::sync::mpsc;

/// Parsed ping statistics.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PingSummary {
    pub transmitted: u32,
    pub received: u32,
    pub loss_percent: f64,
    pub min_ms: Option<f64>,
    pub avg_ms: Option<f64>,
    pub max_ms: Option<f64>,
}

/// Result of [`ping`].
#[derive(Debug, Clone, Serialize)]
pub struct PingReport {
    pub host: String,
    pub command: String,
    pub lines: Vec<String>,
    /// `None` when the output could not be parsed (e.g. localised output):
    /// show `lines` instead.
    pub summary: Option<PingSummary>,
    pub exit_code: Option<i32>,
}

impl Report for PingReport {
    fn to_text(&self) -> String {
        let mut s = format!("$ {}\n", self.command);
        for l in &self.lines {
            let _ = writeln!(s, "{l}");
        }
        if let Some(p) = &self.summary {
            let _ = writeln!(
                s,
                "\nSummary: {} sent, {} received, {}% loss",
                p.transmitted, p.received, p.loss_percent
            );
            if let (Some(a), Some(b), Some(c)) = (p.min_ms, p.avg_ms, p.max_ms) {
                let _ = writeln!(s, "RTT min/avg/max: {a}/{b}/{c} ms");
            }
        }
        s
    }
}

/// Command line used for `ping` on `os`.
pub fn ping_args(os: Os, host: &str, count: u32, ipv6: bool) -> (String, Vec<String>) {
    let c = count.to_string();
    let h = host.to_string();
    match os {
        Os::Windows => {
            let mut a = vec!["-n".into(), c];
            if ipv6 {
                a.push("-6".into());
            }
            a.push(h);
            ("ping".into(), a)
        }
        Os::MacOs | Os::Bsd => (
            if ipv6 { "ping6" } else { "ping" }.into(),
            vec!["-n".into(), "-c".into(), c, h],
        ),
        Os::Linux | Os::Other => {
            let mut a = Vec::new();
            if ipv6 {
                a.push("-6".into());
            }
            a.extend(["-n".into(), "-c".into(), c, h]);
            ("ping".into(), a)
        }
    }
}

fn number_before(s: &str, idx: usize) -> Option<f64> {
    let head = &s[..idx];
    let start = head
        .rfind(|c: char| !(c.is_ascii_digit() || c == '.'))
        .map(|i| i + 1)
        .unwrap_or(0);
    head[start..].parse().ok()
}

fn number_after(s: &str, key: &str) -> Option<f64> {
    let i = s.find(key)? + key.len();
    let rest = s[i..].trim_start_matches([' ', '=', ':']);
    let end = rest
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(rest.len());
    rest[..end].parse().ok()
}

/// Parse the statistics of Linux (iputils/busybox), macOS/BSD and Windows
/// (English) ping output. Returns `None` if no packet counters are found.
pub fn parse_ping_summary(text: &str) -> Option<PingSummary> {
    let mut tx = None;
    let mut rx = None;
    let mut loss = None;
    let mut rtt: Option<(f64, f64, f64)> = None;
    for line in text.lines() {
        let l = line.trim();
        if l.contains("packets transmitted") {
            // "4 packets transmitted, 3 received, 25% packet loss, time 3004ms"
            // "4 packets transmitted, 4 packets received, 0.0% packet loss"
            let nums: Vec<f64> = l
                .split(|c: char| !(c.is_ascii_digit() || c == '.'))
                .filter_map(|t| t.parse().ok())
                .collect();
            tx = nums.first().map(|n| *n as u32);
            rx = nums.get(1).map(|n| *n as u32);
            loss = l.find('%').and_then(|i| number_before(l, i));
        } else if l.contains("Sent =") {
            // "Packets: Sent = 4, Received = 4, Lost = 0 (0% loss),"
            tx = number_after(l, "Sent").map(|n| n as u32);
            rx = number_after(l, "Received").map(|n| n as u32);
            loss = l.find('%').and_then(|i| number_before(l, i));
        } else if l.contains("min/avg/max") {
            // "rtt min/avg/max/mdev = 1.1/2.2/3.3/0.4 ms"
            if let Some((_, v)) = l.split_once('=') {
                let p: Vec<f64> = v
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .split('/')
                    .filter_map(|x| x.parse().ok())
                    .collect();
                if p.len() >= 3 {
                    rtt = Some((p[0], p[1], p[2]));
                }
            }
        } else if l.contains("Minimum =") {
            // "Minimum = 10ms, Maximum = 12ms, Average = 11ms"
            if let (Some(a), Some(b), Some(c)) = (
                number_after(l, "Minimum"),
                number_after(l, "Average"),
                number_after(l, "Maximum"),
            ) {
                rtt = Some((a, b, c));
            }
        }
    }
    let (tx, rx) = (tx?, rx?);
    let loss = loss.unwrap_or_else(|| {
        if tx == 0 {
            0.0
        } else {
            100.0 * f64::from(tx.saturating_sub(rx)) / f64::from(tx)
        }
    });
    Some(PingSummary {
        transmitted: tx,
        received: rx,
        loss_percent: loss,
        min_ms: rtt.map(|r| r.0),
        avg_ms: rtt.map(|r| r.1),
        max_ms: rtt.map(|r| r.2),
    })
}

/// Ping `host` `count` times (1..=100). Each output line is sent to `lines`
/// as it arrives. Dropping the future kills the process.
pub async fn ping(
    host: &str,
    count: u32,
    ipv6: bool,
    lines: Option<mpsc::Sender<String>>,
) -> Result<PingReport> {
    let host = validate_host(host)?;
    if !(1..=100).contains(&count) {
        return Err(NetError::InvalidInput(
            "count must be between 1 and 100".into(),
        ));
    }
    let (prog, args) = ping_args(Os::current(), &host, count, ipv6);
    let argv: Vec<&str> = args.iter().map(String::as_str).collect();
    let limit = Duration::from_secs(u64::from(count) * 2 + 10);
    let out = run::stream(&prog, &argv, limit, lines).await?;
    let mut all: Vec<String> = out.stdout.lines().map(str::to_string).collect();
    all.extend(
        out.stderr
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(str::to_string),
    );
    Ok(PingReport {
        summary: parse_ping_summary(&out.stdout),
        command: format!("{prog} {}", args.join(" ")),
        host,
        lines: all,
        exit_code: out.code,
    })
}
