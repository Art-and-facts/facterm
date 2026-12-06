//! MobaXterm session import (`.mxtsessions` / `MobaXterm.ini`), decoded from
//! `docs/superpowers/specs/2026-11-27-mobaxterm-reference.md`. Unverified
//! against a real export: the report says so and lists everything it could
//! not use. Passwords are never imported.

use super::ImportReport;
use super::framework::{
    Candidate, Confidence, ImportFile, Issue, Parsed, SecretState, SessionImporter,
};
use crate::library::{Library, new_id};
use crate::profile::{
    Flow, Parity, ProxyConfig, ProxyKind, RdpProfile, SerialProfile, SessionKind, SessionProfile,
    SshAuth, SshProfile, TelnetProfile, VncProfile, WebProfile,
};
use crate::secrets::Secret;

pub const NEW_IMPORTER: &str =
    "The MobaXterm importer is new: check the imported sessions. Passwords are never imported.";
const TOP: &str = "MobaXterm";
const SPEEDS: [u32; 11] = [
    1200, 2400, 4800, 9600, 19200, 38400, 57600, 115_200, 460_800, 921_600, 230_400,
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawSession {
    /// MobaXterm folder, `\`-separated as in the file.
    pub folder: String,
    pub name: String,
    pub kind: u32,
    /// Connection fields; index 0 is the type.
    pub conn: Vec<String>,
    /// Terminal fields, `_Std_Colors_0_` expanded.
    pub term: Vec<String>,
    /// 1-based line number in the file.
    pub line: usize,
    pub comment: String,
    pub color: String,
}

#[derive(Debug, Default)]
pub struct ParsedFile {
    pub sessions: Vec<RawSession>,
    pub bad_lines: Vec<(usize, String)>,
}

pub fn unescape(s: &str) -> String {
    s.replace("__PERCENT__", "%")
        .replace("__POURCENT__", "%")
        .replace("__DIEZE__", "#")
        .replace("__EQUAL__", "=")
        .replace("__PTVIRG__", ";")
        .replace("__DBLQUO__", "\"")
        .replace("__PIPE__", "|")
        .replace("__DBLDOT__", ":")
}

/// Slot 16 `_Std_Colors_0_` stands for 16 colour values.
pub fn expand_std_colors(mut f: Vec<String>) -> Vec<String> {
    if f.get(16).map(String::as_str) == Some("_Std_Colors_0_") {
        f.splice(16..17, (0..16).map(|_| "_Std_Color_".to_string()));
    }
    f
}

fn short(s: &str) -> String {
    let t: String = s.chars().take(120).collect();
    if t.len() < s.len() {
        format!("{t}…")
    } else {
        t
    }
}

pub fn parse(text: &str) -> ParsedFile {
    let mut out = ParsedFile::default();
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut in_bookmarks = false;
    let mut folder = String::new();
    for (i, raw) in text.split('\n').enumerate() {
        let line_no = i + 1;
        let line = raw.trim_end_matches('\r');
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            let name = &trimmed[1..trimmed.len() - 1];
            in_bookmarks = name == "Bookmarks" || name.starts_with("Bookmarks_");
            folder.clear();
            continue;
        }
        if !in_bookmarks {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            out.bad_lines.push((line_no, short(trimmed)));
            continue;
        };
        match key.trim() {
            "SubRep" => folder = unescape(value.trim()),
            "ImgNum" => {}
            "" => out.bad_lines.push((line_no, short(trimmed))),
            name => {
                let sections: Vec<&str> = value.split('#').collect();
                let conn: Vec<String> = sections
                    .get(2)
                    .map(|c| c.split('%').map(unescape).collect())
                    .unwrap_or_default();
                let Some(kind) = conn.first().and_then(|k| k.trim().parse::<u32>().ok()) else {
                    out.bad_lines.push((line_no, short(trimmed)));
                    continue;
                };
                let term = sections
                    .get(3)
                    .map(|t| expand_std_colors(t.split('%').map(unescape).collect()))
                    .unwrap_or_default();
                let text_of = |i: usize| sections.get(i).map(|t| unescape(t)).unwrap_or_default();
                out.sessions.push(RawSession {
                    folder: folder.clone(),
                    name: unescape(name),
                    kind,
                    conn,
                    term,
                    line: line_no,
                    comment: text_of(5),
                    color: text_of(6),
                });
            }
        }
    }
    out
}

