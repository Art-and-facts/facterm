//! MobaXterm through the `SessionImporter` trait and the shared pipeline.

use facterm_core::import::SessionImporter;
use facterm_core::import::framework::{
    self, Candidate, Confidence, ImportFile, Parsed, SecretState, Selection, Severity,
};
use facterm_core::import::mobaxterm::MobaXtermImporter;
use facterm_core::library::Library;
use facterm_core::profile::{SessionKind, SshProfile};
use facterm_core::secrets::Secret;

const TEXT: &str = "[Bookmarks]\nSubRep=\nImgNum=42\n\
rdp-box= #91#4%192.0.2.10%%CORP\\bob%-1%0%1024#MobaFont%10#0#Windows jump box#\n\
vnc-box= #128#5%192.0.2.11%5901%%-1#MobaFont%10#0# #-1\n\
router-ui= #140#11%https://192.0.2.1/admin#MobaFont%10#0# #-1\n\
file-browser= #140#11%C:\\temp#MobaFont%10#0# #-1\n\
ftp-box= #140#6%192.0.2.12%21%ftpuser%#MobaFont%10#0# #-1\n\
\n[Bookmarks_1]\nSubRep=Datacenter\\Paris\nImgNum=41\n\
sw1= #109#0%198.51.100.1%22%admin% %-1%-1%%gw.example.com%22%jump%0%-1%0%%%-1%0%0%5%%%%0%-1%2%nc -x proxy.example.com %h%0#MobaFont%10#0# #-1\n\
sw2= #109#0%198.51.100.2%22%admin% %0%0%%gw.example.com%22%jump%#MobaFont%10#0# #-1\n\
sw3= #109#0%198.51.100.3%22%admin% %0%0%%gw2.example.com%2222%jump%#MobaFont%10#0# #-1\n\
bastion2= #109#0%gw2.example.com%2222%jump%#MobaFont%10#0# #-1\n\
\n[Passwords]\nssh22:admin@198.51.100.2=ENCRYPTED\n";

fn parsed() -> Parsed {
    MobaXtermImporter.parse(&[ImportFile::new(
        "C:/exports/lab.mxtsessions",
        TEXT.as_bytes().to_vec(),
    )])
}

fn by_name<'a>(p: &'a Parsed, n: &str) -> &'a Candidate {
    p.candidates
        .iter()
        .find(|c| c.profile.name == n)
        .unwrap_or_else(|| panic!("{n}"))
}

fn ssh<'a>(p: &'a Parsed, n: &str) -> &'a SshProfile {
    match &by_name(p, n).profile.kind {
        SessionKind::Ssh(s) => s,
        k => panic!("{k:?}"),
    }
}

#[test]
fn rdp_vnc_browser_mapping() {
    let p = parsed();
    let rdp = by_name(&p, "rdp-box");
    let SessionKind::Rdp(r) = &rdp.profile.kind else {
        panic!()
    };
    assert_eq!(
        (
            r.host.as_str(),
            r.port,
            r.username.as_str(),
            r.domain.as_str()
        ),
        ("192.0.2.10", 3389, "bob", "CORP")
    );
    assert_eq!(rdp.profile.notes, "Windows jump box");
    assert!(
        rdp.unsupported
            .iter()
            .any(|u| u.starts_with("RDP undecoded fields") && u.contains("1024")),
        "{:?}",
        rdp.unsupported
    );
    let SessionKind::Vnc(v) = &by_name(&p, "vnc-box").profile.kind else {
        panic!()
    };
    assert_eq!((v.host.as_str(), v.port), ("192.0.2.11", 5901));
    let SessionKind::Web(w) = &by_name(&p, "router-ui").profile.kind else {
        panic!()
    };
    assert_eq!(w.url, "https://192.0.2.1/admin");
    assert!(matches!(
        by_name(&p, "file-browser").profile.kind,
        SessionKind::Unsupported { .. }
    ));
    let ftp = by_name(&p, "ftp-box");
    assert!(
        matches!(&ftp.profile.kind, SessionKind::Unsupported { kind_name, .. } if kind_name == "FTP")
    );
    assert!(
        p.issues
            .iter()
            .any(|i| i.candidate.as_deref() == Some(ftp.key.as_str()))
    );
    assert_eq!(by_name(&p, "sw1").profile.folder, "Datacenter/Paris");
    assert_eq!(rdp.profile.folder, "");
    assert_eq!(
        rdp.profile.origin.as_deref(),
        Some("mobaxterm:lab.mxtsessions")
    );
}

