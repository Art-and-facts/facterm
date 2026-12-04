//! Import from the Electron app's `netpet-config.json` (baseline spec §1.5–1.6).

use super::{AiImport, ImportReport};
use crate::known_hosts::KnownHosts;
use crate::library::{Library, normalize_folder};
use crate::profile::{SessionKind, SessionProfile, SimFlavor, SshAuth, SshProfile, TagColor};
use crate::secrets::{Secret, SecretStore, ai_key, secret_key};
use aes::cipher::{BlockModeDecrypt, KeyIvInit, block_padding::Pkcs7};
use serde_json::Value;
use std::path::PathBuf;

pub const FILE_NAME: &str = "netpet-config.json";
const PASSWORD: &[u8] = b"netpet-local-v1";

/// The Electron app's data folder: `$FACTERM_USER_DATA`, else `<config>/netpet`.
pub fn netpet_dir() -> Option<PathBuf> {
    netpet_dir_from(
        std::env::var_os("FACTERM_USER_DATA").map(PathBuf::from),
        directories::BaseDirs::new().map(|b| b.config_dir().to_path_buf()),
    )
}

pub fn netpet_dir_from(env: Option<PathBuf>, config_dir: Option<PathBuf>) -> Option<PathBuf> {
    env.or_else(|| config_dir.map(|c| c.join("netpet")))
}

/// Decrypt conf's `IV(16) ':' AES-256-CBC` format, falling back to plain JSON.
pub fn decrypt(bytes: &[u8]) -> Result<Value, String> {
    if bytes.len() > 17
        && bytes[16] == b':'
        && let Some(plain) = decrypt_conf(bytes)
        && let Ok(v) = serde_json::from_slice::<Value>(&plain)
    {
        return Ok(v);
    }
    serde_json::from_slice::<Value>(bytes)
        .map_err(|_| "The file is neither a facterm (Electron) store nor JSON.".to_string())
}

fn decrypt_conf(bytes: &[u8]) -> Option<Vec<u8>> {
    let iv: [u8; 16] = bytes[..16].try_into().ok()?;
    // conf passes `iv.toString()` (lossy UTF-8) to PBKDF2 as the salt.
    let salt = String::from_utf8_lossy(&iv);
    let mut key = [0u8; 32];
    pbkdf2::pbkdf2_hmac::<sha2::Sha512>(PASSWORD, salt.as_bytes(), 10_000, &mut key);
    cbc::Decryptor::<aes::Aes256>::new(&key.into(), &iv.into())
        .decrypt_padded_vec::<Pkcs7>(&bytes[17..])
        .ok()
}