pub struct MobaImport {
    pub profiles: Vec<SessionProfile>,
    pub report: ImportReport,
}

fn field(s: &RawSession, i: usize) -> &str {
    s.conn.get(i).map(|v| v.trim()).unwrap_or("")
}

fn folder_of(sub: &str) -> String {
    let parts: Vec<&str> = sub
        .split(['\\', '/'])
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect();
    if parts.is_empty() {
        TOP.into()
    } else {
        format!("{TOP}/{}", parts.join("/"))
    }
}

fn kind_name(k: u32) -> String {
    match k {
        2 => "Rsh",
        3 => "XDMCP",
        4 => "RDP",
        5 => "VNC",
        6 => "FTP",
        9 => "File",
        10 => "Shell",
        11 => "Browser",
        12 => "Mosh",
        13 => "S3",
        14 => "WSL",
        _ => return format!("type {k}"),
    }
    .to_string()
}

/// Highest connection-field index each mapped type reads.
fn expected_fields(kind: u32) -> usize {
    match kind {
        0 => 27,
        1 => 19,
        8 => 9,
        _ => 0,
    }
}

/// Reports for one session.
struct Notes<'a> {
    s: &'a RawSession,
    out: &'a mut Vec<String>,
    /// Start each line with the session name and line (the old flat report).
    prefix: bool,
}

impl Notes<'_> {
    fn add(&mut self, what: impl std::fmt::Display) {
        if self.prefix {
            self.out
                .push(format!("“{}” (line {}): {what}", self.s.name, self.s.line));
        } else {
            self.out.push(format!("Line {}: {what}", self.s.line));
        }
    }

    /// A numeric field: parsed, or reported when present but unusable.
    fn num<T: std::str::FromStr>(&mut self, i: usize, what: &str) -> Option<T> {
        let v = field(self.s, i);
        if v.is_empty() {
            return None;
        }
        let r = v.parse().ok();
        if r.is_none() {
            self.add(format!(
                "the {what} “{v}” could not be read; the default was used."
            ));
        }
        r
    }

    fn port(&mut self, i: usize, default: u16) -> u16 {
        self.num::<u16>(i, "port")
            .filter(|p| *p > 0)
            .unwrap_or(default)
    }
}

/// Proxy from (type, host, port, login, command) fields.
fn proxy(n: &mut Notes, idx: [usize; 5]) -> Option<ProxyConfig> {
    let t: u32 = n.num(idx[0], "proxy type").unwrap_or(0);
    let kind = match t {
        0 => return None,
        1 => ProxyKind::Socks4,
        2 => ProxyKind::Socks5,
        3 => ProxyKind::Http,
        5 => ProxyKind::Command,
        other => {
            let what = match other {
                4 => "Telnet proxy",
                6 => "SSH port-forwarding proxy",
                7 => "SSH command proxy",
                _ => "unknown proxy type",
            };
            n.add(format!("its {what} was not imported."));
            return None;
        }
    };
    let default_port = if kind == ProxyKind::Http { 8080 } else { 1080 };
    Some(ProxyConfig {
        kind,
        host: field(n.s, idx[1]).to_string(),
        port: n.port(idx[2], default_port),
        username: field(n.s, idx[3]).to_string(),
        command: field(n.s, idx[4]).to_string(),
    })
}

fn note_key(n: &mut Notes, key: &str) {
    if [
        "_ProfileDir_",
        "_CurrentDrive_",
        "_MyDocuments_",
        "_AppDataDir_",
    ]
    .iter()
    .any(|t| key.contains(t))
    {
        n.add(format!("the key path “{key}” uses a MobaXterm placeholder. Edit the session to point at the key file."));
    }
}

