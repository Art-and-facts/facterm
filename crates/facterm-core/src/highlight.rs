//! Keyword highlighting rules: the baseline set, a network-gear set, and the
//! user's own. Pure matching; the terminal view decides which cells to paint.

use regex::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};

/// Lines longer than this are not scanned.
pub const MAX_LINE: usize = 400;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rule {
    pub name: String,
    pub pattern: String,
    pub color: [u8; 3],
    #[serde(default)]
    pub case_insensitive: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Scheme {
    #[default]
    Default,
    /// Default plus Cisco / Juniper / Linux network terms.
    Network,
}

const CYAN: [u8; 3] = [0x5f, 0xb3, 0xc9];
const RED: [u8; 3] = [0xe5, 0x76, 0x6d];
const AMBER: [u8; 3] = [0xd6, 0xa4, 0x44];
const GREEN: [u8; 3] = [0x6f, 0xbf, 0x8a];
const GREY: [u8; 3] = [0x8a, 0x94, 0xa0];
const VIOLET: [u8; 3] = [0xa9, 0x8f, 0xd8];

fn r(name: &str, pattern: &str, color: [u8; 3], ci: bool) -> Rule {
    Rule {
        name: name.into(),
        pattern: pattern.into(),
        color,
        case_insensitive: ci,
    }
}

/// Baseline rules (lib/highlight.ts), in order.
pub fn default_rules() -> Vec<Rule> {
    vec![
        r(
            "ipv4",
            r"\b\d{1,3}(?:\.\d{1,3}){3}(?:/\d{1,2})?(?::\d{1,5})?\b",
            CYAN,
            false,
        ),
        r("mac", r"\b[0-9a-f]{2}(?::[0-9a-f]{2}){5}\b", CYAN, true),
        r(
            "error",
            r"\b(?:error|failed|failure|denied|refused|fatal|critical|panic|unreachable|timed out|timeout|down|invalid|not found)\b",
            RED,
            true,
        ),
        r(
            "warn",
            r"\b(?:warn(?:ing)?|deprecated|blocked)\b",
            AMBER,
            true,
        ),
        r(
            "ok",
            r"\b(?:OK|success(?:ful(?:ly)?)?|running|connected|established|listening|LISTEN|active|enabled|accepted)\b|\bup(?:\s+up\b|\s*$)",
            GREEN,
            false,
        ),
        r("time", r"\b\d{2}:\d{2}:\d{2}(?:\.\d+)?\b", GREY, false),
    ]
}

/// Extra rules for network devices.
pub fn network_rules() -> Vec<Rule> {
    vec![
        r(
            "interface",
            r"\b(?:(?:Gi(?:gabitEthernet)?|Te(?:nGigabitEthernet)?|Fa(?:stEthernet)?|Eth(?:ernet)?|Hu(?:ndredGigE)?|Fo(?:rtyGigabitEthernet)?|Twe(?:ntyFiveGigE)?|Po(?:rt-channel)?|Lo(?:opback)?|Tu(?:nnel)?|Se(?:rial)?|mgmt)\d+(?:/\d+)*(?:\.\d+)?|(?:ge|xe|et|ae|irb|lo)-?\d+(?:/\d+)*(?:\.\d+)?|Vlan\d+|eth\d+(?:\.\d+)?|ens\d+|bond\d+)\b",
            VIOLET,
            false,
        ),
        r("vlan-as", r"\b(?:vlan|VLAN|AS|as)\s?\d{1,5}\b", CYAN, false),
        r("permit", r"\bpermit\b", GREEN, false),
        r("deny", r"\bdeny\b", RED, false),
        r(
            "notconnect",
            r"\b(?:notconnect|err-disabled|suspended)\b",
            RED,
            false,
        ),
        r("updown", r"\b(?:up/up|connected)\b", GREEN, false),
        r("admin-down", r"\badministratively down\b", RED, true),
        r("syslog-low", r"%[A-Z0-9_]+-[5-7]-[A-Z0-9_]+", GREY, false),
        r("syslog-warn", r"%[A-Z0-9_]+-4-[A-Z0-9_]+", AMBER, false),
        r("syslog-crit", r"%[A-Z0-9_]+-[0-3]-[A-Z0-9_]+", RED, false),
    ]
}

struct Compiled {
    re: Regex,
    color: [u8; 3],
}

pub struct Highlighter {
    rules: Vec<Compiled>,
}

impl Highlighter {
    /// Compile the scheme plus `user` rules (applied last, so they win).
    pub fn new(scheme: Scheme, user: &[Rule]) -> Result<Highlighter, String> {
        let mut all = default_rules();
        if scheme == Scheme::Network {
            all.extend(network_rules());
        }
        let mut rules = Vec::new();
        for (i, rule) in all.iter().chain(user.iter()).enumerate() {
            let re = RegexBuilder::new(&rule.pattern)
                .case_insensitive(rule.case_insensitive)
                .size_limit(1 << 20)
                .build()
                .map_err(|e| {
                    let name = if rule.name.is_empty() {
                        format!("rule {}", i + 1)
                    } else {
                        format!("“{}”", rule.name)
                    };
                    format!("{name}: {e}")
                })?;
            rules.push(Compiled {
                re,
                color: rule.color,
            });
        }
        Ok(Highlighter { rules })
    }

    /// Check one rule on its own (for the Settings editor).
    pub fn validate(rule: &Rule) -> Result<(), String> {
        Self::new(Scheme::Default, std::slice::from_ref(rule)).map(|_| ())
    }

    /// Coloured spans as `(char start, char end, rgb)`, non-overlapping, in
    /// order. Where rules overlap, the later rule wins.
    pub fn spans(&self, line: &str) -> Vec<(usize, usize, [u8; 3])> {
        let n = line.chars().count();
        if n == 0 || n > MAX_LINE {
            return Vec::new();
        }
        // Byte offset → char index.
        let mut char_at = vec![0usize; line.len() + 1];
        let mut ci = 0;
        for (bi, ch) in line.char_indices() {
            for k in 0..ch.len_utf8() {
                char_at[bi + k] = ci;
            }
            ci += 1;
        }
        char_at[line.len()] = ci;
        let mut paint: Vec<Option<[u8; 3]>> = vec![None; n];
        for rule in &self.rules {
            for m in rule.re.find_iter(line) {
                if m.start() == m.end() {
                    continue;
                }
                let (s, e) = (char_at[m.start()], char_at[m.end()]);
                for c in &mut paint[s..e] {
                    *c = Some(rule.color);
                }
            }
        }
        let mut out = Vec::new();
        let mut i = 0;
        while i < n {
            match paint[i] {
                None => i += 1,
                Some(c) => {
                    let s = i;
                    while i < n && paint[i] == Some(c) {
                        i += 1;
                    }
                    out.push((s, i, c));
                }
            }
        }
        out
    }
}
