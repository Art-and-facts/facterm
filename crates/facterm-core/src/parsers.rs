//! Offline device recognition (baseline §7) and parsing of the AI analysis
//! reply (baseline §6).

use regex::Regex;
use serde::Serialize;
use serde_json::Value;
use std::sync::LazyLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum IfaceStatus {
    Up,
    Down,
    AdminDown,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Iface {
    pub name: String,
    pub status: IfaceStatus,
    pub ip: Option<String>,
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Neighbor {
    pub local_port: String,
    pub remote_device: String,
    pub remote_port: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DeviceAnalysis {
    pub vendor: String,
    pub model: String,
    pub os_version: String,
    pub hostname: String,
    pub interfaces: Vec<Iface>,
    pub neighbors: Vec<Neighbor>,
    pub notes: Vec<String>,
}

macro_rules! re {
    ($name:ident, $pat:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($pat).expect("valid regex"));
    };
}

re!(CISCO, r"(?i)Cisco (?:IOS|IOS-XE|IOS XE|NX-OS)\b");
re!(JUNIPER, r"(?i)JUNOS|Juniper Networks");
re!(
    HUAWEI,
    r"(?i)Huawei Versatile Routing Platform|\bVRP\s*\(R\)"
);
re!(ARISTA, r"(?i)Arista Networks EOS");
re!(MIKROTIK, r"(?i)RouterOS");
re!(FORTINET, r"(?i)FortiOS");
re!(HOSTNAME, r"\n([A-Za-z0-9._-]{1,32})[>#]\s*$");
re!(CISCO_BRIEF_HDR, r"(?i)Interface\s+IP-Address\s+OK\?");
re!(
    CISCO_BRIEF,
    r"(?im)^(\S+)\s+(\d{1,3}(?:\.\d{1,3}){3}|unassigned)\s+\S+\s+\S+\s+(up|down|administratively down)\s+(up|down)\s*$"
);
re!(JUNIPER_HDR, r"(?i)Admin\s+Link\s+Proto");
re!(
    JUNIPER_TERSE,
    r"(?im)^(\S+)\s+(up|down)\s+(up|down)(?:\s+inet\s+(\d{1,3}(?:\.\d{1,3}){3})/\d+)?"
);

fn status(raw: &str) -> IfaceStatus {
    let s = raw.to_lowercase();
    if s.starts_with("admin") {
        IfaceStatus::AdminDown
    } else if s == "up" {
        IfaceStatus::Up
    } else if s == "down" {
        IfaceStatus::Down
    } else {
        IfaceStatus::Unknown
    }
}

pub const NO_TABLE_NOTE: &str = "Recognized a device prompt but no supported interface table (Cisco \"show ip interface brief\" / Juniper \"show interfaces terse\"). Try Analyze for AI-based parsing.";
pub const NOT_RECOGNIZED: &str = "No recognized command output in this session (Cisco \"show ip interface brief\" / Juniper \"show interfaces terse\" supported). Try Analyze for AI-based parsing instead.";

/// Recognise vendor, hostname and interface tables; `None` if nothing matched.
pub fn quick_parse(buffer: &str) -> Option<DeviceAnalysis> {
    let buffer = buffer.replace("\r\n", "\n");
    let vendor = [
        (&*CISCO, "Cisco"),
        (&*JUNIPER, "Juniper"),
        (&*HUAWEI, "Huawei"),
        (&*ARISTA, "Arista"),
        (&*MIKROTIK, "MikroTik"),
        (&*FORTINET, "Fortinet"),
    ]
    .into_iter()
    .find(|(re, _)| re.is_match(&buffer))
    .map(|(_, v)| v.to_string());
    // A prompt at the very end; the buffer may start with it (no newline).
    let framed = format!("\n{buffer}");
    let hostname = HOSTNAME.captures(&framed).map(|c| c[1].to_string());
    let mut interfaces = Vec::new();
    if CISCO_BRIEF_HDR.is_match(&buffer) {
        for c in CISCO_BRIEF.captures_iter(&buffer) {
            interfaces.push(Iface {
                name: c[1].to_string(),
                status: status(&c[3]),
                ip: (!c[2].eq_ignore_ascii_case("unassigned")).then(|| c[2].to_string()),
                description: None,
            });
        }
    } else if JUNIPER_HDR.is_match(&buffer) {
        for c in JUNIPER_TERSE.captures_iter(&buffer) {
            interfaces.push(Iface {
                name: c[1].to_string(),
                status: if &c[2] == "down" {
                    IfaceStatus::AdminDown
                } else {
                    status(&c[3])
                },
                ip: c.get(4).map(|m| m.as_str().to_string()),
                description: None,
            });
        }
    }
    if vendor.is_none() && hostname.is_none() && interfaces.is_empty() {
        return None;
    }
    let notes = if interfaces.is_empty() {
        vec![NO_TABLE_NOTE.to_string()]
    } else {
        Vec::new()
    };
    Some(DeviceAnalysis {
        vendor: vendor.unwrap_or_else(|| "unknown".into()),
        model: "unknown".into(),
        os_version: "unknown".into(),
        hostname: hostname.unwrap_or_else(|| "unknown".into()),
        interfaces,
        neighbors: Vec::new(),
        notes,
    })
}

const INVALID: &str = "The AI response was not valid JSON. Try again.";

fn s(v: &Value, k: &str, default: &str) -> String {
    match v.get(k) {
        Some(Value::String(x)) if !x.is_empty() => x.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => default.to_string(),
    }
}

fn opt(v: &Value, k: &str) -> Option<String> {
    match v.get(k) {
        Some(Value::String(x)) if !x.is_empty() => Some(x.clone()),
        _ => None,
    }
}

/// Parse the AI's analysis: first fenced block (or the whole text), then the
/// outermost `{…}`, then coerce every field.
pub fn parse_ai_reply(text: &str) -> Result<DeviceAnalysis, String> {
    let body = match text.find("```") {
        Some(start) => {
            let after = &text[start + 3..];
            let after = after
                .split_once('\n')
                .map(|(_, rest)| rest)
                .unwrap_or(after);
            after.split("```").next().unwrap_or(after)
        }
        None => text,
    };
    let (Some(a), Some(b)) = (body.find('{'), body.rfind('}')) else {
        return Err(INVALID.into());
    };
    if b < a {
        return Err(INVALID.into());
    }
    let v: Value = serde_json::from_str(&body[a..=b]).map_err(|_| INVALID.to_string())?;
    let list = |k: &str| {
        v.get(k)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    Ok(DeviceAnalysis {
        vendor: s(&v, "vendor", "unknown"),
        model: s(&v, "model", "unknown"),
        os_version: s(&v, "osVersion", "unknown"),
        hostname: s(&v, "hostname", "unknown"),
        interfaces: list("interfaces")
            .iter()
            .map(|i| Iface {
                name: s(i, "name", "unknown"),
                status: match i.get("status").and_then(Value::as_str) {
                    Some("up") => IfaceStatus::Up,
                    Some("down") => IfaceStatus::Down,
                    Some("admin-down") => IfaceStatus::AdminDown,
                    _ => IfaceStatus::Unknown,
                },
                ip: opt(i, "ipAddress"),
                description: opt(i, "description"),
            })
            .collect(),
        neighbors: list("neighbors")
            .iter()
            .map(|n| Neighbor {
                local_port: s(n, "localPort", ""),
                remote_device: s(n, "remoteDevice", "unknown"),
                remote_port: s(n, "remotePort", ""),
            })
            .collect(),
        notes: list("notes")
            .iter()
            .map(|n| match n {
                Value::String(x) => x.clone(),
                other => other.to_string(),
            })
            .collect(),
    })
}