/// Serial fields (type 8).
fn serial(n: &mut Notes) -> SerialProfile {
    let mut sp = SerialProfile::default();
    let pname = field(n.s, 8);
    if !pname.is_empty() {
        sp.port = Some(pname.to_string());
    } else if n.num::<i64>(1, "serial port").is_some_and(|i| i >= 0) {
        n.add("the serial port was saved by list position only; choose it when connecting.");
    }
    if let Some(v) = n.num::<u32>(2, "speed") {
        let baud = if v > 100_000 {
            v.checked_sub(1_000_000).filter(|b| *b > 0)
        } else {
            SPEEDS.get(v as usize).copied()
        };
        match baud {
            Some(b) => sp.baud = b,
            None => n.add(format!(
                "the speed value {v} is not understood; 9600 was used."
            )),
        }
    }
    if let Some(d) = n.num::<u8>(3, "data bits") {
        if d <= 3 {
            sp.data_bits = 5 + d;
        } else {
            n.add(format!(
                "the data bits value {d} is not understood; 8 was used."
            ));
        }
    }
    match n.num::<u8>(4, "stop bits") {
        Some(0) | None => {}
        Some(1) => sp.stop_bits = 2,
        Some(v) => n.add(format!(
            "the stop bits value {v} is not understood; 1 was used."
        )),
    }
    sp.parity = match n.num::<u8>(5, "parity").unwrap_or(0) {
        0 => Parity::None,
        1 => Parity::Odd,
        2 => Parity::Even,
        3 => Parity::Mark,
        4 => Parity::Space,
        v => {
            n.add(format!(
                "the parity value {v} is not understood; none was used."
            ));
            Parity::None
        }
    };
    sp.flow = match n.num::<u8>(6, "flow control").unwrap_or(0) {
        0 => Flow::None,
        1 => Flow::XonXoff,
        2 => Flow::RtsCts,
        3 => {
            n.add("DSR/DTR flow control is not supported; it was set to none.");
            Flow::None
        }
        v => {
            n.add(format!(
                "the flow control value {v} is not understood; none was used."
            ));
            Flow::None
        }
    };
    sp
}

/// The connection a profile reaches through its first jump, for comparing.
fn jump_target<'a>(
    p: &SessionProfile,
    pool: &'a [&'a SessionProfile],
) -> Option<(&'a str, u16, &'a str)> {
    let SessionKind::Ssh(s) = &p.kind else {
        return None;
    };
    let id = s.jumps.first()?;
    match &pool.iter().find(|q| &q.id == id)?.kind {
        SessionKind::Ssh(j) => Some((j.host.as_str(), j.port, j.username.as_str())),
        _ => None,
    }
}

/// Same session: name, folder, connection fields and jump target (ids ignored).
fn same(
    a: &SessionProfile,
    b: &SessionProfile,
    a_jump: Option<(&str, u16, &str)>,
    pool: &[&SessionProfile],
) -> bool {
    let strip = |k: &SessionKind| match k {
        SessionKind::Ssh(s) => SessionKind::Ssh(SshProfile {
            jumps: vec![],
            ..s.clone()
        }),
        k => k.clone(),
    };
    a.name == b.name
        && a.folder == b.folder
        && strip(&a.kind) == strip(&b.kind)
        && a_jump == jump_target(b, pool)
}

/// Text from a file that may be UTF-8 or (older Windows files)
/// Windows-1252. Returns the text and whether it was not UTF-8.
pub fn decode(bytes: &[u8]) -> (String, bool) {
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    if let Ok(s) = std::str::from_utf8(bytes) {
        return (s.to_string(), false);
    }
    const HIGH: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž',
        '\u{8f}', '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}',
        'ž', 'Ÿ',
    ];
    let text = bytes
        .iter()
        .map(|&b| match b {
            0x80..=0x9F => HIGH[(b - 0x80) as usize],
            b => b as char,
        })
        .collect();
    (text, true)
}

pub fn import_bytes(bytes: &[u8], existing: &Library) -> MobaImport {
    let (text, cp1252) = decode(bytes);
    let mut r = import(&text, existing);
    if cp1252 {
        r.report.problems.insert(
            1,
            "The file is not UTF-8; it was read as Windows-1252. Check names with accents.".into(),
        );
    }
    r
}

