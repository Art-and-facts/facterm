use facterm_core::import::framework::{Candidate, Parsed};
use facterm_core::import::remmina::{
    RemminaImporter, decrypt_password, parse_keyfile, pref_secret,
};
use facterm_core::import::{
    Confidence, ImportFile, SecretState, Selection, SessionImporter, Severity, all_importers,
};
use facterm_core::library::Library;
use facterm_core::profile::{ForwardKind, ProxyKind, SessionKind, SshAuth};
use facterm_core::secrets::Secret;

const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/remmina");

fn file(name: &str) -> ImportFile {
    let p = std::path::Path::new(DIR).join(name);
    let bytes = std::fs::read(&p).unwrap();
    ImportFile::new(p.to_string_lossy(), bytes)
}

/// Every fixture of the folder, as the UI passes a directory.
fn all_files(with_pref: bool) -> Vec<ImportFile> {
    let mut names: Vec<String> = std::fs::read_dir(DIR)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".remmina") || (with_pref && n == "remmina.pref"))
        .collect();
    names.sort();
    names.iter().map(|n| file(n)).collect()
}

fn cand<'a>(p: &'a Parsed, name: &str) -> &'a Candidate {
    p.candidates
        .iter()
        .find(|c| c.profile.name == name)
        .unwrap_or_else(|| {
            panic!(
                "{name} missing: {:?}",
                p.candidates
                    .iter()
                    .map(|c| &c.profile.name)
                    .collect::<Vec<_>>()
            )
        })
}

fn secret(c: &Candidate, which: Secret) -> Option<&SecretState> {
    c.secrets.iter().find(|(s, _)| *s == which).map(|(_, v)| v)
}

fn issues_for<'a>(p: &'a Parsed, c: &Candidate) -> Vec<&'a str> {
    p.issues
        .iter()
        .filter(|i| i.candidate.as_deref() == Some(c.key.as_str()))
        .map(|i| i.message.as_str())
        .collect()
}

#[test]
fn decrypts_values_made_with_openssl() {
    let (kf, _) = parse_keyfile(&String::from_utf8(file("remmina.pref").bytes).unwrap());
    let s = pref_secret(&kf).unwrap();
    assert_eq!(
        decrypt_password(&s, "0CzJSYdIWLZgr5VtPr0KvQ==").as_deref(),
        Some("Corr3ct-Horse")
    );
    assert_eq!(
        decrypt_password(&s, "jgrQwgwzUJSmOfERX3XG5zj7Q+LKWUpH").as_deref(),
        Some("key-passphrase-x")
    );
    assert_eq!(
        decrypt_password(&s, "/sjA/DxJhNgPZQq/RnVi/A==").as_deref(),
        Some("exactly8")
    );
    let wrong = [0x55u8; 32];
    assert_eq!(decrypt_password(&wrong, "0CzJSYdIWLZgr5VtPr0KvQ=="), None);
}

#[test]
fn detect_and_registry() {
    let r = RemminaImporter;
    assert_eq!(r.detect(&file("core-switch.remmina")), Confidence::Yes);
    assert_eq!(r.detect(&file("remmina.pref")), Confidence::Yes);
    assert_eq!(r.detect(&file("garbage.remmina")), Confidence::Maybe);
    assert_eq!(r.detect(&ImportFile::new("x.txt", "hello")), Confidence::No);
    let all = all_importers();
    let found = facterm_core::import::framework::detect(&all, &file("kvm-vnc.remmina")).unwrap();
    assert_eq!(found.id(), "remmina");
}

