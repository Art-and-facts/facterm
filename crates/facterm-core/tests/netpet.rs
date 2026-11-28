use facterm_core::import::netpet::{decrypt, import, netpet_dir_from};
use facterm_core::known_hosts::{HostCheck, KnownHosts};
use facterm_core::library::Library;
use facterm_core::profile::{SessionKind, SimFlavor, SshAuth, TagColor};
use facterm_core::secrets::{MemoryStore, Secret, SecretStore, ai_key, secret_key};
use std::path::{Path, PathBuf};

fn fixture(i: u32) -> Vec<u8> {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(format!("netpet-config-{i}.json"));
    std::fs::read(p).unwrap()
}

fn imported() -> (
    Library,
    MemoryStore,
    KnownHosts,
    facterm_core::import::ImportReport,
) {
    let v = decrypt(&fixture(1)).unwrap();
    let (mut lib, secrets, mut kh) = (
        Library::default(),
        MemoryStore::default(),
        KnownHosts::default(),
    );
    let r = import(&v, &mut lib, &secrets, &mut kh);
    (lib, secrets, kh, r)
}

#[test]
fn decrypts_conf_fixtures() {
    // Three files written by conf@10 with different random IVs (the salt is
    // the IV decoded as lossy UTF-8, so each IV exercises that path).
    for i in 1..=3 {
        let v = decrypt(&fixture(i)).unwrap_or_else(|e| panic!("fixture {i}: {e}"));
        assert_eq!(v["profiles"].as_array().unwrap().len(), 5, "fixture {i}");
    }
}

#[test]
fn plain_json_falls_back() {
    let v = decrypt(br#"{"profiles":[],"folders":["x"]}"#).unwrap();
    assert_eq!(v["folders"][0], "x");
}

#[test]
fn garbage_is_error() {
    assert!(decrypt(b"\x00\x01not json at all").is_err());
    assert!(decrypt(b"").is_err());
}

#[test]
fn import_maps_profiles_and_folders() {
    let (lib, _, _, r) = imported();
    assert_eq!(r.added, 5);
    // Local profiles carry port 0 in the Electron app: not a problem.
    assert!(r.problems.is_empty(), "{:?}", r.problems);
    assert_eq!(lib.folders, vec!["Lab", "Lab/Core", "Simulated Lab"]);

    let core = lib.get("a1").unwrap();
    assert_eq!(core.folder, "Lab/Core");
    assert_eq!(core.color, Some(TagColor::Red));
    let s = core.ssh().unwrap();
    assert_eq!(
        (s.host.as_str(), s.port, s.username.as_str(), s.auth),
        ("10.0.0.1", 22, "admin", SshAuth::Password)
    );

    let b = lib.get("b2").unwrap().ssh().unwrap();
    assert_eq!(b.auth, SshAuth::Key);
    assert_eq!(b.key_path.as_deref(), Some("~/.ssh/id_ed25519"));
    assert_eq!(b.port, 2222);

    assert!(matches!(
        lib.get("local").unwrap().kind,
        SessionKind::Local { shell: None }
    ));
    assert!(matches!(
        &lib.get("c3").unwrap().kind,
        SessionKind::Sim { flavor: SimFlavor::Cisco, host, username }
            if host == "10.20.0.1" && username == "netops"
    ));

    // v0.1 profile with only a host: baseline §1.1 defaults.
    let legacy = lib
        .profiles
        .iter()
        .find(|p| p.name == "legacy-only-host")
        .unwrap();
    assert_eq!(legacy.id.len(), 16);
    assert_eq!(legacy.ssh().unwrap().port, 22);
}

#[test]
fn import_moves_secrets_to_store_not_library() {
    let (lib, secrets, _, r) = imported();
    let json = serde_json::to_string(&lib).unwrap();
    assert!(!json.contains("hunter2"));
    assert!(!json.contains("\"pp\""));
    assert_eq!(
        secrets
            .get(&secret_key("a1", Secret::Password))
            .unwrap()
            .as_deref(),
        Some("hunter2")
    );
    assert_eq!(
        secrets
            .get(&secret_key("b2", Secret::Passphrase))
            .unwrap()
            .as_deref(),
        Some("pp")
    );
    assert_eq!(r.secrets_stored, 3); // 2 session secrets + the AI key
}

#[test]
fn import_twice_skips_existing() {
    let v = decrypt(&fixture(1)).unwrap();
    let (mut lib, secrets, mut kh) = (
        Library::default(),
        MemoryStore::default(),
        KnownHosts::default(),
    );
    import(&v, &mut lib, &secrets, &mut kh);
    let r = import(&v, &mut lib, &secrets, &mut kh);
    // The id-less legacy profile gets a fresh id each time, so it is matched
    // by name + host instead.
    assert_eq!((r.added, r.skipped_existing), (0, 5));
    assert_eq!(lib.profiles.len(), 5);
}

#[test]
fn import_known_hosts_and_ai_key() {
    let (_, secrets, kh, r) = imported();
    assert_eq!(r.known_hosts, 2);
    assert_eq!(kh.check("10.0.0.1", 22, "SHA256:abc"), HostCheck::Trusted);
    assert_eq!(
        kh.check("bastion.example", 2222, "SHA256:def"),
        HostCheck::Trusted
    );
    assert_eq!(
        secrets.get(&ai_key("anthropic")).unwrap().as_deref(),
        Some("sk-test")
    );
    let ai = r.ai.unwrap();
    assert_eq!(
        (ai.provider.as_str(), ai.model.as_str()),
        ("anthropic", "claude-x")
    );
    assert_eq!(ai.base_url, None);
}

#[test]
fn malformed_entries_are_reported_not_fatal() {
    let v = serde_json::json!({
        "profiles": [ 42, {"id": "x", "name": "ok", "type": "ssh", "host": "h", "port": 99999} ],
        "knownHosts": { "no-port-here": "SHA256:x" },
    });
    let (mut lib, secrets, mut kh) = (
        Library::default(),
        MemoryStore::default(),
        KnownHosts::default(),
    );
    let r = import(&v, &mut lib, &secrets, &mut kh);
    assert_eq!(r.added, 1);
    assert_eq!(lib.get("x").unwrap().ssh().unwrap().port, 22);
    assert!(r.problems.len() >= 2, "{:?}", r.problems);
}

#[test]
fn netpet_dir_honours_env() {
    assert_eq!(
        netpet_dir_from(Some("/tmp/x".into()), Some(PathBuf::from("/cfg"))),
        Some(PathBuf::from("/tmp/x"))
    );
    assert_eq!(
        netpet_dir_from(None, Some(PathBuf::from("/cfg"))),
        Some(PathBuf::from("/cfg/netpet"))
    );
    assert_eq!(netpet_dir_from(None, None), None);
}
