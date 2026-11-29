//! Secrets (session passwords, key passphrases, AI keys): the OS keychain when
//! available, otherwise an encrypted file whose key sits next to it (weaker).

use crate::store::{move_aside, write_atomic};
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Nonce};
use parking_lot::Mutex;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecretError(pub String);

impl std::fmt::Display for SecretError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for SecretError {}

fn err(e: impl std::fmt::Display) -> SecretError {
    SecretError(e.to_string())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoreKind {
    Keychain,
    EncryptedFile,
    Memory,
}

impl StoreKind {
    /// True when secrets are protected only by a key stored on the same disk.
    pub fn is_weak(self) -> bool {
        self == StoreKind::EncryptedFile
    }
}

pub trait SecretStore: Send + Sync {
    fn get(&self, key: &str) -> Result<Option<String>, SecretError>;
    fn set(&self, key: &str, value: &str) -> Result<(), SecretError>;
    /// Deleting a missing key is not an error.
    fn delete(&self, key: &str) -> Result<(), SecretError>;
    fn kind(&self) -> StoreKind;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Secret {
    Password,
    Passphrase,
    ProxyPassword,
}

/// `"<profile id>/password"` or `"<profile id>/passphrase"`.
pub fn secret_key(profile_id: &str, which: Secret) -> String {
    match which {
        Secret::Password => format!("{profile_id}/password"),
        Secret::Passphrase => format!("{profile_id}/passphrase"),
        Secret::ProxyPassword => format!("{profile_id}/proxy"),
    }
}

/// `"ai/<provider>"`.
pub fn ai_key(provider: &str) -> String {
    format!("ai/{provider}")
}

// ---------------------------------------------------------------- keychain

pub struct KeyringStore {
    service: String,
}

impl KeyringStore {
    pub fn new(service: &str) -> KeyringStore {
        KeyringStore {
            service: service.to_string(),
        }
    }

    fn entry(&self, key: &str) -> Result<keyring::Entry, SecretError> {
        keyring::Entry::new(&self.service, key).map_err(err)
    }
}

impl SecretStore for KeyringStore {
    fn get(&self, key: &str) -> Result<Option<String>, SecretError> {
        match self.entry(key)?.get_password() {
            Ok(v) => Ok(Some(v)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(err(e)),
        }
    }

    fn set(&self, key: &str, value: &str) -> Result<(), SecretError> {
        self.entry(key)?.set_password(value).map_err(err)
    }

    fn delete(&self, key: &str) -> Result<(), SecretError> {
        match self.entry(key)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(err(e)),
        }
    }

    fn kind(&self) -> StoreKind {
        StoreKind::Keychain
    }
}

/// True when the OS keychain initialises and accepts a write/delete round trip.
pub fn keychain_available() -> bool {
    if keyring::Entry::store_status().is_err() {
        return false;
    }
    let probe = KeyringStore::new("facterm");
    probe.set("facterm-probe", "1").is_ok() && probe.delete("facterm-probe").is_ok()
}

// ---------------------------------------------------------- encrypted file

const DATA_FILE: &str = "secrets.bin";
const KEY_FILE: &str = "secret.key";
const NONCE_LEN: usize = 12;

pub struct FileStore {
    data: PathBuf,
    cipher: ChaCha20Poly1305,
    map: Mutex<BTreeMap<String, String>>,
}

impl FileStore {
    /// Open (or create) the store in `dir`. A file that cannot be decrypted is
    /// moved aside as `secrets.bin.bad-<ts>` and reported as an error.
    pub fn open(dir: &Path) -> Result<FileStore, SecretError> {
        std::fs::create_dir_all(dir).map_err(err)?;
        let key = load_or_create_key(&dir.join(KEY_FILE))?;
        let cipher = ChaCha20Poly1305::new_from_slice(&key).map_err(err)?;
        let data = dir.join(DATA_FILE);
        let map = match std::fs::read(&data) {
            Ok(bytes) => match decrypt(&cipher, &bytes) {
                Some(map) => map,
                None => {
                    let moved = move_aside(&data).map_err(err)?;
                    return Err(SecretError(format!(
                        "Saved passwords could not be decrypted and were moved to {}.",
                        moved.display()
                    )));
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => BTreeMap::new(),
            Err(e) => return Err(err(e)),
        };
        Ok(FileStore {
            data,
            cipher,
            map: Mutex::new(map),
        })
    }

    fn flush(&self, map: &BTreeMap<String, String>) -> Result<(), SecretError> {
        let plain = serde_json::to_vec(map).map_err(err)?;
        let mut nonce = [0u8; NONCE_LEN];
        getrandom::fill(&mut nonce).map_err(err)?;
        let sealed = self
            .cipher
            .encrypt(&Nonce::from(nonce), plain.as_slice())
            .map_err(|_| SecretError("encryption failed".into()))?;
        let mut out = nonce.to_vec();
        out.extend_from_slice(&sealed);
        write_atomic(&self.data, &out).map_err(err)
    }
}

fn decrypt(cipher: &ChaCha20Poly1305, bytes: &[u8]) -> Option<BTreeMap<String, String>> {
    if bytes.len() < NONCE_LEN {
        return None;
    }
    let (nonce, sealed) = bytes.split_at(NONCE_LEN);
    let nonce: [u8; NONCE_LEN] = nonce.try_into().ok()?;
    let plain = cipher.decrypt(&Nonce::from(nonce), sealed).ok()?;
    serde_json::from_slice(&plain).ok()
}

fn load_or_create_key(path: &Path) -> Result<Vec<u8>, SecretError> {
    match std::fs::read(path) {
        Ok(k) if k.len() == 32 => return Ok(k),
        Ok(_) => {
            return Err(SecretError(format!(
                "{} is not a valid key",
                path.display()
            )));
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(err(e)),
    }
    let mut key = vec![0u8; 32];
    getrandom::fill(&mut key).map_err(err)?;
    write_private(path, &key)?;
    Ok(key)
}

fn write_private(path: &Path, bytes: &[u8]) -> Result<(), SecretError> {
    use std::io::Write;
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(path).map_err(err)?;
    f.write_all(bytes).map_err(err)?;
    f.sync_all().map_err(err)
}

impl SecretStore for FileStore {
    fn get(&self, key: &str) -> Result<Option<String>, SecretError> {
        Ok(self.map.lock().get(key).cloned())
    }

    fn set(&self, key: &str, value: &str) -> Result<(), SecretError> {
        let mut map = self.map.lock();
        map.insert(key.to_string(), value.to_string());
        self.flush(&map)
    }

    fn delete(&self, key: &str) -> Result<(), SecretError> {
        let mut map = self.map.lock();
        if map.remove(key).is_some() {
            self.flush(&map)?;
        }
        Ok(())
    }

    fn kind(&self) -> StoreKind {
        StoreKind::EncryptedFile
    }
}

// ------------------------------------------------------------------ memory

#[derive(Default)]
pub struct MemoryStore {
    map: Mutex<BTreeMap<String, String>>,
}

impl SecretStore for MemoryStore {
    fn get(&self, key: &str) -> Result<Option<String>, SecretError> {
        Ok(self.map.lock().get(key).cloned())
    }

    fn set(&self, key: &str, value: &str) -> Result<(), SecretError> {
        self.map.lock().insert(key.to_string(), value.to_string());
        Ok(())
    }

    fn delete(&self, key: &str) -> Result<(), SecretError> {
        self.map.lock().remove(key);
        Ok(())
    }

    fn kind(&self) -> StoreKind {
        StoreKind::Memory
    }
}

/// The keychain when `keychain_ok`, else the encrypted file in `dir`. If even
/// the file cannot be opened, secrets live in memory for this run only, and the
/// returned notice says why.
pub fn open_store(dir: &Path, keychain_ok: bool) -> (Arc<dyn SecretStore>, Option<String>) {
    if keychain_ok {
        return (Arc::new(KeyringStore::new("facterm")), None);
    }
    match FileStore::open(dir) {
        Ok(s) => (Arc::new(s), None),
        Err(e) => (
            Arc::new(MemoryStore::default()),
            Some(format!(
                "{e} Passwords entered now are kept only until facterm quits."
            )),
        ),
    }
}

/// [`open_store`] without the notice.
pub fn select_store(dir: &Path, keychain_ok: bool) -> Arc<dyn SecretStore> {
    open_store(dir, keychain_ok).0
}
