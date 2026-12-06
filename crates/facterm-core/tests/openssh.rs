use facterm_core::import::framework::{self, Candidate, Confidence, ImportFile, Parsed, Severity};
use facterm_core::import::openssh::{OpenSshImporter, load_with_includes};
use facterm_core::import::{SessionImporter, all_importers};
use facterm_core::library::Library;
use facterm_core::profile::{ForwardKind, ProxyKind, SessionKind, SshAuth, SshProfile};
use facterm_core::secrets::Secret;
use std::path::{Path, PathBuf};

fn dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/openssh")
}

fn load(name: &str) -> Parsed {
    let files = load_with_includes(&dir().join(name)).unwrap();
    OpenSshImporter.parse(&files)
}

fn text(t: &str) -> Parsed {
    OpenSshImporter.parse(&[ImportFile::new(
        "/home/u/.ssh/config",
        t.as_bytes().to_vec(),
    )])
}

fn cand<'a>(p: &'a Parsed, key: &str) -> &'a Candidate {
    p.candidates
        .iter()
        .find(|c| c.key == key)
        .unwrap_or_else(|| {
            panic!(
                "{key} missing: {:?}",
                p.candidates.iter().map(|c| &c.key).collect::<Vec<_>>()
            )
        })
}

fn ssh<'a>(p: &'a Parsed, key: &str) -> &'a SshProfile {
    match &cand(p, key).profile.kind {
        SessionKind::Ssh(s) => s,
        k => panic!("{key}: {k:?}"),
    }
}

fn has_issue(p: &Parsed, sev: Severity, key: Option<&str>, needle: &str) -> bool {
    p.issues
        .iter()
        .any(|i| i.severity == sev && i.candidate.as_deref() == key && i.message.contains(needle))
}

#[test]
fn inheritance_first_value_wins() {
    let p = load("config");
    let web1 = ssh(&p, "host:web1");
    assert_eq!(web1.host, "web1.internal.example.com", "%h expanded");
    assert_eq!(
        web1.username, "deploy",
        "specific block before Host web* and Host *"
    );
    assert!(web1.compression, "from Host web*");
    assert_eq!((web1.keepalive_secs, web1.keepalive_count_max), (30, 5));
    assert_eq!(web1.key_path.as_deref(), Some("~/.ssh/id_default"));
    assert_eq!(web1.auth, SshAuth::Key);
    let c = cand(&p, "host:web1");
    assert!(c.unsupported.iter().any(|u| u.contains("id_second")));
    assert_eq!(c.profile.name, "web1");
    assert_eq!(c.profile.folder, "");
    assert!(c.profile.origin.as_deref().unwrap().starts_with("openssh:"));
    let b = ssh(&p, "host:bastion");
    assert_eq!(
        (b.host.as_str(), b.port, b.username.as_str()),
        ("bastion.example.com", 2222, "jump")
    );
    assert_eq!(b.key_path.as_deref(), Some("~/.ssh/id_bastion"));
    // Only concrete aliases become sessions.
    assert!(p.candidates.iter().all(|c| !c.profile.name.contains('*')));
}

#[test]
fn negation_excludes_a_host() {
    let p = load("config");
    assert!(!ssh(&p, "host:bastion").agent_forwarding, "Host * !bastion");
    assert!(ssh(&p, "host:db").agent_forwarding);
    let p = text("Host a b\n User x\nHost * !b\n Port 2000\n");
    assert_eq!(ssh(&p, "host:a").port, 2000);
    assert_eq!(ssh(&p, "host:b").port, 22);
}

