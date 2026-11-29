use base64::Engine;
use facterm_core::known_hosts::{HostCheck, KnownHosts, changed_message, fingerprint};

const BLOB_B64: &str = "AAAAC3NzaC1lZDI1NTE5AAAAILZbvCC9ujlzag74QcGR2mFxsNQRdiyhrZboJ2z9Eoan";

#[test]
fn fingerprint_matches_openssh_format() {
    let blob = base64::engine::general_purpose::STANDARD
        .decode(BLOB_B64)
        .unwrap();
    // `ssh-keygen -lf` on the same key.
    assert_eq!(
        fingerprint(&blob),
        "SHA256:xpnO9bBhjxcrEko4fDsmOJBDnKnTEbdCzZ2D4kmVxz0"
    );
}

#[test]
fn unknown_then_trusted() {
    let mut k = KnownHosts::default();
    assert_eq!(k.check("h", 22, "SHA256:a"), HostCheck::Unknown);
    k.trust("h", 22, "ssh-ed25519", "SHA256:a");
    assert_eq!(k.check("h", 22, "SHA256:a"), HostCheck::Trusted);
    assert_eq!(k.entries[0].algorithm, "ssh-ed25519");
    assert!(!k.entries[0].added.is_empty());
}

#[test]
fn changed_reports_expected() {
    let mut k = KnownHosts::default();
    k.trust("h", 22, "ssh-ed25519", "SHA256:a");
    assert_eq!(
        k.check("h", 22, "SHA256:b"),
        HostCheck::Changed {
            expected: "SHA256:a".into()
        }
    );
}

#[test]
fn trust_replaces_existing() {
    let mut k = KnownHosts::default();
    k.trust("h", 22, "ssh-ed25519", "SHA256:a");
    k.trust("h", 22, "ssh-rsa", "SHA256:b");
    assert_eq!(k.entries.len(), 1);
    assert_eq!(k.check("h", 22, "SHA256:b"), HostCheck::Trusted);
}

#[test]
fn remove_returns_false_when_absent() {
    let mut k = KnownHosts::default();
    assert!(!k.remove("h", 22));
    k.trust("h", 22, "x", "SHA256:a");
    assert!(k.remove("h", 22));
    assert_eq!(k.check("h", 22, "SHA256:a"), HostCheck::Unknown);
}

#[test]
fn ipv6_host_and_port_are_distinct_keys() {
    let mut k = KnownHosts::default();
    k.trust("::1", 22, "x", "SHA256:a");
    assert_eq!(k.check("::1", 2222, "SHA256:a"), HostCheck::Unknown);
    assert_eq!(k.check("::1", 22, "SHA256:a"), HostCheck::Trusted);
}

#[test]
fn hostname_case_is_ignored() {
    let mut k = KnownHosts::default();
    k.trust("Router.LAN", 22, "x", "SHA256:a");
    assert_eq!(k.check("router.lan", 22, "SHA256:a"), HostCheck::Trusted);
}

#[test]
fn changed_message_text() {
    assert_eq!(
        changed_message("h", 22, "SHA256:a", "SHA256:b"),
        "HOST KEY CHANGED for h:22. Expected SHA256:a, got SHA256:b. Connection refused: this may be a man-in-the-middle attack. Remove the old key in Settings → Known hosts if the change is expected."
    );
}

#[test]
fn known_hosts_roundtrip_through_store() {
    let dir = tempfile::tempdir().unwrap();
    let store = facterm_core::store::Store::new(dir.path().to_path_buf());
    let mut k = KnownHosts::default();
    k.trust("h", 22, "x", "SHA256:a");
    store.save(KnownHosts::FILE, &k).unwrap();
    let back: KnownHosts = store.load(KnownHosts::FILE).into_value();
    assert_eq!(back, k);
}