pub fn import(text: &str, existing: &Library) -> MobaImport {
    let parsed = parse(text);
    let mut report = ImportReport::default();
    let mut problems = vec![NEW_IMPORTER.to_string()];
    if parsed.sessions.is_empty() && parsed.bad_lines.is_empty() {
        problems.push("No MobaXterm sessions were found in this file. Choose a .mxtsessions export or MobaXterm.ini.".into());
    }
    for (n, l) in &parsed.bad_lines {
        problems.push(format!("Line {n} could not be read: {l}"));
    }
    let mut out: Vec<SessionProfile> = Vec::new();
    let mut counted_jumps = std::collections::HashSet::new();
    for s in &parsed.sessions {
        let folder = folder_of(&s.folder);
        let name = s.name.trim().to_string();
        if name.is_empty() {
            problems.push(format!(
                "Line {}: a session without a name was skipped.",
                s.line
            ));
            continue;
        }
        let mut n = Notes {
            s,
            out: &mut problems,
            prefix: true,
        };
        let want = expected_fields(s.kind);
        if s.conn.len() < 2 || (want > 0 && s.conn.len() < want) {
            n.add("the line is shorter than expected (older export?); missing fields such as port or user took their defaults.");
        }
        let comment = s.comment.trim();
        if !comment.is_empty() {
            n.add(format!("its comment “{comment}” was not imported."));
        }
        let color = s.color.trim();
        if !color.is_empty() && color != "-1" && color != "0" {
            n.add(format!("its tab colour ({color}) was not imported."));
        }
        let mut jump: Option<SessionProfile> = None;
        let kind = match s.kind {
            0 | 7 => {
                let key = field(s, 14).to_string();
                if s.kind == 7 {
                    n.add("an SFTP session: imported as SSH (with the file explorer); SFTP-specific options were not read.");
                }
                if s.kind == 0 {
                    note_key(&mut n, &key);
                }
                let key = if s.kind == 0 { key } else { String::new() };
                let ssh = SshProfile {
                    host: field(s, 1).to_string(),
                    port: n.port(2, 22),
                    username: field(s, 3).to_string(),
                    auth: if key.is_empty() {
                        SshAuth::Password
                    } else {
                        SshAuth::Key
                    },
                    key_path: Some(key).filter(|k| !k.is_empty()),
                    proxy: if s.kind == 0 {
                        proxy(&mut n, [19, 20, 21, 22, 26])
                    } else {
                        None
                    },
                    ..SshProfile::default()
                };
                let gw = field(s, 8);
                if s.kind == 0 && !gw.is_empty() {
                    if gw.contains([':', '|', '@', ',']) {
                        n.add(format!(
                            "its gateway “{gw}” looks like several hops; it was not imported."
                        ));
                    } else {
                        let gw_key = field(s, 15).to_string();
                        note_key(&mut n, &gw_key);
                        jump = Some(SessionProfile {
                            id: new_id(),
                            name: gw.to_string(),
                            folder: folder.clone(),
                            color: None,
                            kind: SessionKind::Ssh(SshProfile {
                                host: gw.to_string(),
                                port: n.port(9, 22),
                                username: field(s, 10).to_string(),
                                auth: if gw_key.is_empty() {
                                    SshAuth::Password
                                } else {
                                    SshAuth::Key
                                },
                                key_path: Some(gw_key).filter(|k| !k.is_empty()),
                                ..SshProfile::default()
                            }),
                            ..Default::default()
                        });
                    }
                }
                if s.kind == 0 && field(s, 5) == "-1" {
                    n.add("X11 forwarding is not supported and was ignored.");
                }
                if s.kind == 0 && !field(s, 7).is_empty() {
                    n.add(format!(
                        "its startup command “{}” was not imported.",
                        field(s, 7)
                    ));
                }
                SessionKind::Ssh(ssh)
            }
            1 => {
                if !field(s, 3).is_empty() {
                    n.add(format!("its login “{}” was not imported (facterm Telnet sessions log in at the prompt).", field(s, 3)));
                }
                if !field(s, 4).is_empty() {
                    n.add(format!(
                        "its extra Telnet options “{}” were not imported.",
                        field(s, 4)
                    ));
                }
                if [5, 16, 17]
                    .iter()
                    .any(|i| !matches!(field(s, *i), "" | "0"))
                {
                    n.add("its Telnet client, negotiation and newline settings were not imported; check the newline in the session.");
                }
                if !field(s, 6).is_empty() {
                    n.add(format!("its SSH gateway {} was not imported (facterm Telnet sessions have no jump host).", field(s, 6)));
                }
                SessionKind::Telnet(TelnetProfile {
                    host: field(s, 1).to_string(),
                    port: n.port(2, 23),
                    keepalive_secs: n.num(18, "keepalive").unwrap_or(60),
                    proxy: proxy(&mut n, [11, 12, 13, 14, 15]),
                    ..TelnetProfile::default()
                })
            }
            8 => SessionKind::Serial(serial(&mut n)),
            k => SessionKind::Unsupported {
                kind_name: kind_name(k),
                host: field(s, 1).to_string(),
                port: n.num(2, "port").unwrap_or(0),
                username: field(s, 3).to_string(),
            },
        };
        let profile = SessionProfile {
            id: new_id(),
            name,
            folder,
            color: None,
            kind,
            ..Default::default()
        };
        // Skip what already exists (same fields, same jump target).
        let jump_key = jump.as_ref().and_then(|j| match &j.kind {
            SessionKind::Ssh(x) => Some((x.host.clone(), x.port, x.username.clone())),
            _ => None,
        });
        let pool: Vec<&SessionProfile> = existing.profiles.iter().chain(out.iter()).collect();
        let jk = jump_key
            .as_ref()
            .map(|(h, p, u)| (h.as_str(), *p, u.as_str()));
        if pool.iter().any(|e| same(&profile, e, jk, &pool)) {
            report.skipped_existing += 1;
            // Its jump host already exists too: count it once.
            if let Some(j) = &jump
                && let Some(e) = pool.iter().find(|e| same(j, e, None, &pool))
                && counted_jumps.insert(e.id.clone())
            {
                report.skipped_existing += 1;
            }
            continue;
        }
        let mut profile = profile;
        if let Some(j) = jump {
            // Reuse an identical jump profile; add it only with its session.
            let id = match pool.iter().find(|e| same(&j, e, None, &pool)) {
                Some(e) => e.id.clone(),
                None => {
                    let id = j.id.clone();
                    out.push(j);
                    id
                }
            };
            if let SessionKind::Ssh(s) = &mut profile.kind {
                s.jumps = vec![id];
            }
        }
        out.push(profile);
    }
    report.added = out.len();
    report.problems = problems;
    MobaImport {
        profiles: out,
        report,
    }
}

