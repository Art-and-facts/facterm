//! App lock passwords and the audit log.
//!
//! The lock password is stored as `pbkdf2-sha256$<iterations>$<salt>$<hash>`
//! (base64); it is never stored or logged in clear. The audit log is an
//! append-only JSON-lines file; every line is passed through [`crate::redact`]
//! so secrets typed into commands never land there.

use base64::Engine;
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};

const ITER: u32 = 300_000;

fn b64() -> base64::engine::GeneralPurpose {
    base64::engine::general_purpose::STANDARD_NO_PAD
}

/// Hashes a new lock password.
pub fn hash_password(pw: &str) -> Result<String, String> {
    if pw.chars().count() < 6 {
        return Err("Use at least 6 characters.".into());
    }
    let mut salt = [0u8; 16];
    getrandom::fill(&mut salt).map_err(|e| e.to_string())?;
    let mut out = [0u8; 32];
    pbkdf2::pbkdf2_hmac::<sha2::Sha256>(pw.as_bytes(), &salt, ITER, &mut out);
    Ok(format!(
        "pbkdf2-sha256${ITER}${}${}",
        b64().encode(salt),
        b64().encode(out)
    ))
}

/// Constant-time check of a password against [`hash_password`] output.
pub fn verify_password(pw: &str, stored: &str) -> bool {
    let parts: Vec<&str> = stored.split('$').collect();
    let [alg, iter, salt, hash] = parts.as_slice() else {
        return false;
    };
    if *alg != "pbkdf2-sha256" {
        return false;
    }
    let (Ok(iter), Ok(salt), Ok(hash)) =
        (iter.parse::<u32>(), b64().decode(salt), b64().decode(hash))
    else {
        return false;
    };
    if !(1_000..=10_000_000).contains(&iter) || hash.len() != 32 {
        return false;
    }
    let mut out = [0u8; 32];
    pbkdf2::pbkdf2_hmac::<sha2::Sha256>(pw.as_bytes(), &salt, iter, &mut out);
    out.iter()
        .zip(hash.iter())
        .fold(0u8, |acc, (a, b)| acc | (a ^ b))
        == 0
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditEntry {
    /// RFC 3339, UTC.
    pub at: String,
    /// Short category: `import`, `export`, `tunnel`, `automation`, `backup`,
    /// `lock`, `hostkey`, `settings`.
    pub kind: String,
    pub message: String,
}

/// Append-only audit log (`audit.log`, JSON lines).
#[derive(Debug, Clone)]
pub struct AuditLog {
    path: PathBuf,
}

/// Largest log kept; older half is dropped when exceeded.
const MAX_BYTES: u64 = 4 * 1024 * 1024;

impl AuditLog {
    pub fn new(dir: &Path) -> AuditLog {
        AuditLog {
            path: dir.join("audit.log"),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn record(&self, kind: &str, message: &str) -> std::io::Result<()> {
        let e = AuditEntry {
            at: crate::known_hosts::now_rfc3339(),
            kind: kind.to_string(),
            message: crate::redact::redact(message),
        };
        if std::fs::metadata(&self.path).is_ok_and(|m| m.len() > MAX_BYTES) {
            let text = std::fs::read_to_string(&self.path).unwrap_or_default();
            let lines: Vec<&str> = text.lines().collect();
            let keep = lines[lines.len() / 2..].join("\n");
            crate::store::write_atomic(&self.path, format!("{keep}\n").as_bytes())
                .map_err(std::io::Error::other)?;
        }
        let mut opts = std::fs::OpenOptions::new();
        opts.create(true).append(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.open(&self.path)?;
        let line = serde_json::to_string(&e).map_err(std::io::Error::other)?;
        writeln!(f, "{line}")
    }

    /// The newest `n` entries, newest first. Unreadable lines are skipped.
    pub fn tail(&self, n: usize) -> Vec<AuditEntry> {
        let text = std::fs::read_to_string(&self.path).unwrap_or_default();
        text.lines()
            .rev()
            .filter_map(|l| serde_json::from_str(l).ok())
            .take(n)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_hash_round_trip() {
        let h = hash_password("open sesame").unwrap();
        assert!(h.starts_with("pbkdf2-sha256$"));
        assert!(!h.contains("open sesame"));
        assert!(verify_password("open sesame", &h));
        assert!(!verify_password("open sesamE", &h));
        assert!(!verify_password("open sesame", "garbage"));
        assert!(!verify_password("x", "pbkdf2-sha256$1$AA$AA"));
        assert!(hash_password("short").is_err());
    }

    #[test]
    fn audit_appends_redacted_lines() {
        let d = tempfile::tempdir().unwrap();
        let log = AuditLog::new(d.path());
        log.record("automation", "ran `echo password=hunter2` on 8.8.8.8")
            .unwrap();
        log.record("import", "3 sessions").unwrap();
        let t = log.tail(10);
        assert_eq!(t.len(), 2);
        assert_eq!(t[0].kind, "import");
        let raw = std::fs::read_to_string(log.path()).unwrap();
        assert!(!raw.contains("hunter2"), "{raw}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let m = std::fs::metadata(log.path()).unwrap().permissions().mode();
            assert_eq!(m & 0o777, 0o600);
        }
    }
}