#[test]
fn include_with_globs() {
    let files = load_with_includes(&dir().join("config")).unwrap();
    assert_eq!(files.len(), 3, "{files:?}");
    let p = OpenSshImporter.parse(&files);
    assert_eq!(ssh(&p, "host:lab-router").username, "net ops", "quoted");
    assert!(
        cand(&p, "host:lab-router")
            .profile
            .origin
            .as_deref()
            .unwrap()
            .ends_with("10-lab.conf")
    );
    let v6 = ssh(&p, "host:v6-host");
    assert_eq!((v6.host.as_str(), v6.port), ("2001:db8::42", 2022));
    assert!(
        p.candidates
            .iter()
            .all(|c| c.profile.name != "should-not-load")
    );
    assert!(has_issue(&p, Severity::Info, None, "missing-file"));
    // The same resolution against provided files only (no disk access).
    let mem = vec![
        ImportFile::new(
            "/x/.ssh/config",
            b"Include conf.d/*.conf\nHost main\n HostName 192.0.2.3\n".to_vec(),
        ),
        ImportFile::new(
            "/x/.ssh/conf.d/b.conf",
            b"Host b-host\n HostName 192.0.2.5\n".to_vec(),
        ),
        ImportFile::new(
            "/x/.ssh/conf.d/a.conf",
            b"Host a-host\n HostName 192.0.2.4\n Include sub/*.conf\n".to_vec(),
        ),
        ImportFile::new("/x/.ssh/sub/deep.conf", b"User deepuser\n".to_vec()),
        ImportFile::new("/x/.ssh/other.txt", b"Host unused\n".to_vec()),
    ];
    let p = OpenSshImporter.parse(&mem);
    let names: Vec<&str> = p
        .candidates
        .iter()
        .map(|c| c.profile.name.as_str())
        .collect();
    assert_eq!(names, ["a-host", "b-host", "main"], "sorted glob order");
    assert_eq!(
        ssh(&p, "host:a-host").username,
        "deepuser",
        "include inherits the Host block"
    );
    assert_eq!(ssh(&p, "host:main").username, "");
    assert!(has_issue(&p, Severity::Info, None, "other.txt"));
}

#[test]
fn include_loop_is_cut() {
    let files = vec![
        ImportFile::new(
            "/x/config",
            b"Include a\nHost h\n HostName 192.0.2.1\n".to_vec(),
        ),
        ImportFile::new("/x/a", b"Include config\n".to_vec()),
    ];
    let p = OpenSshImporter.parse(&files);
    assert_eq!(p.candidates.len(), 1);
    assert!(p.issues.iter().any(|i| i.message.contains("loop")));
}

#[test]
fn proxyjump_chain_aliases_and_adhoc_hops() {
    let p = load("config");
    let db = ssh(&p, "host:db");
    assert_eq!(db.jumps, ["jump:ops@198.51.100.7:2200", "host:bastion"]);
    let hop = cand(&p, "jump:ops@198.51.100.7:2200");
    assert!(hop.helper);
    assert_eq!(hop.profile.name, "ops@198.51.100.7:2200");
    let h = ssh(&p, "jump:ops@198.51.100.7:2200");
    assert_eq!(
        (h.host.as_str(), h.port, h.username.as_str()),
        ("198.51.100.7", 2200, "ops")
    );
    assert!(!cand(&p, "host:bastion").helper);
    // A jump host's own jumps come first.
    assert_eq!(ssh(&p, "host:inner").jumps, ["host:bastion", "host:web1"]);
    assert!(framework::validate_candidates(&p.candidates).is_empty());
}

#[test]
fn proxycommand_conversions_and_refusals() {
    let p = load("proxycommand.config");
    assert_eq!(ssh(&p, "host:via-ssh-w").jumps, ["host:gw"]);
    assert_eq!(
        ssh(&p, "host:via-ssh-q").jumps,
        ["jump:ops@jump.example.com:2201"]
    );
    assert_eq!(
        ssh(&p, "host:via-ssh-after").jumps,
        ["jump:admin@198.51.100.9:22"]
    );
    let s5 = ssh(&p, "host:via-socks5");
    let px = s5.proxy.as_ref().unwrap();
    assert_eq!(
        (px.kind, px.host.as_str(), px.port, px.command.as_str()),
        (ProxyKind::Socks5, "socks.example.com", 1081, "")
    );
    assert!(
        s5.jumps.is_empty(),
        "ProxyCommand came first; Host * ProxyJump ignored"
    );
    let px = ssh(&p, "host:via-http").proxy.clone().unwrap();
    assert_eq!((px.kind, px.port), (ProxyKind::Http, 3128));
    let px = ssh(&p, "host:via-connect").proxy.clone().unwrap();
    assert_eq!(
        (px.kind, px.host.as_str(), px.port),
        (ProxyKind::Socks4, "198.51.100.20", 1082)
    );
    for k in ["host:refused-pipe", "host:refused-cmd"] {
        let s = ssh(&p, k);
        assert!(s.proxy.is_none() && s.jumps.is_empty(), "{k}");
        assert!(has_issue(
            &p,
            Severity::Warning,
            Some(k),
            "ProxyCommand was not imported"
        ));
        assert!(
            cand(&p, k)
                .unsupported
                .iter()
                .any(|u| u.starts_with("ProxyCommand = "))
        );
    }
    let fw = ssh(&p, "host:first-wins");
    assert_eq!(fw.jumps, ["host:gw"]);
    assert!(fw.proxy.is_none());
    assert!(ssh(&p, "host:no-proxy").jumps.is_empty());
    // gw matches Host * → ProxyJump gw: the self-reference is dropped.
    assert!(ssh(&p, "host:gw").jumps.is_empty());
    assert!(has_issue(&p, Severity::Warning, Some("host:gw"), "itself"));
    // No candidate ever carries a command proxy.
    for c in &p.candidates {
        if let SessionKind::Ssh(s) = &c.profile.kind {
            assert!(
                s.proxy
                    .as_ref()
                    .is_none_or(|p| p.kind != ProxyKind::Command)
            );
        }
    }
}

