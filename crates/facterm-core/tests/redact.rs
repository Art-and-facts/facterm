use facterm_core::redact::{redact, tail_lines};

fn fixture() -> String {
    std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/ios-running-config.txt"),
    )
    .unwrap()
}

#[test]
fn fixture_has_no_secrets() {
    let r = redact(&fixture());
    for secret in [
        "$1$mERr$hx5rVt7rPNoS4wqbXKX7m0",
        "0822455D0A16",
        "$9$nhEmQVczB7dqsO",
        "104D000A0618",
        "1511021F0725",
        "MyRadiusKey123",
        "Publ1cR3ad",
        "s3cretRW",
        "Psk-Secret-99",
        "LocalPsk2024",
        "Hsrp-Key-1",
        "OspfMd5Key",
        "060506324F41",
        "NtpKey42",
        "SuperSecretWifi",
        "ghp_abcdefghijklmnopqrstuvwxyz0123456789ABCD",
        "DbPass!23",
        "203.0.113.2",
        "198.51.100.7",
        "2001:db8:1::2",
    ] {
        assert!(!r.contains(secret), "leaked {secret}:\n{r}");
    }
    // Useful context survives.
    for kept in [
        "hostname core-rtr-1",
        "10.1.1.1",
        "GigabitEthernet0/1",
        "FE80::1",
        "ssh -p 2222",
        "mkdir -p /var/log/very/long/path",
    ] {
        assert!(r.contains(kept), "lost {kept}:\n{r}");
    }
}

#[test]
fn pem_and_tokens() {
    let r = redact(
        "-----BEGIN RSA PRIVATE KEY-----\nMIIabc\n-----END RSA PRIVATE KEY-----\ntoken AbCdEfGhIjKlMnOpQrStUvWxYz0123456789",
    );
    assert!(
        r.contains("[REDACTED_CRYPTO_KEY]") && r.contains("[REDACTED_TOKEN]"),
        "{r}"
    );
}

#[test]
fn key_equals_value() {
    assert_eq!(redact("password=foo"), "password=[REDACTED_PASSWORD]");
    assert_eq!(redact("secret: bar"), "secret: [REDACTED_PASSWORD]");
}

#[test]
fn dash_p_only_for_password_tools() {
    assert_eq!(redact("ssh -p 2222 h"), "ssh -p 2222 h");
    assert_eq!(redact("mkdir -p x"), "mkdir -p x");
    assert!(!redact("sshpass -p hunter2 ssh h").contains("hunter2"));
}

#[test]
fn paths_are_kept() {
    let p = "/usr/local/lib/python3.12/site-packages/some_module/file.py";
    assert_eq!(redact(p), p);
}

#[test]
fn public_ip_redacted_private_kept() {
    assert_eq!(
        redact("8.8.8.8 10.0.0.1 172.16.5.4 192.168.1.1 999.1.1.1"),
        "[REDACTED_IP] 10.0.0.1 172.16.5.4 192.168.1.1 999.1.1.1"
    );
}

#[test]
fn ipv6_global_redacted_link_local_kept() {
    assert_eq!(
        redact("2a01:cb00::1 fe80::1 ::1"),
        "[REDACTED_IP] fe80::1 ::1"
    );
}

#[test]
fn tail_lines_caps() {
    let text: String = (0..1000).map(|i| format!("line {i}\n")).collect();
    let t = tail_lines(&text, 400, 60_000);
    assert_eq!(t.lines().count(), 400);
    assert!(t.starts_with("line 600"));
    let t = tail_lines(&text, 400, 100);
    assert!(t.len() <= 100);
    assert!(t.ends_with("line 999"));
}

#[test]
fn netmasks_are_kept() {
    assert_eq!(
        redact("ip address 10.1.1.1 255.255.255.0"),
        "ip address 10.1.1.1 255.255.255.0"
    );
    assert_eq!(
        redact("mask 255.255.255.252 wildcard 0.0.0.255"),
        "mask 255.255.255.252 wildcard 0.0.0.255"
    );
}