// ---------------------------------------------------------------------------
// SessionImporter (preview → import pipeline)
// ---------------------------------------------------------------------------

/// MobaXterm through the shared import pipeline ([`super::framework`]).
///
/// Differences from the older [`import`]: the folder keeps MobaXterm's tree
/// without a `MobaXterm/` prefix (the app sets `Selection::root_folder`),
/// RDP, VNC and http(s) Browser sessions become real sessions, comments go
/// to the notes, gateways become helper candidates (one per distinct
/// gateway, or the matching regular session of the file), and a local proxy
/// command is never imported (it would run a program from an imported file).
pub struct MobaXtermImporter;

const ID: &str = "mobaxterm";

impl SessionImporter for MobaXtermImporter {
    fn id(&self) -> &'static str {
        ID
    }

    fn name(&self) -> &'static str {
        "MobaXterm"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["mxtsessions", "ini"]
    }

    fn hint(&self) -> &'static str {
        "In MobaXterm, right-click “User sessions” → Export all sessions to a .mxtsessions file, or choose MobaXterm.ini."
    }

    fn detect(&self, file: &ImportFile) -> Confidence {
        let (text, _) = file.text();
        if !parse(&text).sessions.is_empty() {
            Confidence::Yes
        } else if self.extensions().contains(&file.extension().as_str()) {
            Confidence::Maybe
        } else {
            Confidence::No
        }
    }

    fn parse(&self, files: &[ImportFile]) -> Parsed {
        candidates(files)
    }
}

/// A gateway (jump host) as written on a session line.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Gateway {
    host: String,
    port: u16,
    user: String,
    key: Option<String>,
}

/// Lower-cased keys of the `[Passwords]` section (MobaXterm.ini only). The
/// values are encrypted with the master password and are never read.
fn stored_password_keys(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut inside = false;
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with('[') && t.ends_with(']') {
            inside = t.eq_ignore_ascii_case("[Passwords]");
            continue;
        }
        if inside && let Some((k, _)) = t.split_once('=') {
            out.push(k.trim().to_lowercase());
        }
    }
    out
}

