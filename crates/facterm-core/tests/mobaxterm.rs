use facterm_core::import::mobaxterm::{expand_std_colors, import, parse, unescape};
use facterm_core::library::Library;
use facterm_core::profile::{Flow, Parity, ProxyKind, SessionKind, SessionProfile, SshAuth};

fn fixture(name: &str) -> String {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/mobaxterm")
        .join(name);
    String::from_utf8_lossy(&std::fs::read(p).unwrap()).into_owned()
}

fn by_name<'a>(ps: &'a [SessionProfile], n: &str) -> &'a SessionProfile {
    ps.iter().find(|p| p.name == n).unwrap_or_else(|| {
        panic!(
            "{n} missing: {:?}",
            ps.iter().map(|p| &p.name).collect::<Vec<_>>()
        )
    })
}

#[test]
fn escapes_and_std_colors() {
    assert_eq!(
        unescape(
            "a__PERCENT__b__DIEZE__c__EQUAL__d__PTVIRG__e__DBLQUO__f__PIPE__g__POURCENT__h__DBLDOT__i"
        ),
        "a%b#c=d;e\"f|g%h:i"
    );
    let mut f: Vec<String> = (0..20).map(|i| i.to_string()).collect();
    f[16] = "_Std_Colors_0_".into();
    let e = expand_std_colors(f);
    assert_eq!(e.len(), 35);
    assert_eq!(e[32], "17", "later fields shift by 15");
    let p = parse(&fixture("basic.mxtsessions"));
    let core = p.sessions.iter().find(|s| s.name == "core-sw-01").unwrap();
    assert_eq!(
        core.term.get(32).map(String::as_str),
        Some("80"),
        "cols after expansion"
    );
    assert_eq!(
        core.term.get(35).map(String::as_str),
        Some("3"),
        "syntax (Cisco) after expansion"
    );
}

#[test]
fn ssh_with_gateway_proxy_and_key() {
    let r = import(&fixture("basic.mxtsessions"), &Library::default());
    let core = by_name(&r.profiles, "core-sw-01");
    let SessionKind::Ssh(s) = &core.kind else {
        panic!("{core:?}")
    };
    assert_eq!(
        (s.host.as_str(), s.port, s.username.as_str()),
        ("10.1.1.2", 22, "admin")
    );
    assert_eq!(s.auth, SshAuth::Key);
    assert_eq!(s.key_path.as_deref(), Some(r"_ProfileDir_\keys\id_rsa"));
    let px = s.proxy.as_ref().unwrap();
    assert_eq!(
        (px.kind, px.host.as_str(), px.port, px.username.as_str()),
        (ProxyKind::Socks5, "proxy.local", 1080, "puser")
    );
    assert_eq!(s.jumps.len(), 1);
    let jump = r.profiles.iter().find(|p| p.id == s.jumps[0]).unwrap();
    let SessionKind::Ssh(j) = &jump.kind else {
        panic!()
    };
    assert_eq!(
        (
            jump.name.as_str(),
            j.host.as_str(),
            j.port,
            j.username.as_str()
        ),
        ("bastion.example", "bastion.example", 2222, "jump")
    );
    assert_eq!(j.key_path.as_deref(), Some(r"C:\keys\gw.ppk"));
    assert_eq!(jump.folder, core.folder);
    assert!(
        r.report.problems.iter().any(|p| p.contains("_ProfileDir_")),
        "{:?}",
        r.report.problems
    );
    let w = by_name(&r.profiles, "weird#name");
    let SessionKind::Ssh(s) = &w.kind else {
        panic!()
    };
    assert_eq!(
        (s.host.as_str(), s.username.as_str()),
        ("host%x.example", "u:v")
    );
}

#[test]
fn telnet_and_serial_fields() {
    let r = import(&fixture("basic.mxtsessions"), &Library::default());
    let SessionKind::Telnet(t) = &by_name(&r.profiles, "edge-rtr-01").kind else {
        panic!()
    };
    assert_eq!(
        (t.host.as_str(), t.port, t.keepalive_secs),
        ("10.1.1.1", 2323, 30)
    );
    let px = t.proxy.as_ref().unwrap();
    assert_eq!(
        (px.kind, px.host.as_str(), px.port),
        (ProxyKind::Socks4, "socks.local", 1081)
    );
    assert!(
        r.report
            .problems
            .iter()
            .any(|p| p.contains("edge-rtr-01") && p.contains("gateway")),
        "{:?}",
        r.report.problems
    );
    let SessionKind::Serial(s) = &by_name(&r.profiles, "console-1").kind else {
        panic!()
    };
    assert_eq!(s.port.as_deref(), Some("COM3"));
    assert_eq!(
        (s.baud, s.data_bits, s.stop_bits, s.parity, s.flow),
        (115_200, 8, 1, Parity::Even, Flow::XonXoff)
    );
    let SessionKind::Serial(c) = &by_name(&r.profiles, "console-custom").kind else {
        panic!()
    };
    assert_eq!(c.baud, 56_000, "custom speed");
    assert_eq!(
        (c.data_bits, c.stop_bits, c.parity, c.flow),
        (7, 2, Parity::Odd, Flow::None)
    );
    assert!(c.port.is_none(), "chosen when connecting");
    assert!(
        r.report
            .problems
            .iter()
            .any(|p| p.contains("console-custom") && p.contains("DSR/DTR"))
    );
}