#[test]
fn forwards_of_all_kinds() {
    let p = load("config");
    let f = &ssh(&p, "host:db").forwards;
    assert_eq!(f.len(), 5, "{f:?}");
    let spec = |i: usize| {
        (
            f[i].kind,
            f[i].bind_address.as_str(),
            f[i].bind_port,
            f[i].dest_host.as_str(),
            f[i].dest_port,
        )
    };
    assert_eq!(spec(0), (ForwardKind::Local, "", 5433, "localhost", 5432));
    assert_eq!(
        spec(1),
        (ForwardKind::Local, "::1", 8080, "2001:db8::10", 80)
    );
    assert_eq!(
        spec(2),
        (ForwardKind::Remote, "0.0.0.0", 9000, "localhost", 9000)
    );
    assert_eq!(spec(3), (ForwardKind::Dynamic, "127.0.0.1", 1080, "", 0));
    assert_eq!(
        spec(4),
        (ForwardKind::Local, "", 6000, "intranet.example.com", 6000)
    );
    assert!(f.iter().all(|x| x.validate().is_empty()));
    let p = text(
        "Host h\n LocalForward 8080 2001:db8::1:80\n RemoteForward 1080\n LocalForward [::1]:9 [2001:db8::2]:22\n",
    );
    let f = &ssh(&p, "host:h").forwards;
    assert_eq!(f.len(), 1);
    assert!(has_issue(&p, Severity::Warning, Some("host:h"), "brackets"));
    assert!(has_issue(&p, Severity::Warning, Some("host:h"), "SOCKS"));
}

#[test]
fn legacy_algorithms() {
    let p = load("config");
    assert!(ssh(&p, "host:legacy-sw").legacy_algorithms);
    assert!(
        cand(&p, "host:legacy-sw")
            .unsupported
            .iter()
            .any(|u| u == "Ciphers = aes128-ctr")
    );
    assert!(!ssh(&p, "host:web1").legacy_algorithms);
    let p = text("Host h\n HostKeyAlgorithms -ssh-rsa\n");
    assert!(!ssh(&p, "host:h").legacy_algorithms);
}

#[test]
fn auth_rules() {
    let p = text(
        "Host pw\n PreferredAuthentications password,publickey\n IdentityFile ~/.ssh/k\n\
         Host ag\n IdentityAgent ~/agent.sock\n\
         Host nopw\n PasswordAuthentication no\n\
         Host plain\n HostName 192.0.2.8\n",
    );
    assert_eq!(ssh(&p, "host:pw").auth, SshAuth::Password);
    assert_eq!(
        cand(&p, "host:pw").secrets,
        vec![(Secret::Password, framework::SecretState::Prompt)]
    );
    assert_eq!(ssh(&p, "host:ag").auth, SshAuth::Agent);
    assert_eq!(ssh(&p, "host:nopw").auth, SshAuth::Agent);
    assert_eq!(ssh(&p, "host:plain").auth, SshAuth::Password);
    assert!(cand(&p, "host:plain").secrets.is_empty());
}

#[test]
fn invalid_lines_are_reported_not_fatal() {
    let p = load("invalid.config");
    let ok = ssh(&p, "host:ok");
    assert_eq!(
        ok.port, 2200,
        "the bad Port line is skipped, the next one applies"
    );
    assert_eq!(ok.username, "", "Match block not applied");
    for needle in [
        "FrobnicateLevel",
        "“User” has no value",
        "notaport",
        "quote",
    ] {
        assert!(
            p.issues
                .iter()
                .any(|i| i.severity == Severity::Warning && i.message.contains(needle)),
            "{needle}: {:?}",
            p.issues
        );
    }
    assert!(has_issue(&p, Severity::Info, None, "Match host foo"));
    assert!(
        cand(&p, "host:ok")
            .unsupported
            .iter()
            .any(|u| u == "SendEnv = LANG LC_*")
    );
    let a = ssh(&p, "host:also-ok");
    assert_eq!(
        (a.host.as_str(), a.port),
        ("198.51.100.61", 2201),
        "Keyword=value"
    );
}

