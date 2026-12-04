use facterm_core::import::framework::{Candidate, Parsed, detect};
use facterm_core::import::royalts::RoyalTsImporter;
use facterm_core::import::{
    Confidence, ImportFile, SecretState, Selection, SessionImporter, Severity, all_importers,
};
use facterm_core::library::Library;
use facterm_core::profile::{Parity, SessionKind, SshAuth};
use facterm_core::secrets::Secret;

const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/royalts");

fn file(name: &str) -> ImportFile {
    let p = std::path::Path::new(DIR).join(name);
    let bytes = std::fs::read(&p).unwrap();
    ImportFile::new(p.to_string_lossy(), bytes)
}

fn parse(name: &str) -> Parsed {
    RoyalTsImporter.parse(&[file(name)])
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
fn detection() {
    let r = RoyalTsImporter;
    for f in [
        "document.rtsz",
        "zipped.rtsz",
        "gzipped.rtsz",
        "sample.rjson",
    ] {
        assert_eq!(r.detect(&file(f)), Confidence::Yes, "{f}");
    }
    assert_eq!(r.detect(&file("encrypted.rtsz")), Confidence::Maybe);
    assert_eq!(r.detect(&file("no-objects.json")), Confidence::No);
    let all = all_importers();
    assert_eq!(
        detect(&all, &file("document.rtsz")).unwrap().id(),
        "royalts"
    );
    assert_eq!(detect(&all, &file("sample.rjson")).unwrap().id(), "royalts");
}

#[test]
fn xml_document() {
    let p = parse("document.rtsz");
    assert!(
        p.candidates
            .iter()
            .all(|c| c.profile.name != "deleted-host"),
        "objects in the trash are left out"
    );
    let ssh = cand(&p, "core-sw-01");
    assert_eq!(ssh.profile.folder, "Lab/Core");
    assert!(ssh.profile.favorite);
    assert_eq!(ssh.profile.notes, "Core switch & router\n\nRack 4");
    let SessionKind::Ssh(s) = &ssh.profile.kind else {
        panic!()
    };
    assert_eq!((s.host.as_str(), s.port), ("192.0.2.10", 2222));
    assert_eq!(s.username, "netops");
    assert_eq!(s.auth, SshAuth::Key);
    assert!(s.compression);
    assert_eq!(
        secret(ssh, Secret::Passphrase),
        Some(&SecretState::Encrypted)
    );
    let gw = p
        .candidates
        .iter()
        .find(|c| s.jumps.contains(&c.key))
        .unwrap();
    assert!(gw.helper);
    assert_eq!(gw.profile.name, "Bastion");
    assert!(
        matches!(&gw.profile.kind, SessionKind::Ssh(g) if g.host == "bastion.example.com" && g.port == 2022 && g.username == "jump")
    );
    assert!(
        ssh.unsupported
            .contains(&"TerminalName = vt220".to_string())
    );
    assert!(
        ssh.unsupported
            .contains(&"CustomField1 = rack-4".to_string())
    );
    assert!(
        ssh.unsupported
            .contains(&"CustomField12 (value hidden, not imported)".to_string())
    );

    // Telnet inheriting the folder chain's credential (Core ← Lab).
    let t = cand(&p, "access-sw-02");
    assert!(
        matches!(&t.profile.kind, SessionKind::Telnet(t) if t.host == "192.0.2.11" && t.port == 23)
    );

    let s = cand(&p, "console port");
    let SessionKind::Serial(s) = &s.profile.kind else {
        panic!()
    };
    assert_eq!(s.port.as_deref(), Some("/dev/ttyUSB0"));
    assert_eq!((s.baud, s.data_bits, s.stop_bits), (115_200, 8, 1));
    assert_eq!(s.parity, Parity::Even);

    let rdp = cand(&p, "dc01");
    assert_eq!(rdp.profile.folder, "Lab");
    let SessionKind::Rdp(r) = &rdp.profile.kind else {
        panic!()
    };
    assert_eq!((r.host.as_str(), r.port), ("dc01.example.com", 3390));
    assert_eq!(
        (r.domain.as_str(), r.username.as_str()),
        ("EXAMPLE", "administrator")
    );
    assert_eq!(
        (r.width, r.height, r.color_depth),
        (Some(1600), Some(900), Some(16))
    );
    assert_eq!(r.gateway, "rdg.example.com");
    assert!(r.admin && r.drives && r.audio && !r.clipboard);
    assert_eq!(secret(rdp, Secret::Password), Some(&SecretState::Encrypted));
    assert!(
        issues_for(&p, rdp)
            .iter()
            .any(|m| m.contains("secure gateway"))
    );
    assert!(
        rdp.unsupported
            .contains(&"RedirectPrinters = True".to_string())
    );

    // Credential object by id, VNC SSH tunnel host.
    let v = cand(&p, "kvm");
    let SessionKind::Vnc(vnc) = &v.profile.kind else {
        panic!()
    };
    assert_eq!((vnc.host.as_str(), vnc.port), ("192.0.2.30", 5901));
    assert_eq!(vnc.username, "operator");
    assert!(vnc.view_only);
    assert_eq!(secret(v, Secret::Password), Some(&SecretState::Encrypted));
    let tun = p
        .candidates
        .iter()
        .find(|c| Some(&c.key) == vnc.ssh_tunnel.as_ref())
        .unwrap();
    assert!(
        matches!(&tun.profile.kind, SessionKind::Ssh(t) if t.host == "198.51.100.7" && t.port == 2200 && t.username == "tunnel")
    );
    let v2 = cand(&p, "kvm2");
    assert!(
        issues_for(&p, v2)
            .iter()
            .any(|m| m.contains("Missing credential"))
    );

    assert!(
        matches!(&cand(&p, "portal").profile.kind, SessionKind::Web(w) if w.url == "https://portal.example.com:8443/login")
    );
    assert!(
        matches!(&cand(&p, "intranet").profile.kind, SessionKind::Web(w) if w.url == "https://intranet.example.com")
    );
    assert!(
        matches!(&cand(&p, "notepad").profile.kind, SessionKind::Unsupported { kind_name, .. } if kind_name == "App")
    );
    assert!(p.issues.iter().any(|i| i.message.contains("RoyalToDo (1)")));
    assert!(p.issues.iter().any(|i| i.message.contains("encrypted")));
}

#[test]
fn wrapped_documents_match_plain() {
    let plain = parse("document.rtsz");
    for f in ["zipped.rtsz", "gzipped.rtsz"] {
        let p = parse(f);
        let names = |p: &Parsed| {
            let mut v: Vec<_> = p.candidates.iter().map(|c| c.profile.clone()).collect();
            for x in &mut v {
                x.origin = None;
            }
            v
        };
        assert_eq!(names(&p), names(&plain), "{f}");
    }
}

#[test]
fn rjson() {
    let p = parse("sample.rjson");
    let vm = cand(&p, "VM01");
    assert_eq!(vm.profile.folder, "Client A/Connections");
    assert!(vm.profile.favorite);
    assert_eq!(vm.profile.notes, "The first VM");
    let SessionKind::Ssh(s) = &vm.profile.kind else {
        panic!()
    };
    assert_eq!(s.username, "root", "credential of the grandparent folder");
    assert_eq!(
        secret(vm, Secret::Password),
        Some(&SecretState::Available("rjson-plain-pw".into()))
    );
    let gw = p
        .candidates
        .iter()
        .find(|c| s.jumps.contains(&c.key))
        .unwrap();
    assert!(
        matches!(&gw.profile.kind, SessionKind::Ssh(g) if g.host == "gw.example.com" && g.port == 2200 && g.username == "gwuser")
    );
    assert_eq!(
        secret(gw, Secret::Password),
        Some(&SecretState::Available("gw-plain-pw".into()))
    );

    assert!(
        matches!(&cand(&p, "old switch").profile.kind, SessionKind::Telnet(t) if t.port == 2323)
    );
    let SessionKind::Serial(ser) = &cand(&p, "serial console").profile.kind else {
        panic!()
    };
    assert_eq!(ser.port.as_deref(), Some("COM3"));
    assert_eq!((ser.parity, ser.stop_bits), (Parity::Odd, 2));

    let rdp = cand(&p, "Hyper-V VM 01");
    let SessionKind::Rdp(r) = &rdp.profile.kind else {
        panic!()
    };
    assert_eq!(
        (r.domain.as_str(), r.username.as_str()),
        ("EXAMPLE", "admin")
    );
    assert!(r.admin);
    assert_eq!(r.gateway, "rdg.example.com");
    assert!(issues_for(&p, rdp).is_empty(), "SecureGatewayUsage Never");
    assert!(
        rdp.unsupported
            .contains(&"ResizeMode = SmartSizing".to_string())
    );

    let vnc = cand(&p, "lab kvm");
    assert_eq!(vnc.profile.folder, "Client B");
    let SessionKind::Vnc(v) = &vnc.profile.kind else {
        panic!()
    };
    assert_eq!((v.port, v.username.as_str()), (5902, "root"));
    assert_eq!(v.ssh_tunnel.as_deref(), Some("gateway:gw-a"));

    let files = cand(&p, "files");
    assert!(matches!(&files.profile.kind, SessionKind::Ssh(s) if s.auth == SshAuth::Key));
    assert_eq!(
        secret(files, Secret::Passphrase),
        Some(&SecretState::Available("kp-plain".into()))
    );
    assert!(
        matches!(&cand(&p, "helpdesk").profile.kind, SessionKind::Unsupported { kind_name, .. } if kind_name == "TeamViewer")
    );
    assert!(
        p.candidates
            .iter()
            .all(|c| c.profile.name != "Root" && c.profile.name != "To-Do")
    );
    assert!(p.issues.iter().any(|i| i.message.contains("ToDo (1)")));
}

#[test]
fn invalid_inputs() {
    for (f, what) in [
        ("truncated.rtsz", "damaged"),
        ("other-root.rtsz", "not a Royal TS document"),
        ("encrypted.rtsz", "Encrypt complete file"),
        ("truncated.rjson", "damaged"),
        ("no-objects.json", "Objects"),
    ] {
        let p = parse(f);
        assert!(p.candidates.is_empty(), "{f}");
        assert!(
            p.issues
                .iter()
                .any(|i| i.severity == Severity::Error && i.message.contains(what)),
            "{f}: {:?}",
            p.issues
        );
    }
}

#[test]
fn import_end_to_end_without_leaks() {
    let files = [file("document.rtsz"), file("sample.rjson")];
    let p = RoyalTsImporter.parse(&files);
    let lib = Library::default();
    let preview = RoyalTsImporter.preview(&p, &lib);
    let bad: Vec<_> = preview
        .rows
        .iter()
        .filter(|r| !r.invalid.is_empty())
        .collect();
    assert!(bad.is_empty(), "{bad:?}");
    let mut sel = Selection::defaults(&preview);
    sel.import_secrets = true;
    sel.root_folder = "Imported/Royal TS".into();
    let out = RoyalTsImporter.import(&p, &sel, &lib);
    assert!(
        out.profiles
            .iter()
            .all(|p| p.folder.starts_with("Imported/Royal TS"))
    );
    assert!(out.secrets.iter().any(|(_, _, v)| v == "rjson-plain-pw"));
    let text = format!("{}{:?}{:?}", out.report.text(), p.issues, p.candidates);
    for s in [
        "rjson-plain-pw",
        "gw-plain-pw",
        "rdp-plain-pw",
        "kp-plain",
        "protected-value-should-not-show",
        "c3ludGhldGljLWdhdGV3YXk=",
    ] {
        assert!(!text.contains(s), "{s} leaked");
    }
}

#[test]
fn never_panics_on_odd_input() {
    let odd: [(&str, &[u8]); 10] = [
        ("a.rtsz", b""),
        ("a.rtsz", b"PK\x03\x04"),
        ("a.rtsz", b"PK\x03\x04\0\0\0\0PK\x05\x06\0\0\0\0\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\0\0"),
        ("a.rtsz", b"<RTSZDocument><RoyalFolder><ID>x</ID><ParentID>x</ParentID></RoyalFolder><RoyalSSHConnection><ID>y</ID><ParentID>x</ParentID><Port>99999999</Port></RoyalSSHConnection></RTSZDocument>"),
        ("a.rtsz", b"<RTSZDocument><RoyalSSHConnection><ID>y</ID><CredentialMode>1</CredentialMode><CredentialFromParent>True</CredentialFromParent><ParentID>y</ParentID></RoyalSSHConnection></RTSZDocument>"),
        ("a.rjson", b"[1, \"x\", {\"Type\": 5}]"),
        ("a.rjson", b"{\"Objects\": [{\"Type\": \"Folder\", \"ID\": \"f\", \"CredentialsFromParent\": true, \"Objects\": [{\"Type\": \"TerminalConnection\", \"Name\": \"n\", \"CredentialsFromParent\": true, \"Port\": -4, \"ComputerName\": \"[::1\"}]}]}"),
        ("a.rjson", b"{\"Objects\": [{\"Type\": \"VNCConnection\", \"ID\": \"v\", \"SecureGatewayID\": \"v\"}]}"),
        ("a.rtsz", &[0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 3, 1, 2, 3]),
        ("a.rtsz", b"\xff\xfe<\0R\0"),
    ];
    for (n, b) in odd {
        let f = ImportFile::new(n, b.to_vec());
        let p = RoyalTsImporter.parse(std::slice::from_ref(&f));
        let _ = RoyalTsImporter.preview(&p, &Library::default());
        let _ = RoyalTsImporter.detect(&f);
    }
}