#[test]
fn gateways_become_deduplicated_helpers() {
    let p = parsed();
    let helpers: Vec<_> = p.candidates.iter().filter(|c| c.helper).collect();
    assert_eq!(helpers.len(), 1, "{helpers:?}");
    let gw = helpers[0];
    assert_eq!(gw.profile.name, "gw.example.com");
    assert_eq!(gw.profile.folder, "Datacenter/Paris");
    assert_eq!(ssh(&p, "sw1").jumps, vec![gw.key.clone()]);
    assert_eq!(ssh(&p, "sw2").jumps, vec![gw.key.clone()]);
    // A regular session of the file that matches the gateway is reused.
    assert_eq!(
        ssh(&p, "sw3").jumps,
        vec![by_name(&p, "bastion2").key.clone()]
    );
    assert!(framework::validate_candidates(&p.candidates).is_empty());
}

#[test]
fn commands_compression_x11_and_passwords() {
    let p = parsed();
    let sw1 = by_name(&p, "sw1");
    let s = ssh(&p, "sw1");
    assert!(s.proxy.is_none(), "a local proxy command is never imported");
    assert!(s.compression);
    assert!(
        sw1.unsupported
            .iter()
            .any(|u| u.starts_with("local proxy command"))
    );
    assert!(sw1.unsupported.iter().any(|u| u.starts_with("X11")));
    assert!(p.issues.iter().any(|i| i.severity == Severity::Warning
        && i.candidate.as_deref() == Some(sw1.key.as_str())
        && i.message.contains("proxy command")));
    assert_eq!(
        by_name(&p, "sw2").secrets,
        vec![(Secret::Password, SecretState::Encrypted)]
    );
    assert!(sw1.secrets.is_empty());
}

#[test]
fn detect() {
    let f = ImportFile::new("x.mxtsessions", TEXT.as_bytes().to_vec());
    assert_eq!(MobaXtermImporter.detect(&f), Confidence::Yes);
    let e = ImportFile::new("MobaXterm.ini", b"[Misc]\nA=1\n".to_vec());
    assert_eq!(MobaXtermImporter.detect(&e), Confidence::Maybe);
    let o = ImportFile::new("notes.txt", b"hello".to_vec());
    assert_eq!(MobaXtermImporter.detect(&o), Confidence::No);
}

#[test]
fn preview_and_apply_roundtrip() {
    let p = parsed();
    let lib = Library::default();
    let imp = MobaXtermImporter;
    let preview = imp.preview(&p, &lib);
    assert_eq!(preview.rows.len(), p.candidates.len());
    assert!(
        preview
            .new_folders
            .contains(&"Datacenter/Paris".to_string())
    );
    let sel = Selection {
        keys: [by_name(&p, "sw1").key.clone()].into(),
        root_folder: "Imported/MobaXterm".into(),
        ..Selection::default()
    };
    let out = framework::apply(imp.name(), &p.candidates, &p.issues, &sel, &lib);
    assert_eq!(out.profiles.len(), 2, "sw1 and its gateway");
    let sw1 = out.profiles.iter().find(|x| x.name == "sw1").unwrap();
    let gw = out
        .profiles
        .iter()
        .find(|x| x.name == "gw.example.com")
        .unwrap();
    assert_eq!(sw1.folder, "Imported/MobaXterm/Datacenter/Paris");
    assert_eq!(sw1.ssh().unwrap().jumps, vec![gw.id.clone()]);
    assert!(out.report.text().contains("local proxy command"));
    // Importing again into the filled library: both are exact duplicates.
    let mut lib = Library::default();
    for x in out.profiles {
        lib.upsert(x);
    }
    let again = framework::apply(imp.name(), &p.candidates, &p.issues, &sel, &lib);
    assert!(again.profiles.is_empty(), "{:?}", again.report);
    assert_eq!(again.report.skipped.len(), 2);
}

#[test]
fn old_fixtures_through_trait() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/mobaxterm");
    for f in ["basic.mxtsessions", "crlf-bom.ini", "truncated.mxtsessions"] {
        let file = ImportFile::new(f, std::fs::read(dir.join(f)).unwrap());
        let p = MobaXtermImporter.parse(&[file]);
        assert!(!p.candidates.is_empty(), "{f}");
    }
    let file = ImportFile::new(
        "b.mxtsessions",
        std::fs::read(dir.join("basic.mxtsessions")).unwrap(),
    );
    let p = MobaXtermImporter.parse(&[file]);
    assert_eq!(
        ssh(&p, "core-sw-01").proxy.as_ref().map(|x| x.port),
        Some(1080)
    );
    assert_eq!(by_name(&p, "lab-tn").profile.folder, "Datacenter/Paris/Lab");
    assert!(
        p.issues
            .iter()
            .any(|i| i.message.contains("this line has no equals sign"))
    );
}