/// Whether `[Passwords]` has an entry for `user@host`. Keys look like
/// `ssh22:user@host` (from knowledge of MobaXterm.ini, not from the binary).
fn has_stored_password(keys: &[String], user: &str, host: &str) -> bool {
    if user.is_empty() || host.is_empty() {
        return false;
    }
    let want = format!("{user}@{host}").to_lowercase();
    keys.iter()
        .any(|k| *k == want || k.rsplit_once(':').is_some_and(|(_, r)| r == want))
}

/// `\`-separated MobaXterm folder → facterm folder (no `MobaXterm/` prefix).
fn plain_folder(sub: &str) -> String {
    sub.split(['\\', '/'])
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("/")
}

/// Non-default connection fields from index `from` on, as one line.
fn undecoded(s: &RawSession, from: usize) -> Option<String> {
    let parts: Vec<String> = s
        .conn
        .iter()
        .enumerate()
        .skip(from)
        .filter(|(_, v)| !matches!(v.trim(), "" | "0"))
        .map(|(i, v)| format!("{i}: {}", v.trim()))
        .collect();
    (!parts.is_empty()).then(|| format!("undecoded fields = {}", parts.join(", ")))
}

/// The MobaXterm parse for the shared pipeline: one candidate per session,
/// plus one helper per distinct gateway.
pub fn candidates(files: &[ImportFile]) -> Parsed {
    let mut out = Parsed {
        importer: ID,
        ..Parsed::default()
    };
    out.issues.push(Issue::info(None, NEW_IMPORTER));
    // (candidate index, gateway), resolved once every session is known.
    let mut gateways: Vec<(usize, Gateway)> = Vec::new();
    for (fi, f) in files.iter().enumerate() {
        let (text, not_utf8) = f.text();
        let tag = if files.len() > 1 {
            format!("{}: ", f.file_name())
        } else {
            String::new()
        };
        if not_utf8 {
            out.issues.push(Issue::warning(
                None,
                format!("{tag}the file is not UTF-8; it was decoded as UTF-16 or Windows-1252. Check names with accents."),
            ));
        }
        let parsed = parse(&text);
        let passwords = stored_password_keys(&text);
        if parsed.sessions.is_empty() && parsed.bad_lines.is_empty() {
            out.issues.push(Issue::warning(
                None,
                format!("{tag}no MobaXterm sessions were found. Choose a .mxtsessions export or MobaXterm.ini."),
            ));
        }
        for (n, l) in &parsed.bad_lines {
            out.issues.push(Issue::warning(
                None,
                format!("{tag}line {n} could not be read: {l}"),
            ));
        }
        for s in &parsed.sessions {
            if s.name.trim().is_empty() {
                out.issues.push(Issue::warning(
                    None,
                    format!(
                        "{tag}line {}: a session without a name was skipped.",
                        s.line
                    ),
                ));
                continue;
            }
            let key = format!("{fi}:{}", s.line);
            let (cand, gw, msgs) = candidate(s, &key, &passwords, f);
            for m in msgs {
                out.issues
                    .push(Issue::warning(Some(&key), format!("{tag}{m}")));
            }
            if let Some(g) = gw {
                gateways.push((out.candidates.len(), g));
            }
            out.candidates.push(cand);
        }
    }
    resolve_gateways(&mut out.candidates, gateways);
    out
}