#[test]
fn crlf_bom_and_empty() {
    let mut b =
        b"\xef\xbb\xbfHost win\r\n    HostName 192.0.2.70\r\n    User admin # trailing comment\r\n"
            .to_vec();
    b.extend_from_slice(b"HOSTNAME ignored-not-in-block\r\n");
    let p = OpenSshImporter.parse(&[ImportFile::new("C:\\Users\\u\\.ssh\\config", b)]);
    let s = ssh(&p, "host:win");
    assert_eq!(
        (s.host.as_str(), s.username.as_str()),
        ("192.0.2.70", "admin")
    );
    let p = text("");
    assert!(p.candidates.is_empty());
    assert!(p.issues.iter().any(|i| i.message.contains("No Host")));
    assert!(OpenSshImporter.parse(&[]).candidates.is_empty());
}

#[test]
fn hostile_input_does_not_panic() {
    let junk = [
        "Host\n",
        "=\n",
        "Host é*?!\n HostName %\n",
        "Host a\n ProxyJump @,:,[\n",
        "Host a\n LocalForward [\n RemoteForward ]:1 x\n DynamicForward 99999\n",
        "Host a\n ProxyCommand ssh -W\n",
        "Host a\n ProxyCommand nc -X\n",
        "Host a\n ProxyCommand \"\n",
        "Host ü\n Port 0\n IdentityFile\n",
        "Host a\n ProxyCommand ssh -p 0 -W %h:%p b\n",
        "\u{feff}\u{feff}Host x\n",
        "Host a\n ProxyJump a\nHost b\n ProxyJump c\nHost c\n ProxyJump b\n",
    ];
    for j in junk {
        let p = text(j);
        let _ = framework::validate_candidates(&p.candidates);
    }
    let p = text("Host b\n ProxyJump c\nHost c\n ProxyJump b\n");
    assert!(p.issues.iter().any(|i| i.message.contains("loop")));
}

#[test]
fn detect_and_registry() {
    let imps = all_importers();
    let ids: Vec<&str> = imps.iter().map(|i| i.id()).collect();
    assert_eq!(ids, ["mobaxterm", "remmina", "royalts", "openssh"]);
    let f = ImportFile::new("/h/.ssh/config", b"Host a\n HostName 192.0.2.1\n".to_vec());
    assert_eq!(OpenSshImporter.detect(&f), Confidence::Yes);
    assert_eq!(
        framework::detect(&imps, &f).map(|i| i.id()),
        Some("openssh")
    );
    let e = ImportFile::new("/h/.ssh/config", Vec::new());
    assert_eq!(OpenSshImporter.detect(&e), Confidence::Maybe);
    let m = ImportFile::new(
        "x.mxtsessions",
        b"[Bookmarks]\nSubRep=\ns= #109#0%h%22%u%\n".to_vec(),
    );
    assert_eq!(OpenSshImporter.detect(&m), Confidence::No);
    assert_eq!(
        framework::detect(&imps, &m).map(|i| i.id()),
        Some("mobaxterm")
    );
}

#[test]
fn preview_and_apply_roundtrip() {
    let p = load("config");
    let imp = OpenSshImporter;
    let lib = Library::default();
    let preview = imp.preview(&p, &lib);
    assert!(
        preview.rows.iter().all(|r| r.invalid.is_empty()),
        "{:?}",
        preview.rows
    );
    let mut sel = framework::Selection::defaults(&preview);
    sel.keys = ["host:db".to_string()].into();
    let out = imp.import(&p, &sel, &lib);
    // db + its ad-hoc hop + bastion.
    assert_eq!(out.profiles.len(), 3, "{:?}", out.report);
    let db = out.profiles.iter().find(|x| x.name == "db").unwrap();
    let ids: Vec<&str> = db.ssh().unwrap().jumps.iter().map(String::as_str).collect();
    let hop = out
        .profiles
        .iter()
        .find(|x| x.name.starts_with("ops@"))
        .unwrap();
    let bastion = out.profiles.iter().find(|x| x.name == "bastion").unwrap();
    assert_eq!(ids, [hop.id.as_str(), bastion.id.as_str()]);
    assert!(out.secrets.is_empty());
}