/// Merge the decoded store into the library. Secrets go to `secrets`, never
/// into the library. Profiles already present are skipped.
pub fn import(
    v: &Value,
    lib: &mut Library,
    secrets: &dyn SecretStore,
    known: &mut KnownHosts,
) -> ImportReport {
    let mut r = ImportReport::default();

    for f in v["folders"].as_array().into_iter().flatten() {
        if let Some(f) = f.as_str() {
            lib.create_folder(f);
        }
    }

    for (i, p) in v["profiles"].as_array().into_iter().flatten().enumerate() {
        let Some(obj) = p.as_object() else {
            r.problems.push(format!(
                "Saved session #{} is not readable and was skipped.",
                i + 1
            ));
            continue;
        };
        let s = |k: &str| obj.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        let host = s("host");
        let name = obj
            .get("name")
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| (!host.is_empty()).then(|| host.clone()))
            .unwrap_or_else(|| "session".to_string());
        let given_id = obj.get("id").and_then(Value::as_str).map(str::to_string);

        let exists = match &given_id {
            Some(id) => lib.get(id).is_some(),
            None => lib
                .profiles
                .iter()
                .any(|q| q.name == name && host_of(q) == host),
        };
        if exists {
            r.skipped_existing += 1;
            continue;
        }

        let ty = s("type");
        let port = match obj.get("port") {
            // Only SSH sessions use the port (local ones carry 0).
            _ if ty == "local" || ty == "sim" => 22,
            None | Some(Value::Null) => 22,
            Some(n) => match n.as_u64().filter(|&n| (1..=65535).contains(&n)) {
                Some(n) => n as u16,
                None => {
                    r.problems
                        .push(format!("\"{name}\": port {n} is not valid; using 22."));
                    22
                }
            },
        };
        let kind = match ty.as_str() {
            "local" => SessionKind::Local { shell: None },
            "sim" => SessionKind::Sim {
                flavor: if s("flavor") == "cisco" {
                    SimFlavor::Cisco
                } else {
                    SimFlavor::Linux
                },
                host: host.clone(),
                username: s("username"),
            },
            _ => SessionKind::Ssh(SshProfile {
                host: host.clone(),
                port,
                username: s("username"),
                auth: match s("authMethod").as_str() {
                    "privateKey" => SshAuth::Key,
                    "agent" => SshAuth::Agent,
                    _ => SshAuth::Password,
                },
                key_path: Some(s("privateKeyPath")).filter(|k| !k.is_empty()),
                ..SshProfile::default()
            }),
        };
        let id = given_id.unwrap_or_else(random_hex_id);
        let is_ssh = matches!(kind, SessionKind::Ssh(_));
        lib.upsert(SessionProfile {
            id: id.clone(),
            name: name.clone(),
            folder: normalize_folder(&s("folder")),
            color: obj
                .get("color")
                .and_then(|c| serde_json::from_value::<TagColor>(c.clone()).ok()),
            kind,
            ..Default::default()
        });
        r.added += 1;

        if is_ssh {
            for (field, which) in [
                ("password", Secret::Password),
                ("passphrase", Secret::Passphrase),
            ] {
                let value = s(field);
                if value.is_empty() {
                    continue;
                }
                match secrets.set(&secret_key(&id, which), &value) {
                    Ok(()) => r.secrets_stored += 1,
                    Err(e) => r.problems.push(format!(
                        "\"{name}\": the saved {field} could not be stored ({e})."
                    )),
                }
            }
        }
    }

    for (k, fp) in v["knownHosts"].as_object().into_iter().flatten() {
        let parsed = k
            .rsplit_once(':')
            .and_then(|(h, p)| Some((h, p.parse::<u16>().ok()?)))
            .filter(|(h, _)| !h.is_empty());
        match (parsed, fp.as_str()) {
            (Some((h, p)), Some(fp)) => {
                known.trust(h, p, "unknown", fp);
                r.known_hosts += 1;
            }
            _ => r.problems.push(format!(
                "Known host \"{k}\" is not in host:port form and was skipped."
            )),
        }
    }

    if let Some(ai) = v["aiSettings"].as_object() {
        let s = |k: &str| ai.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        let provider = s("provider");
        if !provider.is_empty() {
            let key = s("apiKey");
            if !key.is_empty() {
                match secrets.set(&ai_key(&provider), &key) {
                    Ok(()) => r.secrets_stored += 1,
                    Err(e) => r
                        .problems
                        .push(format!("The AI key could not be stored ({e}).")),
                }
            }
            r.ai = Some(AiImport {
                provider,
                model: s("model"),
                base_url: Some(s("baseUrl")).filter(|b| !b.is_empty()),
            });
        }
    }
    r
}

fn host_of(p: &SessionProfile) -> String {
    match &p.kind {
        SessionKind::Ssh(s) => s.host.clone(),
        SessionKind::Sim { host, .. } | SessionKind::Unsupported { host, .. } => host.clone(),
        SessionKind::Telnet(t) => t.host.clone(),
        SessionKind::Rdp(r) => r.host.clone(),
        SessionKind::Vnc(v) => v.host.clone(),
        SessionKind::Web(w) => w.url.clone(),
        SessionKind::Local { .. } | SessionKind::Serial(_) => String::new(),
    }
}

/// 16 hex characters, like the Electron app's `randomBytes(8)` ids.
fn random_hex_id() -> String {
    let mut b = [0u8; 8];
    if getrandom::fill(&mut b).is_err() {
        return crate::library::new_id();
    }
    b.iter().map(|x| format!("{x:02x}")).collect()
}
