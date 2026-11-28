//! MobaXterm session import (`.mxtsessions` / `MobaXterm.ini`), decoded from
//! `docs/superpowers/specs/2026-11-27-mobaxterm-reference.md`. Unverified
//! against a real export: the report says so and lists everything it could
//! not use. Passwords are never imported.

use super::ImportReport;
use crate::library::{Library, new_id};
use crate::profile::{
    Flow, Parity, ProxyConfig, ProxyKind, SerialProfile, SessionKind, SessionProfile, SshAuth,
    SshProfile, TelnetProfile,
};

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
                out.sessions.push(RawSession {
                    folder: folder.clone(),
                    name: unescape(name),
                    kind,
                    conn,
                    term,
                    line: line_no,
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

fn num<T: std::str::FromStr>(s: &RawSession, i: usize) -> Option<T> {
    field(s, i).parse().ok()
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

fn kind_name(k: u32) -> &'static str {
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
        _ => "unknown",
    }
}

/// Proxy from (type, host, port, login, command) fields.
fn proxy(s: &RawSession, idx: [usize; 5], problems: &mut Vec<String>) -> Option<ProxyConfig> {
    let t: u32 = num(s, idx[0]).unwrap_or(0);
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
            problems.push(format!(
                "“{}” (line {}): its {what} was not imported.",
                s.name, s.line
            ));
            return None;
        }
    };
    Some(ProxyConfig {
        kind,
        host: field(s, idx[1]).to_string(),
        port: num(s, idx[2]).unwrap_or(match kind {
            ProxyKind::Http => 8080,
            _ => 1080,
        }),
        username: field(s, idx[3]).to_string(),
        command: field(s, idx[4]).to_string(),
    })
}

fn note_key(name: &str, line: usize, key: &str, problems: &mut Vec<String>) {
    if key.contains('_')
        && [
            "_ProfileDir_",
            "_CurrentDrive_",
            "_MyDocuments_",
            "_AppDataDir_",
        ]
        .iter()
        .any(|t| key.contains(t))
    {
        problems.push(format!(
            "“{name}” (line {line}): the key path “{key}” uses a MobaXterm placeholder. Edit the session to point at the key file."
        ));
    }
}

/// Same connection: name, folder and kind (ids ignored).
fn same(a: &SessionProfile, b: &SessionProfile) -> bool {
    let strip = |k: &SessionKind| match k {
        SessionKind::Ssh(s) => SessionKind::Ssh(SshProfile {
            jumps: vec![],
            ..s.clone()
        }),
        k => k.clone(),
    };
    a.name == b.name && a.folder == b.folder && strip(&a.kind) == strip(&b.kind)
}