/// Points each session at its gateway: a regular SSH session of the file
/// with the same host, port and user, or one shared helper per gateway.
fn resolve_gateways(cands: &mut Vec<Candidate>, gateways: Vec<(usize, Gateway)>) {
    let mut helpers: std::collections::BTreeMap<Gateway, String> = Default::default();
    for (idx, g) in gateways {
        let existing = cands.iter().find(|c| {
            !c.helper
                && c.key != cands.get(idx).map(|x| x.key.as_str()).unwrap_or("")
                && matches!(&c.profile.kind, SessionKind::Ssh(s)
                    if s.host.eq_ignore_ascii_case(&g.host)
                        && s.port == g.port
                        && s.username == g.user
                        && s.jumps.is_empty()
                        && (g.key.is_none() || s.key_path == g.key))
        });
        let target = if let Some(c) = existing {
            c.key.clone()
        } else if let Some(k) = helpers.get(&g) {
            k.clone()
        } else {
            let mut key = format!("gateway:{}@{}:{}", g.user, g.host, g.port);
            if cands.iter().any(|c| c.key == key) {
                key = format!("{key}#{}", helpers.len());
            }
            let first = cands.get(idx);
            let mut c = Candidate::new(
                key.clone(),
                SessionProfile {
                    name: g.host.clone(),
                    folder: first.map(|c| c.profile.folder.clone()).unwrap_or_default(),
                    origin: first.and_then(|c| c.profile.origin.clone()),
                    kind: SessionKind::Ssh(SshProfile {
                        host: g.host.clone(),
                        port: g.port,
                        username: g.user.clone(),
                        auth: if g.key.is_some() {
                            SshAuth::Key
                        } else {
                            SshAuth::Password
                        },
                        key_path: g.key.clone(),
                        ..SshProfile::default()
                    }),
                    ..SessionProfile::default()
                },
            );
            c.helper = true;
            cands.push(c);
            helpers.insert(g, key.clone());
            key
        };
        if let Some(SessionKind::Ssh(s)) = cands.get_mut(idx).map(|c| &mut c.profile.kind) {
            s.jumps = vec![target];
        }
    }
}

/// A local proxy command is never imported: it is moved to `unsupported`.
fn drop_command_proxy(p: &mut Option<ProxyConfig>, n: &mut Notes, unsupported: &mut Vec<String>) {
    if p.as_ref().is_some_and(|p| p.kind == ProxyKind::Command) {
        let cmd = p.take().map(|p| p.command).unwrap_or_default();
        n.add("its local proxy command was not imported (imported commands are never run).");
        unsupported.push(format!("local proxy command = {cmd}"));
    }
}

