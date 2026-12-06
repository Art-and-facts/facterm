use facterm_core::library::{
    Library, QuickTarget, folder_ancestors, matches_filter, normalize_folder, parse_quick_connect,
};
use facterm_core::profile::{SessionKind, SessionProfile, SimFlavor, SshAuth, SshProfile};

fn ssh(id: &str, name: &str, folder: &str) -> SessionProfile {
    SessionProfile {
        id: id.into(),
        name: name.into(),
        folder: folder.into(),
        color: None,
        kind: SessionKind::Ssh(SshProfile {
            host: "10.0.0.1".into(),
            username: "admin".into(),
            ..SshProfile::default()
        }),
        ..Default::default()
    }
}

#[test]
fn ancestors_are_added_on_upsert() {
    let mut lib = Library::default();
    lib.upsert(ssh("1", "a", "a/b/c"));
    assert_eq!(lib.folders, vec!["a", "a/b", "a/b/c"]);
    assert_eq!(folder_ancestors("x/y"), vec!["x", "x/y"]);
    assert!(folder_ancestors("").is_empty());
}

#[test]
fn rename_folder_remaps_prefix_and_merges() {
    let mut lib = Library::default();
    lib.create_folder("a/x");
    lib.create_folder("b");
    lib.upsert(ssh("1", "s", "a/x"));
    lib.rename_folder("a", "b");
    assert_eq!(lib.folders, vec!["b", "b/x"]);
    assert_eq!(lib.get("1").unwrap().folder, "b/x");
}

#[test]
fn rename_does_not_touch_sibling_with_same_prefix() {
    let mut lib = Library::default();
    lib.create_folder("ab");
    lib.create_folder("a");
    lib.rename_folder("a", "z");
    assert_eq!(lib.folders, vec!["ab", "z"]);
}

#[test]
fn delete_folder_moves_sessions_to_deleted_folders_parent() {
    let mut lib = Library::default();
    lib.upsert(ssh("1", "s1", "a/b"));
    lib.upsert(ssh("2", "s2", "a/b/c"));
    lib.delete_folder("a/b");
    assert_eq!(lib.get("1").unwrap().folder, "a");
    assert_eq!(lib.get("2").unwrap().folder, "a");
    assert_eq!(lib.folders, vec!["a"]);
}

#[test]
fn move_profile_adds_ancestors() {
    let mut lib = Library::default();
    lib.upsert(ssh("1", "s", ""));
    lib.move_profile("1", "p/q");
    assert_eq!(lib.get("1").unwrap().folder, "p/q");
    assert_eq!(lib.folders, vec!["p", "p/q"]);
}

#[test]
fn normalize_folder_trims_parts() {
    assert_eq!(normalize_folder(" Prod / EU //"), "Prod/EU");
    assert_eq!(normalize_folder("   "), "");
}

#[test]
fn filter_requires_every_word() {
    let p = ssh("1", "edge-rtr", "Prod");
    assert!(matches_filter(&p, "prod rtr"));
    assert!(matches_filter(&p, "  "));
    assert!(!matches_filter(&p, "prod sw"));
    let sim = SessionProfile {
        id: "s".into(),
        name: "lab".into(),
        folder: String::new(),
        color: None,
        kind: SessionKind::Sim {
            flavor: SimFlavor::Cisco,
            host: "10.0.0.2".into(),
            username: "netops".into(),
        },
        ..Default::default()
    };
    assert!(matches_filter(&sim, "simulated"));
    assert!(matches_filter(&sim, "NETOPS"));
}

#[test]
fn quick_connect_forms() {
    let q = |s: &str| parse_quick_connect(s);
    assert_eq!(
        q("admin@10.0.0.1:2222"),
        Some(QuickTarget {
            user: Some("admin".into()),
            host: "10.0.0.1".into(),
            port: 2222
        })
    );
    assert_eq!(q("host").unwrap().port, 22);
    assert_eq!(q("  host  ").unwrap().host, "host");
    assert_eq!(q("[2001:db8::1]:22").unwrap().host, "2001:db8::1");
    let r = q("root@[::1]").unwrap();
    assert_eq!((r.user.as_deref(), r.host.as_str()), (Some("root"), "::1"));
    assert_eq!(q("2001:db8::1").unwrap().host, "2001:db8::1");
    for bad in ["h:0", "h:70000", "a b", "", "@h", "u@", "[::1", "h:"] {
        assert_eq!(q(bad), None, "{bad:?} should be rejected");
    }
}

#[test]
fn duplicate_appends_copy() {
    let mut lib = Library::default();
    lib.upsert(ssh("1", "rtr", "Lab"));
    assert_eq!(lib.duplicate("1", "2".into()), Some("2".to_string()));
    let d = lib.get("2").unwrap();
    assert_eq!(d.name, "rtr copy");
    assert_eq!(d.folder, "Lab");
    assert_eq!(lib.duplicate("missing", "3".into()), None);
}