#[test]
fn unsupported_types_are_placeholders() {
    let r = import(&fixture("basic.mxtsessions"), &Library::default());
    let SessionKind::Unsupported {
        kind_name,
        host,
        port,
        username,
    } = &by_name(&r.profiles, "rdp-box").kind
    else {
        panic!()
    };
    assert_eq!(
        (kind_name.as_str(), host.as_str(), *port, username.as_str()),
        ("RDP", "10.2.2.2", 3389, "bob")
    );
    let SessionKind::Ssh(s) = &by_name(&r.profiles, "files").kind else {
        panic!("SFTP maps to SSH")
    };
    assert_eq!((s.host.as_str(), s.port), ("sftp.example", 2022));
}

#[test]
fn folders_become_mobaxterm_tree() {
    let r = import(&fixture("basic.mxtsessions"), &Library::default());
    assert_eq!(by_name(&r.profiles, "plain-ssh").folder, "MobaXterm");
    assert_eq!(
        by_name(&r.profiles, "edge-rtr-01").folder,
        "MobaXterm/Datacenter/Paris"
    );
    assert_eq!(
        by_name(&r.profiles, "lab-tn").folder,
        "MobaXterm/Datacenter/Paris/Lab"
    );
}

#[test]
fn crlf_bom_and_garbage_reported() {
    let r = import(&fixture("crlf-bom.ini"), &Library::default());
    let p = by_name(&r.profiles, "win-ssh");
    let SessionKind::Ssh(s) = &p.kind else {
        panic!()
    };
    assert_eq!(s.host, "10.5.5.5");
    assert!(s.username.starts_with("adm"), "lossy, no panic");
    assert!(r.report.problems[0].starts_with("The MobaXterm importer is new"));
    let b = import(&fixture("basic.mxtsessions"), &Library::default());
    assert!(
        b.report
            .problems
            .iter()
            .any(|p| p.contains("this line has no equals sign") && p.contains("line ")),
        "{:?}",
        b.report.problems
    );
    assert!(
        !b.report.problems.iter().any(|p| p.contains("SomeSetting")),
        "other sections are ignored"
    );
    assert!(r.report.problems.iter().any(|p| p.contains("missing name")));
}

#[test]
fn truncated_lines_use_defaults_and_are_listed() {
    let r = import(&fixture("truncated.mxtsessions"), &Library::default());
    let SessionKind::Ssh(s) = &by_name(&r.profiles, "old-ssh").kind else {
        panic!()
    };
    assert_eq!((s.host.as_str(), s.port), ("10.7.7.7", 22));
    let SessionKind::Serial(c) = &by_name(&r.profiles, "old-serial").kind else {
        panic!()
    };
    assert_eq!((c.baud, c.port.clone()), (9600, None));
    assert!(r.report.problems.iter().any(|p| p.contains("empty-value")));
    assert_eq!(r.report.added, 2);
}

#[test]
fn reimport_skips_duplicates_and_reuses_jumps() {
    let first = import(&fixture("basic.mxtsessions"), &Library::default());
    let mut lib = Library::default();
    for p in first.profiles.clone() {
        lib.upsert(p);
    }
    let again = import(&fixture("basic.mxtsessions"), &lib);
    assert!(
        again.profiles.is_empty(),
        "{:?}",
        again.profiles.iter().map(|p| &p.name).collect::<Vec<_>>()
    );
    assert_eq!(again.report.skipped_existing, first.profiles.len());
    assert_eq!(first.report.added, first.profiles.len());
}

#[test]
fn passwords_never_imported() {
    let r = import(&fixture("basic.mxtsessions"), &Library::default());
    assert_eq!(r.report.secrets_stored, 0);
    for p in &r.profiles {
        if let SessionKind::Ssh(s) = &p.kind {
            assert_ne!(s.auth, SshAuth::Agent);
        }
    }
}

