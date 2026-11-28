use facterm_core::secrets::{
    FileStore, MemoryStore, Secret, SecretStore, StoreKind, secret_key, select_store,
};

#[test]
fn file_store_roundtrip_and_persists() {
    let dir = tempfile::tempdir().unwrap();
    {
        let s = FileStore::open(dir.path()).unwrap();
        s.set("a/password", "hunter2").unwrap();
        assert_eq!(s.get("a/password").unwrap().as_deref(), Some("hunter2"));
        assert_eq!(s.get("missing").unwrap(), None);
    }
    let s = FileStore::open(dir.path()).unwrap();
    assert_eq!(s.get("a/password").unwrap().as_deref(), Some("hunter2"));
    assert_eq!(s.kind(), StoreKind::EncryptedFile);
}

#[test]
fn file_store_ciphertext_has_no_plaintext() {
    let dir = tempfile::tempdir().unwrap();
    let s = FileStore::open(dir.path()).unwrap();
    s.set("a/password", "hunter2").unwrap();
    let bytes = std::fs::read(dir.path().join("secrets.bin")).unwrap();
    assert!(!bytes.windows(7).any(|w| w == b"hunter2"));
    assert!(!bytes.windows(10).any(|w| w == b"a/password"));
}

#[test]
fn file_store_wrong_key_is_error_not_panic() {
    let dir = tempfile::tempdir().unwrap();
    FileStore::open(dir.path()).unwrap().set("k", "v").unwrap();
    std::fs::write(dir.path().join("secret.key"), [7u8; 32]).unwrap();
    assert!(FileStore::open(dir.path()).is_err());
    // The unreadable file was moved aside; a fresh store opens afterwards.
    let names: Vec<String> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        names.iter().any(|n| n.starts_with("secrets.bin.bad-")),
        "{names:?}"
    );
    assert!(FileStore::open(dir.path()).is_ok());
}

#[cfg(unix)]
#[test]
fn key_file_is_private() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    FileStore::open(dir.path()).unwrap().set("k", "v").unwrap();
    let mode = std::fs::metadata(dir.path().join("secret.key"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
}

#[test]
fn select_store_falls_back_when_no_keychain() {
    let dir = tempfile::tempdir().unwrap();
    let s = select_store(dir.path(), false);
    assert_eq!(s.kind(), StoreKind::EncryptedFile);
    assert!(s.kind().is_weak());
    assert!(!StoreKind::Keychain.is_weak());
}

#[test]
fn delete_missing_is_ok() {
    let m = MemoryStore::default();
    m.delete("nope").unwrap();
    m.set("k", "v").unwrap();
    m.delete("k").unwrap();
    assert_eq!(m.get("k").unwrap(), None);
    let dir = tempfile::tempdir().unwrap();
    FileStore::open(dir.path()).unwrap().delete("nope").unwrap();
}

#[test]
fn secret_key_names() {
    assert_eq!(secret_key("abc", Secret::Password), "abc/password");
    assert_eq!(secret_key("abc", Secret::Passphrase), "abc/passphrase");
}

#[test]
#[ignore = "touches the real OS keychain"]
fn keyring_roundtrip() {
    let s = facterm_core::secrets::KeyringStore::new("facterm-test");
    s.set("probe/password", "x").unwrap();
    assert_eq!(s.get("probe/password").unwrap().as_deref(), Some("x"));
    s.delete("probe/password").unwrap();
    assert_eq!(s.get("probe/password").unwrap(), None);
}