pub fn import(text: &str, existing: &Library) -> MobaImport {
    let parsed = parse(text);
    let mut report = ImportReport::default();
    let mut problems = vec![NEW_IMPORTER.to_string()];
    for (n, l) in &parsed.bad_lines {
        problems.push(format!("Line {n} could not be read: {l}"));
    }
    let mut out: Vec<SessionProfile> = Vec::new();
    let known = |p: &SessionProfile, out: &[SessionProfile]| {
        existing
            .profiles
            .iter()
            .chain(out.iter())
            .find(|e| same(e, p))
            .map(|e| e.id.clone())
    };
    for s in &parsed.sessions {
        let folder = folder_of(&s.folder);
        let mut profile = SessionProfile {
            id: new_id(),
            name: s.name.trim().to_string(),
            folder: folder.clone(),
            color: None,
            kind: SessionKind::Local { shell: None },
        };
        if profile.name.is_empty() {
            problems.push(format!(
                "Line {}: a session without a name was skipped.",
                s.line
            ));
            continue;
        }
        if s.conn.len() < 2 {
            problems.push(format!(
                "“{}” (line {}): no connection details; check the imported session.",
                s.name, s.line
            ));
        }
        profile.kind = match s.kind {
            0 | 7 => {
                let key = field(s, 14).to_string();
                note_key(&s.name, s.line, &key, &mut problems);
                let mut ssh = SshProfile {
                    host: field(s, 1).to_string(),
                    port: num(s, 2).filter(|p| *p > 0).unwrap_or(22),
                    username: field(s, 3).to_string(),
                    auth: if key.is_empty() {
                        SshAuth::Password
                    } else {
                        SshAuth::Key
                    },
                    key_path: Some(key).filter(|k| !k.is_empty()),
                    proxy: if s.kind == 0 {
                        proxy(s, [19, 20, 21, 22, 26], &mut problems)
                    } else {
                        None
                    },
                    ..SshProfile::default()
                };
                let gw = field(s, 8);
                if s.kind == 0 && !gw.is_empty() {
                    let gw_key = field(s, 15).to_string();
                    note_key(&s.name, s.line, &gw_key, &mut problems);
                    let jump = SessionProfile {
                        id: new_id(),
                        name: gw.to_string(),
                        folder: folder.clone(),
                        color: None,
                        kind: SessionKind::Ssh(SshProfile {
                            host: gw.to_string(),
                            port: num(s, 9).filter(|p| *p > 0).unwrap_or(22),
                            username: field(s, 10).to_string(),
                            auth: if gw_key.is_empty() {
                                SshAuth::Password
                            } else {
                                SshAuth::Key
                            },
                            key_path: Some(gw_key).filter(|k| !k.is_empty()),
                            ..SshProfile::default()
                        }),
                    };
                    let id = match known(&jump, &out) {
                        Some(id) => id,
                        None => {
                            let id = jump.id.clone();
                            out.push(jump);
                            id
                        }
                    };
                    ssh.jumps = vec![id];
                }
                if field(s, 5) == "-1" {
                    problems.push(format!(
                        "“{}” (line {}): X11 forwarding is not supported and was ignored.",
                        s.name, s.line
                    ));
                }
                if !field(s, 7).is_empty() {
                    problems.push(format!(
                        "“{}” (line {}): its startup command “{}” was not imported.",
                        s.name,
                        s.line,
                        field(s, 7)
                    ));
                }
                SessionKind::Ssh(ssh)
            }
            1 => {
                if !field(s, 6).is_empty() {
                    problems.push(format!(
                        "“{}” (line {}): its SSH gateway {} was not imported (facterm Telnet sessions have no jump host).",
                        s.name,
                        s.line,
                        field(s, 6)
                    ));
                }
                SessionKind::Telnet(TelnetProfile {
                    host: field(s, 1).to_string(),
                    port: num(s, 2).filter(|p| *p > 0).unwrap_or(23),
                    keepalive_secs: num(s, 18).unwrap_or(60),
                    proxy: proxy(s, [11, 12, 13, 14, 15], &mut problems),
                    ..TelnetProfile::default()
                })
            }
            8 => {
                let mut sp = SerialProfile::default();
                let name = field(s, 8);
                if !name.is_empty() {
                    sp.port = Some(name.to_string());
                } else if num::<i64>(s, 1).is_some_and(|i| i >= 0) {
                    problems.push(format!(
                        "“{}” (line {}): the serial port was saved by list position only; choose it when connecting.",
                        s.name, s.line
                    ));
                }
                if let Some(v) = num::<u32>(s, 2) {
                    sp.baud = if v > 100_000 {
                        v - 1_000_000
                    } else {
                        SPEEDS.get(v as usize).copied().unwrap_or(9600)
                    };
                }
                if let Some(d) = num::<u8>(s, 3) {
                    sp.data_bits = (5 + d).min(8);
                }
                if let Some(st) = num::<u8>(s, 4) {
                    sp.stop_bits = if st == 1 { 2 } else { 1 };
                }
                sp.parity = match num::<u8>(s, 5).unwrap_or(0) {
                    1 => Parity::Odd,
                    2 => Parity::Even,
                    3 => Parity::Mark,
                    4 => Parity::Space,
                    _ => Parity::None,
                };
                sp.flow = match num::<u8>(s, 6).unwrap_or(0) {
                    1 => Flow::XonXoff,
                    2 => Flow::RtsCts,
                    3 => {
                        problems.push(format!(
                            "“{}” (line {}): DSR/DTR flow control is not supported; it was set to none.",
                            s.name, s.line
                        ));
                        Flow::None
                    }
                    _ => Flow::None,
                };
                SessionKind::Serial(sp)
            }
            k => SessionKind::Unsupported {
                kind_name: kind_name(k).into(),
                host: field(s, 1).to_string(),
                port: num(s, 2).unwrap_or(0),
                username: field(s, 3).to_string(),
            },
        };
        if known(&profile, &out).is_some() {
            report.skipped_existing += 1;
            continue;
        }
        out.push(profile);
    }
    // Jump profiles that already existed were not added; count skips for
    // the gateway entries reused from the library.
    let reused_jumps = parsed
        .sessions
        .iter()
        .filter(|s| s.kind == 0 && !field(s, 8).is_empty())
        .map(|s| (folder_of(&s.folder), field(s, 8).to_string()))
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .filter(|(f, n)| {
            existing
                .profiles
                .iter()
                .any(|p| &p.folder == f && &p.name == n)
                && !out.iter().any(|p| &p.folder == f && &p.name == n)
        })
        .count();
    report.skipped_existing += reused_jumps;
    report.added = out.len();
    report.problems = problems;
    MobaImport {
        profiles: out,
        report,
    }
}