fn problems_for(text: &str) -> (Vec<SessionProfile>, Vec<String>) {
    let r = import(text, &Library::default());
    (r.profiles, r.report.problems)
}

#[test]
fn hostile_numbers_do_not_panic_and_are_reported() {
    let text = "[Bookmarks]\nSubRep=\nc1= #131#8%-1%115200%3%0%0%0%2%COM1\nc2= #131#8%-1%42%255%9%9%9%2%COM2\ns1= #109#0%h%99999%u%\n";
    let (ps, probs) = problems_for(text);
    let SessionKind::Serial(c1) = &by_name(&ps, "c1").kind else {
        panic!()
    };
    assert_eq!(c1.baud, 9600);
    let SessionKind::Serial(c2) = &by_name(&ps, "c2").kind else {
        panic!()
    };
    assert_eq!((c2.baud, c2.data_bits), (9600, 8));
    for needle in ["c1", "c2", "s1"] {
        assert!(
            probs.iter().any(|p| p.contains(needle)),
            "{needle} not reported: {probs:?}"
        );
    }
    assert!(
        probs
            .iter()
            .any(|p| p.contains("c2") && p.contains("parity")),
        "{probs:?}"
    );
}

#[test]
fn short_lines_are_listed() {
    let r = import(&fixture("truncated.mxtsessions"), &Library::default());
    assert!(
        r.report
            .problems
            .iter()
            .any(|p| p.contains("old-ssh") && p.contains("default")),
        "{:?}",
        r.report.problems
    );
}

#[test]
fn unmapped_fields_are_reported() {
    let text = "[Bookmarks]\nSubRep=\ntn= #98#1%10.1.1.1%23%netops%-x%%%%%%%%%%%%0%%#MobaFont#0#my router comment#12\nodd= #91#99%h%1%u%\n";
    let (ps, probs) = problems_for(text);
    assert!(
        probs
            .iter()
            .any(|p| p.contains("tn") && p.contains("netops")),
        "telnet user: {probs:?}"
    );
    assert!(
        probs
            .iter()
            .any(|p| p.contains("tn") && p.contains("my router comment")),
        "comment: {probs:?}"
    );
    let SessionKind::Unsupported { kind_name, .. } = &by_name(&ps, "odd").kind else {
        panic!()
    };
    assert_eq!(kind_name, "type 99");
}

#[test]
fn windows_1252_files_are_decoded_and_noted() {
    let mut bytes = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/mobaxterm/crlf-bom.ini"),
    )
    .unwrap();
    bytes.extend_from_slice(b"caf\xe9-sw= #98#1%10.4.4.4%23%%\r\n");
    let r = facterm_core::import::mobaxterm::import_bytes(&bytes, &Library::default());
    assert_eq!(by_name(&r.profiles, "café-sw").folder, "MobaXterm/Café");
    assert!(
        r.profiles.iter().any(|p| p.folder == "MobaXterm/Café"),
        "{:?}",
        r.profiles.iter().map(|p| &p.folder).collect::<Vec<_>>()
    );
    let SessionKind::Ssh(s) = &by_name(&r.profiles, "win-ssh").kind else {
        panic!()
    };
    assert_eq!(s.username, "admé");
    assert!(r.report.problems.iter().any(|p| p.contains("Windows-1252")));
}

#[test]
fn changed_gateway_on_reimport_is_not_an_orphan() {
    let one = "[Bookmarks]\nSubRep=\ncore= #109#0%10.1.1.2%22%admin% %0%0%%gw%22%jump%\n";
    let two = "[Bookmarks]\nSubRep=\ncore= #109#0%10.1.1.2%22%admin% %0%0%%gw%2222%jump%\n";
    let first = import(one, &Library::default());
    let mut lib = Library::default();
    for p in first.profiles {
        lib.upsert(p);
    }
    let again = import(two, &lib);
    // Either nothing new, or the session and its new jump together.
    for p in &again.profiles {
        if p.name == "gw" {
            assert!(
                again
                    .profiles
                    .iter()
                    .any(|q| matches!(&q.kind, SessionKind::Ssh(s) if s.jumps.contains(&p.id))),
                "orphan jump: {:?}",
                again.profiles
            );
        }
    }
    assert!(
        !again.profiles.is_empty(),
        "the changed gateway is imported"
    );
}

#[test]
fn file_without_sessions_says_so() {
    let (_, probs) = problems_for("[General]\nfoo=bar\n");
    assert!(
        probs
            .iter()
            .any(|p| p.contains("No MobaXterm sessions were found")),
        "{probs:?}"
    );
}