#[test]
fn ssh_profiles() {
    let p = RemminaImporter.parse(&all_files(true));
    let c = cand(&p, "core-switch");
    assert_eq!(c.profile.folder, "Lab/Core");
    assert_eq!(
        c.profile.origin.as_deref(),
        Some("remmina:core-switch.remmina")
    );
    let SessionKind::Ssh(s) = &c.profile.kind else {
        panic!()
    };
    assert_eq!((s.host.as_str(), s.port), ("192.0.2.10", 2222));
    assert_eq!(s.username, "netops");
    assert_eq!(s.auth, SshAuth::Key);
    assert_eq!(s.key_path.as_deref(), Some("/home/user/.ssh/id_ed25519"));
    assert!(s.compression);
    let proxy = s.proxy.as_ref().unwrap();
    assert_eq!(proxy.kind, ProxyKind::Command);
    assert_eq!(proxy.command, "nc -X 5 -x 192.0.2.1:1080 %host %port");
    assert_eq!(
        secret(c, Secret::Passphrase),
        Some(&SecretState::Available("key-passphrase-x".into()))
    );
    assert!(
        secret(c, Secret::Password).is_none(),
        "key auth: no password"
    );
    assert!(
        c.unsupported
            .contains(&"run_line = show version".to_string())
    );
    assert!(c.unsupported.contains(&"ssh_charset = UTF-8".to_string()));
    assert!(!c.unsupported.iter().any(|u| u.starts_with("window_")));
    assert!(!c.unsupported.iter().any(|u| u.contains("[fr]")));

    // CRLF, BOM, IPv6 in brackets, duplicate key: the last one wins.
    let w = cand(&p, "web01 password");
    assert_eq!(w.profile.folder, "Prod");
    let SessionKind::Ssh(s) = &w.profile.kind else {
        panic!()
    };
    assert_eq!((s.host.as_str(), s.port), ("2001:db8::22", 2200));
    assert_eq!(s.auth, SshAuth::Password);
    assert_eq!(
        secret(w, Secret::Password),
        Some(&SecretState::Available("Corr3ct-Horse".into()))
    );
    let e = cand(&p, "exact block");
    assert_eq!(
        secret(e, Secret::Password),
        Some(&SecretState::Available("exactly8".into()))
    );

    // Before Remmina 1.4: ssh_username / ssh_auth on an SSH profile.
    let l = cand(&p, "legacy box");
    let SessionKind::Ssh(s) = &l.profile.kind else {
        panic!()
    };
    assert_eq!(s.username, "olduser");
    assert_eq!(s.auth, SshAuth::Agent);
    assert!(s.jumps.is_empty(), "a tunnel through itself is dropped");
    assert!(l.unsupported.is_empty(), "{:?}", l.unsupported);

    let f = cand(&p, "files");
    assert!(
        matches!(&f.profile.kind, SessionKind::Ssh(s) if s.auth == SshAuth::Agent && s.port == 22)
    );
    assert!(issues_for(&p, f).iter().any(|m| m.contains("SFTP")));
}

#[test]
fn rdp_profiles_and_tunnel_forward() {
    let p = RemminaImporter.parse(&all_files(true));
    let c = cand(&p, "dc01");
    let SessionKind::Rdp(r) = &c.profile.kind else {
        panic!()
    };
    assert_eq!((r.host.as_str(), r.port), ("dc01.example.com", 3390));
    assert_eq!(
        (r.username.as_str(), r.domain.as_str()),
        ("administrator", "EXAMPLE")
    );
    assert_eq!((r.width, r.height), (Some(1600), Some(900)));
    assert_eq!(r.color_depth, Some(16));
    assert_eq!(r.gateway, "rdg.example.com");
    assert!(r.drives && r.audio && r.ignore_certificate && r.admin);
    assert!(!r.clipboard);
    assert_eq!(
        secret(c, Secret::Password),
        Some(&SecretState::Encrypted),
        "keyring"
    );
    assert!(c.unsupported.contains(&"shareprinter = 1".to_string()));
    assert!(
        c.unsupported
            .contains(&"gateway_username = gwuser".to_string())
    );
    assert!(
        c.unsupported
            .contains(&"gateway_password (value hidden, not imported)".to_string())
    );
    // The tunnel helper carries a forward and is a normal session.
    let t = cand(&p, "jump@bastion.example.com (SSH tunnel)");
    assert!(!t.helper);
    let SessionKind::Ssh(s) = &t.profile.kind else {
        panic!()
    };
    assert_eq!((s.host.as_str(), s.port), ("bastion.example.com", 2022));
    let fw = s.forwards.iter().find(|f| f.label == "RDP dc01").unwrap();
    assert_eq!(fw.kind, ForwardKind::Local);
    assert_eq!(
        (fw.bind_address.as_str(), fw.bind_port),
        ("127.0.0.1", 4732)
    );
    assert_eq!(
        (fw.dest_host.as_str(), fw.dest_port),
        ("dc01.example.com", 3390)
    );
    assert_eq!(
        secret(t, Secret::Password),
        Some(&SecretState::Available("tunnel-pw-01".into()))
    );
    assert!(
        issues_for(&p, c)
            .iter()
            .any(|m| m.contains("127.0.0.1:4732"))
    );

    // Old keys: resolution=WxH, sharefolder, automatic colour depth, ssh_*.
    let l = cand(&p, "legacy rdp");
    let SessionKind::Rdp(r) = &l.profile.kind else {
        panic!()
    };
    assert_eq!((r.width, r.height), (Some(1280), Some(800)));
    assert!(r.drives);
    assert!(!r.audio);
    assert_eq!(r.color_depth, None);
    assert_eq!(secret(l, Secret::Password), Some(&SecretState::Prompt));
    assert!(issues_for(&p, l).iter().any(|m| m.contains("SSH tunnel")));
}