#[test]
fn remove_returns_profile() {
    let mut lib = Library::default();
    lib.upsert(ssh("1", "rtr", ""));
    assert_eq!(lib.remove("1").unwrap().name, "rtr");
    assert!(lib.remove("1").is_none());
}

#[test]
fn ssh_profile_roundtrips_json() {
    let mut p = ssh("1", "rtr", "Lab");
    if let SessionKind::Ssh(s) = &mut p.kind {
        s.auth = SshAuth::Key;
        s.key_path = Some("~/.ssh/id_ed25519".into());
        s.jumps = vec!["bastion".into()];
        s.legacy_algorithms = true;
    }
    let json = serde_json::to_string(&p).unwrap();
    let back: SessionProfile = serde_json::from_str(&json).unwrap();
    assert_eq!(back, p);
    let d = SshProfile::default();
    assert_eq!(
        (d.port, d.keepalive_secs, d.auth),
        (22, 15, SshAuth::Password)
    );
}

#[test]
fn local_profile_json_from_stage1_still_loads() {
    let p: SessionProfile = serde_json::from_str(
        r#"{"id":"local","name":"Local shell","folder":"","color":null,"kind":{"type":"local","shell":null}}"#,
    )
    .unwrap();
    assert_eq!(p.type_label(), "LOCAL");
}

#[test]
fn minimal_ssh_json_gets_defaults() {
    let p: SessionProfile =
        serde_json::from_str(r#"{"id":"x","name":"n","kind":{"type":"ssh","host":"h"}}"#).unwrap();
    let SessionKind::Ssh(s) = p.kind else {
        panic!("not ssh")
    };
    assert_eq!((s.port, s.username.as_str()), (22, ""));
}

#[test]
fn new_ids_are_unique() {
    let a = facterm_core::library::new_id();
    assert_ne!(a, facterm_core::library::new_id());
    assert_eq!(a.len(), 36);
}

// ------------------------------------------------------------- stage 3 types

use facterm_core::profile::{
    Flow, Newline, Parity, ProxyConfig, ProxyKind, SerialProfile, TelnetProfile,
};

fn wrap(kind: SessionKind) -> SessionProfile {
    SessionProfile {
        id: "x".into(),
        name: "dev".into(),
        folder: String::new(),
        color: None,
        kind,
        ..Default::default()
    }
}

#[test]
fn telnet_and_serial_roundtrip_json() {
    let t = wrap(SessionKind::Telnet(TelnetProfile {
        host: "10.0.0.9".into(),
        port: 2323,
        newline: Newline::CrNul,
        keepalive_secs: 30,
        proxy: Some(ProxyConfig {
            kind: ProxyKind::Socks5,
            host: "proxy".into(),
            port: 1080,
            username: "u".into(),
            command: String::new(),
        }),
    }));
    let s = wrap(SessionKind::Serial(SerialProfile {
        port: Some("/dev/ttyUSB0".into()),
        baud: 115_200,
        data_bits: 7,
        stop_bits: 2,
        parity: Parity::Even,
        flow: Flow::RtsCts,
    }));
    for p in [t, s] {
        let back: SessionProfile =
            serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        assert_eq!(back, p);
    }
}

#[test]
fn stage2_ssh_json_without_proxy_still_loads() {
    let p: SessionProfile =
        serde_json::from_str(r#"{"id":"x","name":"n","kind":{"type":"ssh","host":"h","port":22}}"#)
            .unwrap();
    assert!(p.ssh().unwrap().proxy.is_none());
}

#[test]
fn serial_defaults() {
    let s = SerialProfile::default();
    assert_eq!(
        (
            s.port.as_deref(),
            s.baud,
            s.data_bits,
            s.stop_bits,
            s.parity,
            s.flow
        ),
        (None, 9600, 8, 1, Parity::None, Flow::None)
    );
    let t = TelnetProfile::default();
    assert_eq!(
        (t.port, t.newline, t.keepalive_secs),
        (23, Newline::CrLf, 60)
    );
    assert_eq!(wrap(SessionKind::Serial(s)).type_label(), "SERIAL");
    assert_eq!(wrap(SessionKind::Telnet(t)).type_label(), "TELNET");
}

#[test]
fn filter_matches_telnet_host_and_serial_port() {
    let t = wrap(SessionKind::Telnet(TelnetProfile {
        host: "core-sw".into(),
        ..TelnetProfile::default()
    }));
    assert!(matches_filter(&t, "core telnet"));
    let s = wrap(SessionKind::Serial(SerialProfile {
        port: Some("COM3".into()),
        ..SerialProfile::default()
    }));
    assert!(matches_filter(&s, "com3 serial"));
}
