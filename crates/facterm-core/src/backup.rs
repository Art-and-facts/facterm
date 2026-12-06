//! Encrypted export of the session library (and, optionally, its secrets).
//!
//! File layout: `FCTBAK1\n` | salt (16) | nonce (12) | ChaCha20-Poly1305
//! ciphertext of a JSON [`Payload`]. The key is PBKDF2-HMAC-SHA256 of the
//! passphrase with [`ITERATIONS`] rounds. The magic and the iteration count
//! are authenticated as associated data, so a modified header fails.

use crate::library::Library;
use crate::secrets::Secret;
use chacha20poly1305::aead::{Aead, KeyInit, Payload as AeadPayload};
use chacha20poly1305::{ChaCha20Poly1305, Nonce};
use serde::{Deserialize, Serialize};

const MAGIC: &[u8] = b"FCTBAK1\n";
/// OWASP 2023 guidance for PBKDF2-HMAC-SHA256.
pub const ITERATIONS: u32 = 600_000;
pub const MIN_PASSPHRASE: usize = 10;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretEntry {
    pub profile: String,
    /// "password", "passphrase" or "proxy".
    pub which: String,
    pub value: String,
}

impl std::fmt::Debug for SecretEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SecretEntry")
            .field("profile", &self.profile)
            .field("which", &self.which)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Payload {
    pub created: String,
    pub app_version: String,
    pub library: Library,
    #[serde(default)]
    pub secrets: Vec<SecretEntry>,
}

pub fn secret_name(s: Secret) -> &'static str {
    match s {
        Secret::Password => "password",
        Secret::Passphrase => "passphrase",
        Secret::ProxyPassword => "proxy",
    }
}

pub fn secret_from_name(s: &str) -> Option<Secret> {
    match s {
        "password" => Some(Secret::Password),
        "passphrase" => Some(Secret::Passphrase),
        "proxy" => Some(Secret::ProxyPassword),
        _ => None,
    }
}

fn key(pass: &str, salt: &[u8], iterations: u32) -> [u8; 32] {
    let mut k = [0u8; 32];
    pbkdf2::pbkdf2_hmac::<sha2::Sha256>(pass.as_bytes(), salt, iterations, &mut k);
    k
}

fn aad(iterations: u32) -> Vec<u8> {
    let mut a = MAGIC.to_vec();
    a.extend_from_slice(&iterations.to_be_bytes());
    a
}

pub fn check_passphrase(pass: &str) -> Result<(), String> {
    if pass.chars().count() < MIN_PASSPHRASE {
        return Err(format!(
            "Use a passphrase of at least {MIN_PASSPHRASE} characters."
        ));
    }
    Ok(())
}

pub fn encrypt(p: &Payload, pass: &str) -> Result<Vec<u8>, String> {
    encrypt_with(p, pass, ITERATIONS)
}

fn encrypt_with(p: &Payload, pass: &str, iterations: u32) -> Result<Vec<u8>, String> {
    check_passphrase(pass)?;
    let plain = serde_json::to_vec(p).map_err(|e| e.to_string())?;
    let mut salt = [0u8; 16];
    let mut nonce = [0u8; 12];
    getrandom::fill(&mut salt).map_err(|e| e.to_string())?;
    getrandom::fill(&mut nonce).map_err(|e| e.to_string())?;
    let cipher = ChaCha20Poly1305::new_from_slice(&key(pass, &salt, iterations))
        .map_err(|e| e.to_string())?;
    let aad = aad(iterations);
    let sealed = cipher
        .encrypt(
            &Nonce::from(nonce),
            AeadPayload {
                msg: &plain,
                aad: &aad,
            },
        )
        .map_err(|_| "Encryption failed.".to_string())?;
    let mut out = MAGIC.to_vec();
    out.extend_from_slice(&iterations.to_be_bytes());
    out.extend_from_slice(&salt);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&sealed);
    Ok(out)
}

pub fn decrypt(bytes: &[u8], pass: &str) -> Result<Payload, String> {
    let rest = bytes
        .strip_prefix(MAGIC)
        .ok_or("This is not a facterm backup file.")?;
    if rest.len() < 4 + 16 + 12 + 16 {
        return Err("The backup file is truncated.".into());
    }
    let iterations = u32::from_be_bytes([rest[0], rest[1], rest[2], rest[3]]);
    if !(10_000..=10_000_000).contains(&iterations) {
        return Err("The backup file header is damaged.".into());
    }
    let salt = &rest[4..20];
    let nonce: [u8; 12] = rest[20..32].try_into().map_err(|_| "bad nonce")?;
    let sealed = &rest[32..];
    let cipher = ChaCha20Poly1305::new_from_slice(&key(pass, salt, iterations))
        .map_err(|e| e.to_string())?;
    let aad = aad(iterations);
    let plain = cipher
        .decrypt(
            &Nonce::from(nonce),
            AeadPayload {
                msg: sealed,
                aad: &aad,
            },
        )
        .map_err(|_| "Wrong passphrase, or the file was modified.".to_string())?;
    serde_json::from_slice(&plain).map_err(|e| format!("The backup content is not readable: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::{SessionKind, SessionProfile, SshProfile};

    fn payload() -> Payload {
        let mut lib = Library::default();
        lib.upsert(SessionProfile {
            id: "a".into(),
            name: "web".into(),
            folder: "Prod".into(),
            kind: SessionKind::Ssh(SshProfile {
                host: "192.0.2.1".into(),
                ..SshProfile::default()
            }),
            ..Default::default()
        });
        Payload {
            created: "2026-12-04T10:00:00Z".into(),
            app_version: "0.2.0".into(),
            library: lib,
            secrets: vec![SecretEntry {
                profile: "a".into(),
                which: "password".into(),
                value: "hunter2-secret".into(),
            }],
        }
    }

    #[test]
    fn round_trip_and_no_plaintext() {
        let p = payload();
        let enc = encrypt_with(&p, "correct horse battery", 10_000).unwrap();
        assert!(!enc.windows(14).any(|w| w == b"hunter2-secret"));
        assert!(!enc.windows(9).any(|w| w == b"192.0.2.1"));
        assert_eq!(decrypt(&enc, "correct horse battery").unwrap(), p);
    }

    #[test]
    fn wrong_passphrase_tamper_and_garbage() {
        let enc = encrypt_with(&payload(), "correct horse battery", 10_000).unwrap();
        assert!(
            decrypt(&enc, "wrong passphrase!")
                .unwrap_err()
                .contains("Wrong passphrase")
        );
        let mut bad = enc.clone();
        let n = bad.len();
        bad[n - 1] ^= 1;
        assert!(decrypt(&bad, "correct horse battery").is_err());
        let mut hdr = enc.clone();
        hdr[MAGIC.len() + 3] ^= 1; // iteration count is authenticated
        assert!(decrypt(&hdr, "correct horse battery").is_err());
        assert!(
            decrypt(b"hello", "x")
                .unwrap_err()
                .contains("not a facterm backup")
        );
        assert!(decrypt(MAGIC, "x").unwrap_err().contains("truncated"));
    }

    #[test]
    fn short_passphrase_refused_and_debug_hides_values() {
        assert!(encrypt(&payload(), "short").is_err());
        assert!(!format!("{:?}", payload()).contains("hunter2"));
    }

    #[test]
    fn secret_names_round_trip() {
        for s in [Secret::Password, Secret::Passphrase, Secret::ProxyPassword] {
            assert_eq!(secret_from_name(secret_name(s)), Some(s));
        }
        assert_eq!(secret_from_name("x"), None);
    }
}
