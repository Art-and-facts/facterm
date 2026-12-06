//! SSH host keys seen before (trust on first use), keyed by `host:port`.

use crate::store::Versioned;
use base64::Engine;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostEntry {
    pub host: String,
    pub port: u16,
    pub algorithm: String,
    pub fingerprint: String,
    /// RFC 3339, UTC.
    pub added: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct KnownHosts {
    pub version: u32,
    pub entries: Vec<HostEntry>,
}

impl Default for KnownHosts {
    fn default() -> Self {
        Self {
            version: Self::VERSION,
            entries: Vec::new(),
        }
    }
}

impl Versioned for KnownHosts {
    const VERSION: u32 = 1;
    fn version(&self) -> u32 {
        self.version
    }
}

/// What to do with a host key never seen before.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HostKeyPolicy {
    /// Show the fingerprint and ask before sending any credential.
    #[default]
    Ask,
    /// Trust it on first use (and say so in the terminal).
    AcceptNew,
    /// Refuse: only keys already in the known-hosts list are accepted.
    Strict,
}

impl HostKeyPolicy {
    pub fn label(self) -> &'static str {
        match self {
            HostKeyPolicy::Ask => "Ask",
            HostKeyPolicy::AcceptNew => "Trust on first use",
            HostKeyPolicy::Strict => "Strict",
        }
    }
}

/// Whether an answer to the host-key question means yes.
pub fn is_yes(answer: &str) -> bool {
    matches!(
        answer.trim().to_ascii_lowercase().as_str(),
        "yes" | "y" | "oui" | "o"
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostCheck {
    Trusted,
    Unknown,
    Changed { expected: String },
}

impl KnownHosts {
    /// Store file name (`known_hosts.json`).
    pub const FILE: &'static str = "known_hosts";

    fn find(&self, host: &str, port: u16) -> Option<usize> {
        self.entries
            .iter()
            .position(|e| e.port == port && e.host.eq_ignore_ascii_case(host))
    }

    pub fn check(&self, host: &str, port: u16, fingerprint: &str) -> HostCheck {
        match self.find(host, port) {
            None => HostCheck::Unknown,
            Some(i) if self.entries[i].fingerprint == fingerprint => HostCheck::Trusted,
            Some(i) => HostCheck::Changed {
                expected: self.entries[i].fingerprint.clone(),
            },
        }
    }

    /// Record (or replace) the key for `host:port`.
    pub fn trust(&mut self, host: &str, port: u16, algorithm: &str, fingerprint: &str) {
        let entry = HostEntry {
            host: host.to_string(),
            port,
            algorithm: algorithm.to_string(),
            fingerprint: fingerprint.to_string(),
            added: now_rfc3339(),
        };
        match self.find(host, port) {
            Some(i) => self.entries[i] = entry,
            None => self.entries.push(entry),
        }
    }

    pub fn remove(&mut self, host: &str, port: u16) -> bool {
        match self.find(host, port) {
            Some(i) => {
                self.entries.remove(i);
                true
            }
            None => false,
        }
    }
}

/// OpenSSH-style `SHA256:<base64, no padding>` of the public key blob.
pub fn fingerprint(key_blob: &[u8]) -> String {
    let digest = Sha256::digest(key_blob);
    format!(
        "SHA256:{}",
        base64::engine::general_purpose::STANDARD_NO_PAD.encode(digest)
    )
}

pub fn changed_message(host: &str, port: u16, expected: &str, got: &str) -> String {
    format!(
        "HOST KEY CHANGED for {host}:{port}. Expected {expected}, got {got}. Connection refused: this may be a man-in-the-middle attack. Remove the old key in Settings → Known hosts if the change is expected."
    )
}

/// Current UTC time as `YYYY-MM-DDTHH:MM:SSZ`.
pub fn now_rfc3339() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    rfc3339(secs)
}

fn rfc3339(secs: i64) -> String {
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Civil-from-days (Howard Hinnant).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn rfc3339_known_dates() {
        assert_eq!(super::rfc3339(0), "1970-01-01T00:00:00Z");
        assert_eq!(super::rfc3339(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(super::rfc3339(1_798_761_599), "2026-12-31T23:59:59Z");
    }
}