#[test]
fn vnc_web_and_unsupported() {
    let p = RemminaImporter.parse(&all_files(true));
    let v = cand(&p, "kvm console");
    let SessionKind::Vnc(vnc) = &v.profile.kind else {
        panic!()
    };
    assert_eq!(vnc.port, 5901, "display :1");
    assert_eq!(vnc.host, "127.0.0.1", "ssh_tunnel_loopback");
    assert!(vnc.view_only);
    assert_eq!(
        secret(v, Secret::Password),
        Some(&SecretState::Available("vnc!pass".into()))
    );
    let tkey = vnc.ssh_tunnel.as_ref().unwrap();
    let t = p.candidates.iter().find(|c| &c.key == tkey).unwrap();
    assert_eq!(
        t.profile.name, "jump@bastion.example.com (SSH tunnel)",
        "shared with dc01"
    );
    assert_eq!(
        p.candidates
            .iter()
            .filter(|c| c.profile.name.ends_with("(SSH tunnel)"))
            .count(),
        1
    );
    let w = cand(&p, "wiki");
    assert!(
        matches!(&w.profile.kind, SessionKind::Web(u) if u.url == "https://wiki.example.com/start")
    );
    let i = cand(&p, "reverse vnc");
    assert!(
        matches!(&i.profile.kind, SessionKind::Unsupported { kind_name, port, .. } if kind_name == "VNC (incoming)" && *port == 5500)
    );
    let s = cand(&p, "vm spice");
    assert!(
        matches!(&s.profile.kind, SessionKind::Unsupported { kind_name, host, port, .. } if kind_name == "SPICE" && host == "192.0.2.50" && *port == 5930)
    );
    assert!(s.unsupported.contains(&"usetls = true".to_string()));
}

#[test]
fn invalid_files_are_reported() {
    let p = RemminaImporter.parse(&all_files(true));
    let errors: Vec<&str> = p
        .issues
        .iter()
        .filter(|i| i.severity == Severity::Error && i.candidate.is_none())
        .map(|i| i.message.as_str())
        .collect();
    assert!(errors.iter().any(|m| m.starts_with("garbage.remmina")));
    assert!(errors.iter().any(|m| m.starts_with("no-group.remmina")));
    assert!(errors.iter().any(|m| m.starts_with("no-name.remmina")));
    assert!(p.candidates.iter().all(|c| c.profile.name != "wrong group"));
}

#[test]
fn without_pref_passwords_are_encrypted() {
    let p = RemminaImporter.parse(&all_files(false));
    let w = cand(&p, "web01 password");
    assert_eq!(secret(w, Secret::Password), Some(&SecretState::Encrypted));
    assert!(p.issues.iter().any(|i| i.message.contains("remmina.pref")));
}

#[test]
fn secrets_never_leak_into_text() {
    let files = all_files(true);
    let p = RemminaImporter.parse(&files);
    let lib = Library::default();
    let preview = RemminaImporter.preview(&p, &lib);
    let mut sel = Selection::defaults(&preview);
    sel.import_secrets = true;
    let out = RemminaImporter.import(&p, &sel, &lib);
    assert!(out.secrets.len() >= 4);
    let text = format!(
        "{}{:?}{:?}{:?}",
        out.report.text(),
        p.issues,
        preview
            .rows
            .iter()
            .map(|r| &r.unsupported)
            .collect::<Vec<_>>(),
        p.candidates
    );
    for s in [
        "Corr3ct-Horse",
        "tunnel-pw-01",
        "vnc!pass",
        "key-passphrase-x",
    ] {
        // ("exactly8" is also part of a file name, so it is not checked here.)
        assert!(!text.contains(s), "{s} leaked");
    }
    // Every candidate is valid and the VNC tunnel is mapped to a real id.
    assert!(
        preview.rows.iter().all(|r| r.invalid.is_empty()),
        "{:?}",
        preview.rows
    );
    let vnc = out
        .profiles
        .iter()
        .find(|p| p.name == "kvm console")
        .unwrap();
    let SessionKind::Vnc(v) = &vnc.kind else {
        panic!()
    };
    let tid = v.ssh_tunnel.as_ref().unwrap();
    assert!(out.profiles.iter().any(|p| &p.id == tid));
}

#[test]
fn never_panics_on_odd_input() {
    let odd: [&[u8]; 8] = [
        b"",
        b"[",
        b"[]\n=\n",
        b"[remmina]\nname=x\nprotocol=VNC\nserver=[::1\n",
        b"[remmina]\nname=x\nprotocol=RDP\nserver=h:99999\nresolution=x\ncolordepth=-1\n",
        b"[remmina]\nname=x\nprotocol=SSH\nssh_tunnel_enabled=t\nssh_tunnel_server=:\nssh_auth=999999999999999\n",
        b"\xff\xfe[\x00r\x00",
        b"[remmina]\nname=\\\nprotocol=\xc3\nserver=h:-1\n",
    ];
    for (i, b) in odd.iter().enumerate() {
        let f = ImportFile::new(format!("odd{i}.remmina"), b.to_vec());
        let p = RemminaImporter.parse(std::slice::from_ref(&f));
        let _ = RemminaImporter.preview(&p, &Library::default());
        let _ = RemminaImporter.detect(&f);
    }
}