/// One session line → candidate, its gateway (if any) and its notes.
fn candidate(
    s: &RawSession,
    key: &str,
    passwords: &[String],
    file: &ImportFile,
) -> (Candidate, Option<Gateway>, Vec<String>) {
    let mut msgs = Vec::new();
    let mut unsupported = Vec::new();
    let mut secrets = Vec::new();
    let mut gateway = None;
    let mut n = Notes {
        s,
        out: &mut msgs,
        prefix: false,
    };
    let want = expected_fields(s.kind);
    if s.conn.len() < 2 || (want > 0 && s.conn.len() < want) {
        n.add("the line is shorter than expected (older export?); missing fields such as port or user took their defaults.");
    }
    let color = s.color.trim();
    if !color.is_empty() && color != "-1" && color != "0" {
        unsupported.push(format!("tab colour = {color}"));
    }
    let password_for = |user: &str, host: &str, secrets: &mut Vec<(Secret, SecretState)>| {
        if has_stored_password(passwords, user, host) {
            secrets.push((Secret::Password, SecretState::Encrypted));
        }
    };
    let kind = match s.kind {
        0 | 7 => {
            let sftp = s.kind == 7;
            if sftp {
                n.add("an SFTP session: imported as SSH (with the file explorer); SFTP-specific options were not read.");
            }
            let key_path = if sftp {
                String::new()
            } else {
                field(s, 14).to_string()
            };
            note_key(&mut n, &key_path);
            let mut ssh = SshProfile {
                host: field(s, 1).to_string(),
                port: n.port(2, 22),
                username: field(s, 3).to_string(),
                auth: if key_path.is_empty() {
                    SshAuth::Password
                } else {
                    SshAuth::Key
                },
                key_path: Some(key_path).filter(|k| !k.is_empty()),
                ..SshProfile::default()
            };
            if !sftp {
                ssh.compression = field(s, 6) == "-1";
                if field(s, 5) == "-1" {
                    unsupported.push("X11 forwarding = on".to_string());
                }
                let cmd = field(s, 7);
                if !cmd.is_empty() {
                    unsupported.push(format!("execute command = {cmd}"));
                }
                ssh.proxy = proxy(&mut n, [19, 20, 21, 22, 26]);
                drop_command_proxy(&mut ssh.proxy, &mut n, &mut unsupported);
                let gw = field(s, 8);
                if gw.contains([':', '|', '@', ',']) {
                    n.add(format!(
                        "its gateway “{gw}” looks like several hops; it was not imported."
                    ));
                    unsupported.push(format!("gateway = {gw}"));
                } else if !gw.is_empty() {
                    let gw_key = field(s, 15).to_string();
                    note_key(&mut n, &gw_key);
                    gateway = Some(Gateway {
                        host: gw.to_string(),
                        port: n.port(9, 22),
                        user: field(s, 10).to_string(),
                        key: Some(gw_key).filter(|k| !k.is_empty()),
                    });
                }
            }
            if ssh.auth == SshAuth::Password {
                password_for(&ssh.username, &ssh.host, &mut secrets);
            }
            SessionKind::Ssh(ssh)
        }
        1 => {
            for (i, what) in [
                (3, "Telnet login"),
                (4, "Telnet extra options"),
                (5, "Telnet client"),
                (16, "negotiation mode"),
                (17, "telnet newline"),
            ] {
                let v = field(s, i);
                if !matches!(v, "" | "0") {
                    unsupported.push(format!("{what} = {v}"));
                }
            }
            if !field(s, 6).is_empty() {
                n.add(
                    "its SSH gateway was not imported (facterm Telnet sessions have no jump host).",
                );
                unsupported.push(format!("gateway = {}", field(s, 6)));
            }
            let mut px = proxy(&mut n, [11, 12, 13, 14, 15]);
            drop_command_proxy(&mut px, &mut n, &mut unsupported);
            SessionKind::Telnet(TelnetProfile {
                host: field(s, 1).to_string(),
                port: n.port(2, 23),
                keepalive_secs: n.num(18, "keepalive").unwrap_or(60),
                proxy: px,
                ..TelnetProfile::default()
            })
        }
        4 => {
            // Only host, port and user are documented for RDP.
            let user = field(s, 3);
            let (domain, username) = match user.split_once('\\') {
                Some((d, u)) => (d.to_string(), u.to_string()),
                None => (String::new(), user.to_string()),
            };
            unsupported.extend(undecoded(s, 4).map(|u| format!("RDP {u}")));
            let host = field(s, 1).to_string();
            password_for(user, &host, &mut secrets);
            SessionKind::Rdp(RdpProfile {
                port: n.port(2, 3389),
                host,
                username,
                domain,
                ..RdpProfile::default()
            })
        }
        5 => {
            // Only host and port are documented for VNC.
            unsupported.extend(undecoded(s, 3).map(|u| format!("VNC {u}")));
            SessionKind::Vnc(VncProfile {
                host: field(s, 1).to_string(),
                port: n.port(2, 5900),
                ..VncProfile::default()
            })
        }
        8 => SessionKind::Serial(serial(&mut n)),
        11 if let Some(url) = http_url(field(s, 1)) => {
            unsupported.extend(undecoded(s, 2).map(|u| format!("Browser {u}")));
            SessionKind::Web(WebProfile { url })
        }
        k => {
            n.add(format!(
                "MobaXterm {} sessions cannot be opened in facterm; it was kept as a placeholder.",
                kind_name(k)
            ));
            SessionKind::Unsupported {
                kind_name: kind_name(k),
                host: field(s, 1).to_string(),
                port: n.num(2, "port").unwrap_or(0),
                username: field(s, 3).to_string(),
            }
        }
    };
    let profile = SessionProfile {
        name: s.name.trim().to_string(),
        folder: plain_folder(&s.folder),
        kind,
        notes: s.comment.trim().to_string(),
        origin: Some(format!("{ID}:{}", file.file_name())),
        ..SessionProfile::default()
    };
    let mut c = Candidate::new(key, profile);
    c.unsupported = unsupported;
    c.secrets = secrets;
    (c, gateway, msgs)
}

/// `s` with a lower-case `http://` / `https://` scheme, if it is one.
fn http_url(s: &str) -> Option<String> {
    let (scheme, rest) = s.split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    (matches!(scheme.as_str(), "http" | "https") && !rest.trim().is_empty())
        .then(|| format!("{scheme}://{rest}"))
}
