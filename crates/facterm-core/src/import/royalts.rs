//! Royal TS / Royal TSX import: documents (`.rtsz`, XML) and RoyalJSON
//! (`.rjson`, `.json`).
//!
//! # Evidence
//!
//! Verified (read in the source named):
//!
//! * RoyalJSON, from the official docs <https://docs.royalapps.com/r2023/scripting/rjson/>
//!   (pages "The data format", "Building folder hierarchies", "JSON Schema"):
//!   the root is an object with `Objects` (and an optional `Name`); every
//!   object needs `Type` and `Name`; property names are not case-sensitive;
//!   `Type` is one of `Folder`, `DynamicFolder`, `Credential`,
//!   `DynamicCredential`, `ToDo`, `Information`, `CommandTask`,
//!   `KeySequenceTask`, `SecureGateway`, `RoyalServer`,
//!   `RemoteDesktopGateway`, `RemoteDesktopConnection`, `TerminalConnection`,
//!   `WebConnection`, `VNCConnection`, `FileTransferConnection`,
//!   `TeamViewerConnection`, `ExternalApplicationConnection`, … ;
//!   `ComputerName` (alias `URL`), `Port` (integer), `Username`, `Password`
//!   (plain text), `KeyFilePath`, `KeyFilePassphrase`, `CredentialID`,
//!   `CredentialName`, `CredentialsFromParent`, `ID` (GUID or any string,
//!   referenced by other objects), `Path` (`/` or `\`, leading slash
//!   ignored, wins over nesting), `TerminalConnectionType` (`SSH`, `Telnet`,
//!   `SerialPort`, `CustomTerminal`), `SerialPortName`, `BaudRate`,
//!   `DataBits`, `Parity` (`None`, `Odd`, `Even`, `Mark`, `Space`),
//!   `StopBits` (`None`, `One`, `Two`, `OnePointFive`), `ConsoleSession`,
//!   `RemoteDesktopGatewayComputerName`, `RemoteDesktopGatewayUsage`,
//!   `SecureGatewayID`, `SecureGatewayFromParent`, `SecureGatewayUsage`
//!   (`Never`, `Always` (default), `OnDemand`), `FileTransferConnectionType`
//!   (`FTP`, …, `SFTP`, `SCP`), `Description`, `Notes`, `Favorite`.
//!   RoyalJSON is import-only in Royal TS: nothing exports it.
//! * Object model, from the official docs (source
//!   <https://github.com/royalapplications/docs>, `src/r2023/scripting/objects/`):
//!   `RoyalSSHConnection` (`URI`, `Port`, `ConnectionType` "like ssh;SSH or
//!   telnet;Telnet", `PortName`, `BaudRate`, `DataBits`, `Parity` 0–4,
//!   `StopBits` 0–3, `SSHAuthAgent`, `SSHAllowAgentForwarding`,
//!   `SSHEnableCompression`), `RoyalRDSConnection` (`URI`, `RDPPort`,
//!   `ConnectToAdministerOrConsole`, `DesktopWidth`, `DesktopHeight`,
//!   `ColorDepth`, `GatewayHostName`, `GatewayUsageMethod` 0 never,
//!   `RedirectClipboard`, `RedirectDrives`, `AudioRedirectionMode` 0 = bring
//!   to this computer), `RoyalVNCConnection` (`URI`, `Port`, `ViewOnly`,
//!   `SharedConnection`, `SSHTunnelEnabled`, `SSHTunnelHost`),
//!   `RoyalWebConnection` (`URI`), `RoyalCredential` (`UserName`,
//!   `Password`, `PrivateKeyPath`, `Passphrase`), `RoyalSecureGateway`
//!   (`SecureGatewayHost`, `SecureGatewayPort`, `SecureGatewayUsername`,
//!   `SecureGatewayPassword`, `SecureGatewayCredentialID/Name`), and on
//!   every connection/folder: `CredentialMode` (0 none, 1 from the parent
//!   folder, 2 username and password given, 3 an existing credential by id,
//!   4 a credential by name), `CredentialFromParent`, `CredentialUsername`,
//!   `CredentialPassword`, `CredentialId`, `CredentialName`,
//!   `CredentialKeyFile`, `CredentialPassphrase`, `SecureGatewayUsageMode`
//!   (0 never, 1 always, 2 on demand), `SecureGatewayID`,
//!   `SecureGatewayFromParent`, `Description`, `Notes` (HTML), `Favorite`.
//! * Document XML, from a real public Royal TS backup document
//!   (`.rtszbu`, saved 2022 by Royal TS for Windows, found on GitHub; not
//!   copied here): UTF-8 with BOM, CRLF, root `<RTSZDocument>`, a flat list
//!   of objects whose element name is the object type (`RoyalDocument`,
//!   `RoyalTrash`, `RoyalFolder`, `RoyalRDSConnection`), every property a
//!   child element with text (`True`/`False` booleans, GUIDs), objects
//!   linked to their folder by `ParentID`; top-level folders have the
//!   `RoyalDocument` ID as parent; `CredentialPassword` is a 108-character
//!   base64 blob even though the document has no `PasswordHash` (no document
//!   password).
//!
//! Inferred (from other open-source importers, not checked on real files):
//!
//! * A `.rtsz` may also be a ZIP archive holding the XML (mRemoteNG #3590,
//!   RustConn, MorphGate), possibly gzip (MorphGate). Both are unpacked.
//! * `RoyalTrash` children are deleted objects (mRemoteNG #3590; the sample
//!   has a trash folder).
//! * `ConnectionType` identifiers other than `ssh`/`telnet`: a value
//!   starting with `serial` is taken as a serial port (RustConn's test uses
//!   `serial;Serial Port`). mRemoteNG's `IsTelnetConnection=True` is also
//!   honoured.
//! * Royal TS writes passwords encrypted even without a document password
//!   (RustConn, mRemoteNG; consistent with the sample). facterm cannot read
//!   them: they are reported as encrypted.
//! * A document saved with "Encrypt complete file" is neither XML nor ZIP;
//!   it is refused with an explanation.
//!
//! Not supported: the CSV export (its columns depend on the object type the
//! user picks and are not documented), `.rdfe` dynamic folder exports.

use super::framework::{
    Candidate, Confidence, ImportFile, Issue, Parsed, SecretState, SessionImporter,
};
use crate::library::normalize_folder;
use crate::profile::{
    Parity, RdpProfile, SerialProfile, SessionKind, SessionProfile, SshAuth, SshProfile,
    TelnetProfile, VncProfile, WebProfile,
};
use crate::secrets::Secret;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::Read;

pub struct RoyalTsImporter;

const ZERO_GUID: &str = "00000000-0000-0000-0000-000000000000";
/// Unpacked size limit (a ZIP or gzip bomb stops here).
const MAX_UNPACKED: u64 = 64 * 1024 * 1024;
const MAX_DEPTH: usize = 64;

impl SessionImporter for RoyalTsImporter {
    fn id(&self) -> &'static str {
        "royalts"
    }
    fn name(&self) -> &'static str {
        "Royal TS / Royal TSX"
    }
    fn extensions(&self) -> &'static [&'static str] {
        &["rtsz", "rtsx", "rjson", "json"]
    }
    fn hint(&self) -> &'static str {
        "Choose the Royal TS document (.rtsz) or a RoyalJSON file (.rjson). \
         Documents saved with “Encrypt complete file” must be saved without it first."
    }
    fn detect(&self, file: &ImportFile) -> Confidence {
        let ext = file.extension();
        match load(file) {
            Ok(Source::Xml(t)) if t.contains("<RTSZDocument") => Confidence::Yes,
            Ok(Source::Json(v)) if prop(&v, "Objects").is_some_and(|o| o.is_array()) => {
                Confidence::Yes
            }
            _ if matches!(ext.as_str(), "rtsz" | "rtsx" | "rjson") => Confidence::Maybe,
            _ => Confidence::No,
        }
    }
    fn parse(&self, files: &[ImportFile]) -> Parsed {
        let mut p = Parsed {
            importer: "royalts",
            ..Parsed::default()
        };
        let mut seen = BTreeSet::new();
        for f in files {
            let fname = f.file_name().to_string();
            let nodes = match load(f) {
                Ok(Source::Xml(text)) => match parse_xml(&text) {
                    Ok(root) if root.tag == "RTSZDocument" => xml_nodes(root),
                    Ok(root) => {
                        p.issues.push(Issue::error(
                            None,
                            format!(
                                "{fname}: not a Royal TS document (the XML root is <{}>).",
                                root.tag
                            ),
                        ));
                        continue;
                    }
                    Err(e) => {
                        p.issues.push(Issue::error(
                            None,
                            format!("{fname}: the XML is damaged or truncated ({e}). Nothing was imported from it."),
                        ));
                        continue;
                    }
                },
                Ok(Source::Json(v)) => match json_nodes(&v, &mut p.issues, &fname) {
                    Some(n) => n,
                    None => continue,
                },
                Err(e) => {
                    p.issues.push(Issue::error(None, format!("{fname}: {e}")));
                    continue;
                }
            };
            let mut b = Builder::new(nodes, fname, &mut seen);
            b.run();
            p.candidates.extend(b.cands);
            p.candidates.extend(b.gateways.into_values().flatten());
            p.issues.extend(b.issues);
        }
        if p.candidates
            .iter()
            .any(|c| c.secrets.iter().any(|(_, s)| *s == SecretState::Encrypted))
        {
            p.issues.push(Issue::info(
                None,
                "Royal TS keeps the passwords of a document encrypted; facterm cannot read them. They must be typed again.",
            ));
        }
        p
    }
}

// ---------------------------------------------------------------- loading

enum Source {
    Xml(String),
    Json(serde_json::Value),
}

fn load(f: &ImportFile) -> Result<Source, String> {
    let bytes = unpack(&f.bytes)?;
    let (text, _) = ImportFile::new(f.path.clone(), bytes).text();
    let t = text.trim_start_matches('\u{feff}').trim_start();
    if t.starts_with('<') {
        Ok(Source::Xml(t.to_string()))
    } else if t.starts_with('{') || t.starts_with('[') {
        serde_json::from_str(t).map(Source::Json).map_err(|e| {
            format!("the RoyalJSON is damaged or truncated ({e}). Nothing was imported from it.")
        })
    } else {
        Err("not a Royal TS document or RoyalJSON file. If the document was saved with “Encrypt complete file”, open it in Royal TS, turn that option off in the document's security settings, save, and import it again.".into())
    }
}

/// The document bytes: as they are, or out of a ZIP or gzip wrapper.
pub fn unpack(b: &[u8]) -> Result<Vec<u8>, String> {
    if b.starts_with(b"PK\x03\x04") {
        return unzip(b);
    }
    if b.starts_with(&[0x1f, 0x8b]) {
        let mut out = Vec::new();
        flate2::read::GzDecoder::new(b)
            .take(MAX_UNPACKED)
            .read_to_end(&mut out)
            .map_err(|e| format!("the compressed document cannot be read ({e})."))?;
        return Ok(out);
    }
    Ok(b.to_vec())
}

fn u16_at(b: &[u8], i: usize) -> Option<usize> {
    let s = b.get(i..i.checked_add(2)?)?;
    Some(usize::from(u16::from_le_bytes([s[0], s[1]])))
}
fn u32_at(b: &[u8], i: usize) -> Option<usize> {
    let s = b.get(i..i.checked_add(4)?)?;
    usize::try_from(u32::from_le_bytes([s[0], s[1], s[2], s[3]])).ok()
}

/// Minimal ZIP reader: the central directory, stored or deflated entries.
/// Takes the XML-looking entry (`.rtsz`, `.rtsx`, `.xml`), else the largest.
fn unzip(b: &[u8]) -> Result<Vec<u8>, String> {
    let bad = || "the compressed document is damaged.".to_string();
    let start = b.len().saturating_sub(65_557);
    let eocd = (start..b.len().saturating_sub(21))
        .rev()
        .find(|&i| b.get(i..i + 4) == Some(b"PK\x05\x06"))
        .ok_or_else(bad)?;
    let count = u16_at(b, eocd + 10).ok_or_else(bad)?;
    let mut pos = u32_at(b, eocd + 16).ok_or_else(bad)?;
    struct Entry {
        name: String,
        method: usize,
        flags: usize,
        csize: usize,
        usize_: usize,
        local: usize,
    }
    let mut entries = Vec::new();
    for _ in 0..count {
        if b.get(pos..pos + 4) != Some(b"PK\x01\x02") {
            return Err(bad());
        }
        let flags = u16_at(b, pos + 8).ok_or_else(bad)?;
        let method = u16_at(b, pos + 10).ok_or_else(bad)?;
        let csize = u32_at(b, pos + 20).ok_or_else(bad)?;
        let usize_ = u32_at(b, pos + 24).ok_or_else(bad)?;
        let nlen = u16_at(b, pos + 28).ok_or_else(bad)?;
        let elen = u16_at(b, pos + 30).ok_or_else(bad)?;
        let clen = u16_at(b, pos + 32).ok_or_else(bad)?;
        let local = u32_at(b, pos + 42).ok_or_else(bad)?;
        let name = b.get(pos + 46..pos + 46 + nlen).ok_or_else(bad)?;
        entries.push(Entry {
            name: String::from_utf8_lossy(name).into_owned(),
            method,
            flags,
            csize,
            usize_,
            local,
        });
        pos = pos + 46 + nlen + elen + clen;
    }
    let files: Vec<&Entry> = entries.iter().filter(|e| !e.name.ends_with('/')).collect();
    let pick = files
        .iter()
        .find(|e| {
            let n = e.name.to_ascii_lowercase();
            n.ends_with(".rtsz") || n.ends_with(".rtsx") || n.ends_with(".xml")
        })
        .or_else(|| files.iter().max_by_key(|e| e.usize_))
        .ok_or_else(|| "the compressed document is empty.".to_string())?;
    if pick.flags & 1 != 0 {
        return Err("the compressed document is password-protected.".into());
    }
    if b.get(pick.local..pick.local + 4) != Some(b"PK\x03\x04") {
        return Err(bad());
    }
    let nlen = u16_at(b, pick.local + 26).ok_or_else(bad)?;
    let elen = u16_at(b, pick.local + 28).ok_or_else(bad)?;
    let data_start = pick.local + 30 + nlen + elen;
    let data = b
        .get(data_start..data_start.saturating_add(pick.csize))
        .ok_or_else(bad)?;
    match pick.method {
        0 => Ok(data.to_vec()),
        8 => {
            let mut out = Vec::new();
            flate2::read::DeflateDecoder::new(data)
                .take(MAX_UNPACKED)
                .read_to_end(&mut out)
                .map_err(|_| bad())?;
            Ok(out)
        }
        m => Err(format!(
            "the compressed document uses an unknown method ({m})."
        )),
    }
}

// ---------------------------------------------------------------- XML

/// An XML element: its own text and child elements.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct El {
    pub tag: String,
    pub text: String,
    pub kids: Vec<El>,
}

impl El {
    fn has_id(&self) -> bool {
        self.kids.iter().any(|k| k.tag == "ID")
    }
}

/// Parses a whole XML document into a tree.
pub fn parse_xml(text: &str) -> Result<El, String> {
    use quick_xml::events::Event;
    let mut r = quick_xml::Reader::from_str(text);
    let mut stack: Vec<El> = Vec::new();
    let mut root: Option<El> = None;
    let tag = |n: &[u8]| String::from_utf8_lossy(n).into_owned();
    loop {
        let ev = r.read_event().map_err(|e| e.to_string())?;
        match ev {
            Event::Start(e) => {
                if stack.len() >= MAX_DEPTH {
                    return Err("too deeply nested".into());
                }
                stack.push(El {
                    tag: tag(e.local_name().as_ref()),
                    ..El::default()
                });
            }
            Event::Empty(e) => {
                let el = El {
                    tag: tag(e.local_name().as_ref()),
                    ..El::default()
                };
                match stack.last_mut() {
                    Some(p) => p.kids.push(el),
                    None => root = Some(el),
                }
            }
            Event::End(_) => {
                let el = stack.pop().ok_or("unexpected end tag")?;
                match stack.last_mut() {
                    Some(p) => p.kids.push(el),
                    None => root = Some(el),
                }
            }
            Event::Text(t) => {
                if let Some(p) = stack.last_mut() {
                    p.text.push_str(&t.decode().map_err(|e| e.to_string())?);
                }
            }
            Event::CData(t) => {
                if let Some(p) = stack.last_mut() {
                    p.text.push_str(&t.decode().map_err(|e| e.to_string())?);
                }
            }
            Event::GeneralRef(g) => {
                let s = match g.resolve_char_ref().map_err(|e| e.to_string())? {
                    Some(c) => c.to_string(),
                    None => match g.decode().map_err(|e| e.to_string())?.as_ref() {
                        "lt" => "<".into(),
                        "gt" => ">".into(),
                        "amp" => "&".into(),
                        "quot" => "\"".into(),
                        "apos" => "'".into(),
                        other => format!("&{other};"),
                    },
                };
                if let Some(p) = stack.last_mut() {
                    p.text.push_str(&s);
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if !stack.is_empty() {
        return Err("the document ends too early".into());
    }
    root.ok_or_else(|| "no root element".into())
}

// ---------------------------------------------------------------- common model

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fmt {
    Xml,
    Json,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Kind {
    Document,
    Trash,
    Folder,
    Credential,
    Gateway,
    Terminal,
    Rdp,
    Vnc,
    Web,
    FileTransfer,
    /// A connection type facterm cannot open (label).
    OtherConnection(String),
    /// Not a session (task, to-do…): counted and skipped.
    Skip(String),
}

/// One source object, whatever the format. Field names are matched without
/// case (RoyalJSON is case-insensitive; the XML is consistent anyway).
struct Node {
    fmt: Fmt,
    kind: Kind,
    id: String,
    parent: Option<String>,
    fields: Vec<(String, String)>,
}

impl Node {
    fn get(&self, names: &[&str]) -> Option<&str> {
        names.iter().find_map(|n| {
            self.fields
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(n))
                .map(|(_, v)| v.as_str())
                .filter(|v| !v.trim().is_empty())
        })
    }
    fn s(&self, names: &[&str]) -> String {
        self.get(names).unwrap_or("").trim().to_string()
    }
    fn flag(&self, names: &[&str]) -> Option<bool> {
        self.get(names)
            .map(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "true" | "1" | "yes"))
    }
    fn int(&self, names: &[&str]) -> Option<i64> {
        self.get(names)?.trim().parse().ok()
    }
    fn name(&self) -> String {
        self.s(&["Name"])
    }
}

fn xml_kind(tag: &str) -> Kind {
    match tag {
        "RoyalDocument" => Kind::Document,
        "RoyalTrash" => Kind::Trash,
        "RoyalFolder" => Kind::Folder,
        "RoyalCredential" => Kind::Credential,
        "RoyalSecureGateway" => Kind::Gateway,
        "RoyalSSHConnection" => Kind::Terminal,
        "RoyalRDSConnection" | "RoyalTerminalServicesConnection" => Kind::Rdp,
        "RoyalVNCConnection" => Kind::Vnc,
        "RoyalWebConnection" => Kind::Web,
        "RoyalFileTransferConnection" => Kind::FileTransfer,
        t if t.ends_with("Connection") => Kind::OtherConnection(
            t.trim_start_matches("Royal")
                .trim_end_matches("Connection")
                .to_string(),
        ),
        t => Kind::Skip(t.to_string()),
    }
}

/// Flattens `<RTSZDocument>`. Objects nested in another object's element
/// (seen in some writers) get that object as parent.
fn xml_nodes(root: El) -> Vec<Node> {
    fn walk(el: El, parent: Option<String>, out: &mut Vec<Node>, depth: usize) {
        let mut fields = Vec::new();
        let mut nested = Vec::new();
        for k in el.kids {
            if k.tag.starts_with("Royal") && k.has_id() {
                nested.push(k);
            } else {
                fields.push((k.tag, k.text));
            }
        }
        let mut node = Node {
            fmt: Fmt::Xml,
            kind: xml_kind(&el.tag),
            id: String::new(),
            parent: None,
            fields,
        };
        node.id = node.s(&["ID"]);
        node.parent = node
            .get(&["ParentID"])
            .map(|s| s.trim().to_string())
            .or(parent);
        let id = node.id.clone();
        out.push(node);
        if depth < MAX_DEPTH {
            for k in nested {
                walk(k, Some(id.clone()), out, depth + 1);
            }
        }
    }
    let mut out = Vec::new();
    for el in root.kids {
        walk(el, None, &mut out, 0);
    }
    out
}

/// Case-insensitive property of a JSON object.
fn prop<'a>(v: &'a serde_json::Value, name: &str) -> Option<&'a serde_json::Value> {
    v.as_object()?
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v)
}

fn json_kind(t: &str) -> Kind {
    match t.to_ascii_lowercase().as_str() {
        "folder" => Kind::Folder,
        "credential" => Kind::Credential,
        "securegateway" => Kind::Gateway,
        "terminalconnection" => Kind::Terminal,
        "remotedesktopconnection" => Kind::Rdp,
        "vncconnection" => Kind::Vnc,
        "webconnection" => Kind::Web,
        "filetransferconnection" => Kind::FileTransfer,
        l if l.ends_with("connection") => Kind::OtherConnection(
            t.get(..t.len() - "connection".len())
                .unwrap_or(t)
                .to_string(),
        ),
        _ => Kind::Skip(t.to_string()),
    }
}

fn json_nodes(v: &serde_json::Value, issues: &mut Vec<Issue>, fname: &str) -> Option<Vec<Node>> {
    let objects = match v {
        serde_json::Value::Array(a) => {
            issues.push(Issue::warning(
                None,
                format!("{fname}: the RoyalJSON root should be an object with “Objects”; the list was read anyway."),
            ));
            a.as_slice()
        }
        _ => match prop(v, "Objects").and_then(|o| o.as_array()) {
            Some(a) => a.as_slice(),
            None => {
                issues.push(Issue::error(
                    None,
                    format!("{fname}: no “Objects” list; this is not a RoyalJSON file."),
                ));
                return None;
            }
        },
    };
    fn walk(
        objs: &[serde_json::Value],
        parent: Option<&str>,
        out: &mut Vec<Node>,
        counter: &mut usize,
        depth: usize,
    ) {
        for o in objs {
            if !o.is_object() {
                continue;
            }
            *counter += 1;
            let ty = prop(o, "Type").and_then(|t| t.as_str()).unwrap_or("");
            let mut fields = Vec::new();
            let mut children = None;
            if let Some(m) = o.as_object() {
                for (k, v) in m {
                    if k.eq_ignore_ascii_case("Objects") {
                        children = v.as_array();
                        continue;
                    }
                    let s = match v {
                        serde_json::Value::String(s) => s.clone(),
                        serde_json::Value::Bool(b) => b.to_string(),
                        serde_json::Value::Number(n) => n.to_string(),
                        serde_json::Value::Null => continue,
                        other => other.to_string(),
                    };
                    fields.push((k.clone(), s));
                }
            }
            let mut node = Node {
                fmt: Fmt::Json,
                kind: if ty.is_empty() {
                    Kind::Skip("(no Type)".into())
                } else {
                    json_kind(ty)
                },
                id: String::new(),
                parent: parent.map(str::to_string),
                fields,
            };
            node.id = node
                .get(&["ID"])
                .map(|s| s.trim().to_string())
                .unwrap_or_else(|| format!("#{counter}"));
            let id = node.id.clone();
            out.push(node);
            if let Some(c) = children
                && depth < MAX_DEPTH
            {
                walk(c, Some(&id), out, counter, depth + 1);
            }
        }
    }
    let mut out = Vec::new();
    let mut counter = 0;
    walk(objects, None, &mut out, &mut counter, 0);
    Some(out)
}

// ---------------------------------------------------------------- building

#[derive(Debug, Default, Clone)]
struct Cred {
    user: String,
    password: Option<SecretState>,
    key_path: Option<String>,
    passphrase: Option<SecretState>,
}

/// Field names never reported (bookkeeping, window geometry, defaults).
fn ignored_field(k: &str) -> bool {
    let k = k.to_ascii_lowercase();
    [
        "id",
        "parentid",
        "positionnr",
        "created",
        "createdby",
        "modified",
        "modifiedby",
        "isexpanded",
        "type",
        "credentialautologon",
        "credentialkeymode",
        "displaymode",
    ]
    .contains(&k.as_str())
        || k.starts_with("customimage")
        || k.starts_with("external")
}

fn secret_field(k: &str) -> bool {
    let l = k.to_ascii_lowercase();
    if [
        "password",
        "passphrase",
        "secret",
        "keycontent",
        "pin",
        "totp",
        "hash",
    ]
    .iter()
    .any(|w| l.contains(w))
    {
        return true;
    }
    // CustomField11–20 are the protected custom fields.
    l.strip_prefix("customfield")
        .and_then(|n| n.parse::<u32>().ok())
        .is_some_and(|n| (11..=20).contains(&n))
}

fn default_value(v: &str) -> bool {
    let v = v.trim();
    v.is_empty()
        || v.eq_ignore_ascii_case("false")
        || v == "0"
        || v == "-1"
        || v.eq_ignore_ascii_case(ZERO_GUID)
}

/// Text of HTML notes.
fn strip_html(s: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for c in s.chars() {
        match c {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                out.push(' ');
            }
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// `scheme://host:port/path` → host, port.
fn host_port(uri: &str) -> (String, Option<u16>) {
    let s = uri.trim();
    let s = s.split_once("://").map_or(s, |(_, r)| r);
    let s = s.split('/').next().unwrap_or("");
    let s = s.rsplit_once('@').map_or(s, |(_, h)| h);
    if let Some(rest) = s.strip_prefix('[')
        && let Some((h, tail)) = rest.split_once(']')
    {
        return (
            h.to_string(),
            tail.strip_prefix(':').and_then(|p| p.parse().ok()),
        );
    }
    match s.split_once(':') {
        Some((h, p)) if !p.contains(':') => match p.parse() {
            Ok(p) => (h.to_string(), Some(p)),
            Err(_) => (s.to_string(), None),
        },
        _ => (s.to_string(), None),
    }
}

struct Builder<'a> {
    nodes: Vec<Node>,
    by_id: HashMap<String, usize>,
    fname: String,
    seen: &'a mut BTreeSet<String>,
    cands: Vec<Candidate>,
    /// Gateway node id → helper candidate (None when unusable).
    gateways: BTreeMap<String, Option<Candidate>>,
    issues: Vec<Issue>,
    skipped: BTreeMap<String, usize>,
}

impl<'a> Builder<'a> {
    fn new(nodes: Vec<Node>, fname: String, seen: &'a mut BTreeSet<String>) -> Builder<'a> {
        let mut by_id = HashMap::new();
        for (i, n) in nodes.iter().enumerate() {
            if !n.id.is_empty() {
                by_id.entry(n.id.to_ascii_lowercase()).or_insert(i);
            }
        }
        Builder {
            nodes,
            by_id,
            fname,
            seen,
            cands: Vec::new(),
            gateways: BTreeMap::new(),
            issues: Vec::new(),
            skipped: BTreeMap::new(),
        }
    }

    fn node(&self, id: &str) -> Option<&Node> {
        self.by_id
            .get(&id.trim().to_ascii_lowercase())
            .and_then(|&i| self.nodes.get(i))
    }

    fn parent_of(&self, n: &Node) -> Option<&Node> {
        n.parent.as_deref().and_then(|p| self.node(p))
    }

    /// Folder path, or `None` when the object is in the trash.
    fn folder(&self, n: &Node) -> Option<String> {
        let mut parts = Vec::new();
        let mut cur = self.parent_of(n);
        if n.fmt == Fmt::Json
            && let Some(p) = n.get(&["Path"])
        {
            return Some(normalize_folder(&p.replace('\\', "/")));
        }
        for _ in 0..MAX_DEPTH {
            let Some(p) = cur else { break };
            match p.kind {
                Kind::Trash => return None,
                Kind::Document => break,
                _ => {
                    parts.push(p.name().replace('/', "-"));
                    if p.fmt == Fmt::Json
                        && let Some(path) = p.get(&["Path"])
                    {
                        parts.push(path.replace('\\', "/"));
                        break;
                    }
                }
            }
            cur = self.parent_of(p);
        }
        parts.reverse();
        Some(normalize_folder(&parts.join("/")))
    }

    fn secret_state(&self, n: &Node, v: Option<&str>) -> Option<SecretState> {
        let v = v?;
        Some(match n.fmt {
            Fmt::Json => SecretState::Available(v.to_string()),
            Fmt::Xml => SecretState::Encrypted,
        })
    }

    fn credential_object(&self, c: &Node) -> Cred {
        Cred {
            user: c.s(&["UserName", "Username"]),
            password: self.secret_state(c, c.get(&["Password"])),
            key_path: c
                .get(&["PrivateKeyPath", "KeyFilePath"])
                .map(str::to_string),
            passphrase: self.secret_state(c, c.get(&["Passphrase", "KeyFilePassphrase"])),
        }
    }

    fn find_credential(&self, id: Option<&str>, name: Option<&str>) -> Option<&Node> {
        if let Some(id) = id.filter(|i| !i.eq_ignore_ascii_case(ZERO_GUID))
            && let Some(n) = self.node(id).filter(|n| n.kind == Kind::Credential)
        {
            return Some(n);
        }
        let name = name?;
        self.nodes
            .iter()
            .find(|n| n.kind == Kind::Credential && n.name() == name)
    }

    /// The credentials an object uses; `Err` names a credential missing
    /// from the file.
    fn cred(&self, n: &Node, depth: usize) -> Result<Cred, String> {
        if depth > MAX_DEPTH {
            return Ok(Cred::default());
        }
        let from_parent = n
            .flag(&["CredentialFromParent", "CredentialsFromParent"])
            .unwrap_or(false);
        let id = n.get(&["CredentialId"]);
        let name = n.get(&["CredentialName"]);
        let mode = match n.fmt {
            Fmt::Xml => n.int(&["CredentialMode"]),
            Fmt::Json => None,
        };
        let mode = if from_parent {
            1
        } else {
            match mode {
                Some(m) => m,
                None if n.get(&["CredentialUsername", "Username"]).is_some()
                    || n.get(&["CredentialPassword", "Password"]).is_some()
                    || n.get(&["CredentialKeyFile", "KeyFilePath"]).is_some() =>
                {
                    2
                }
                None if id.is_some_and(|i| !i.eq_ignore_ascii_case(ZERO_GUID)) => 3,
                None if name.is_some() => 4,
                None => 0,
            }
        };
        match mode {
            1 => match self.parent_of(n) {
                Some(p) => self.cred(p, depth + 1),
                None => Ok(Cred::default()),
            },
            2 => Ok(Cred {
                user: n.s(&["CredentialUsername", "Username"]),
                password: self.secret_state(n, n.get(&["CredentialPassword", "Password"])),
                key_path: n
                    .get(&["CredentialKeyFile", "KeyFilePath"])
                    .map(str::to_string),
                passphrase: self
                    .secret_state(n, n.get(&["CredentialPassphrase", "KeyFilePassphrase"])),
            }),
            3 | 4 => match self.find_credential(id, name) {
                Some(c) => Ok(self.credential_object(c)),
                None => Err(name.or(id).unwrap_or("?").to_string()),
            },
            _ => Ok(Cred::default()),
        }
    }

    /// The secure gateway node id an object uses, if any.
    fn gateway_id(&self, n: &Node, depth: usize) -> Option<String> {
        if depth > MAX_DEPTH {
            return None;
        }
        if n.flag(&["SecureGatewayFromParent"]).unwrap_or(false) {
            return self
                .parent_of(n)
                .and_then(|p| self.gateway_id(p, depth + 1));
        }
        let used = match n.fmt {
            Fmt::Xml => n.int(&["SecureGatewayUsageMode"]).unwrap_or(0) != 0,
            Fmt::Json => !n.s(&["SecureGatewayUsage"]).eq_ignore_ascii_case("never"),
        };
        let id = n.get(&["SecureGatewayID"])?;
        (used && !id.eq_ignore_ascii_case(ZERO_GUID)).then(|| id.trim().to_string())
    }

    /// Creates the helper SSH session for a gateway; returns its key.
    fn gateway(&mut self, id: &str, folder: &str) -> Option<String> {
        let key = format!("gateway:{id}");
        if let Some(c) = self.gateways.get(id) {
            return c.as_ref().map(|_| key);
        }
        let made = self.node(id).filter(|g| g.kind == Kind::Gateway).map(|g| {
            let (host, uri_port) =
                host_port(&g.s(&["SecureGatewayHost", "ComputerName", "URL", "URI"]));
            let port = g
                .int(&["SecureGatewayPort", "Port"])
                .and_then(|p| u16::try_from(p).ok())
                .filter(|p| *p > 0)
                .or(uri_port)
                .unwrap_or(22);
            let mut user = g.s(&["SecureGatewayUsername", "Username", "UserName"]);
            let mut password = self.secret_state(g, g.get(&["SecureGatewayPassword", "Password"]));
            if user.is_empty()
                && let Some(c) = self.find_credential(
                    g.get(&["SecureGatewayCredentialID", "CredentialID"]),
                    g.get(&["SecureGatewayCredentialName", "CredentialName"]),
                )
            {
                let c = self.credential_object(c);
                user = c.user;
                password = password.or(c.password);
            }
            let name = match g.name() {
                n if n.is_empty() => format!("{host} (secure gateway)"),
                n => n,
            };
            let mut c = Candidate::new(
                key.clone(),
                SessionProfile {
                    name,
                    folder: folder.to_string(),
                    kind: SessionKind::Ssh(SshProfile {
                        host,
                        port,
                        username: user,
                        ..SshProfile::default()
                    }),
                    origin: Some(format!("royalts:{}", self.fname)),
                    ..SessionProfile::default()
                },
            );
            c.secrets
                .push((Secret::Password, password.unwrap_or(SecretState::Prompt)));
            c.helper = true;
            c
        });
        let ok = made.is_some();
        self.gateways.insert(id.to_string(), made);
        ok.then_some(key)
    }

    fn unique_key(&mut self, id: &str) -> String {
        let base = if id.is_empty() { "object" } else { id };
        let mut k = base.to_string();
        let mut n = 2;
        while self.seen.contains(&k) {
            k = format!("{base}#{n}");
            n += 1;
        }
        self.seen.insert(k.clone());
        k
    }

    fn run(&mut self) {
        for i in 0..self.nodes.len() {
            self.object(i);
        }
        if !self.skipped.is_empty() {
            let list: Vec<String> = self
                .skipped
                .iter()
                .map(|(t, n)| format!("{t} ({n})"))
                .collect();
            self.issues.push(Issue::info(
                None,
                format!(
                    "{}: objects that are not sessions were not imported: {}.",
                    self.fname,
                    list.join(", ")
                ),
            ));
        }
    }

    fn object(&mut self, i: usize) {
        let Some(n) = self.nodes.get(i) else { return };
        let kind = n.kind.clone();
        match &kind {
            Kind::Document | Kind::Trash | Kind::Folder | Kind::Credential | Kind::Gateway => {
                return;
            }
            Kind::Skip(t) => {
                *self.skipped.entry(t.clone()).or_default() += 1;
                return;
            }
            _ => {}
        }
        let Some(folder) = self.folder(n) else {
            return; // deleted (in the trash)
        };
        let n = &self.nodes[i];
        let key_src = n.id.clone();
        let mut used: BTreeSet<String> = [
            "Name",
            "URI",
            "ComputerName",
            "URL",
            "Port",
            "RDPPort",
            "Description",
            "Notes",
            "Favorite",
            "Path",
            "ConnectionType",
            "TerminalConnectionType",
            "FileTransferConnectionType",
        ]
        .iter()
        .map(|s| s.to_ascii_lowercase())
        .collect();
        for k in [
            "CredentialMode",
            "CredentialFromParent",
            "CredentialsFromParent",
            "CredentialUsername",
            "Username",
            "CredentialPassword",
            "Password",
            "CredentialId",
            "CredentialName",
            "CredentialKeyFile",
            "KeyFilePath",
            "CredentialPassphrase",
            "KeyFilePassphrase",
            "SecureGatewayID",
            "SecureGatewayUsageMode",
            "SecureGatewayUsage",
            "SecureGatewayFromParent",
        ] {
            used.insert(k.to_ascii_lowercase());
        }
        let mut notes_issues: Vec<(bool, String)> = Vec::new();
        let cred = match self.cred(n, 0) {
            Ok(c) => c,
            Err(missing) => {
                notes_issues.push((
                    true,
                    format!("It uses the credential “{missing}”, which is not in this file; the username is missing."),
                ));
                Cred::default()
            }
        };
        let uri = n.s(&["URI", "ComputerName", "URL"]);
        let (host, uri_port) = host_port(&uri);
        let port_field = match (n.fmt, &kind) {
            (Fmt::Xml, Kind::Rdp) => n.int(&["RDPPort"]),
            _ => n.int(&["Port"]),
        }
        .and_then(|p| u16::try_from(p).ok())
        .filter(|p| *p > 0);
        let port = |default: u16| port_field.or(uri_port).unwrap_or(default);
        let gw = self.gateway_id(n, 0);
        let mut secrets: Vec<(Secret, SecretState)> = Vec::new();
        let mut name = n.name();
        if name.is_empty() {
            name = host.clone();
        }

        let mut use_fields = |names: &[&str]| {
            for f in names {
                used.insert(f.to_ascii_lowercase());
            }
        };

        let mut tunnel_for: Option<&'static str> = None;
        let profile_kind = match &kind {
            Kind::Terminal => {
                let ct = match n.fmt {
                    Fmt::Xml => n
                        .s(&["ConnectionType"])
                        .split(';')
                        .next()
                        .unwrap_or("")
                        .trim()
                        .to_ascii_lowercase(),
                    Fmt::Json => n.s(&["TerminalConnectionType"]).to_ascii_lowercase(),
                };
                let telnet_flag = n.flag(&["IsTelnetConnection"]).unwrap_or(false);
                use_fields(&["IsTelnetConnection"]);
                if ct == "telnet" || telnet_flag {
                    SessionKind::Telnet(TelnetProfile {
                        host: host.clone(),
                        port: port(23),
                        ..TelnetProfile::default()
                    })
                } else if ct.starts_with("serial") {
                    use_fields(&[
                        "PortName",
                        "SerialPortName",
                        "BaudRate",
                        "DataBits",
                        "Parity",
                        "StopBits",
                    ]);
                    let parity = match n.s(&["Parity"]).to_ascii_lowercase().as_str() {
                        "1" | "odd" => Parity::Odd,
                        "2" | "even" => Parity::Even,
                        "3" | "mark" => Parity::Mark,
                        "4" | "space" => Parity::Space,
                        _ => Parity::None,
                    };
                    let stop = match n.s(&["StopBits"]).to_ascii_lowercase().as_str() {
                        "2" | "two" => 2,
                        "3" | "onepointfive" => {
                            notes_issues.push((
                                false,
                                "1.5 stop bits are not supported; 2 were used.".into(),
                            ));
                            2
                        }
                        _ => 1,
                    };
                    let d = SerialProfile::default();
                    SessionKind::Serial(SerialProfile {
                        port: n
                            .get(&["PortName", "SerialPortName"])
                            .map(|s| s.trim().to_string()),
                        baud: n
                            .int(&["BaudRate"])
                            .and_then(|b| u32::try_from(b).ok())
                            .filter(|b| *b > 0)
                            .unwrap_or(d.baud),
                        data_bits: n
                            .int(&["DataBits"])
                            .and_then(|b| u8::try_from(b).ok())
                            .filter(|b| (5..=8).contains(b))
                            .unwrap_or(d.data_bits),
                        stop_bits: stop,
                        parity,
                        ..d
                    })
                } else if ct.is_empty() || ct == "ssh" {
                    use_fields(&[
                        "SSHAuthAgent",
                        "SSHAllowAgentForwarding",
                        "SSHEnableCompression",
                    ]);
                    let mut ssh = SshProfile {
                        host: host.clone(),
                        port: port(22),
                        username: cred.user.clone(),
                        agent_forwarding: n.flag(&["SSHAllowAgentForwarding"]).unwrap_or(false),
                        compression: n.flag(&["SSHEnableCompression"]).unwrap_or(false),
                        ..SshProfile::default()
                    };
                    if let Some(k) = &cred.key_path {
                        ssh.auth = SshAuth::Key;
                        ssh.key_path = Some(k.clone());
                        if let Some(p) = &cred.passphrase {
                            secrets.push((Secret::Passphrase, p.clone()));
                        }
                    } else if cred.password.is_none() && n.int(&["SSHAuthAgent"]).unwrap_or(0) != 0
                    {
                        ssh.auth = SshAuth::Agent;
                    }
                    tunnel_for = Some("ssh");
                    SessionKind::Ssh(ssh)
                } else {
                    let label = n.s(&["ConnectionType", "TerminalConnectionType"]);
                    let label = label.rsplit(';').next().unwrap_or(&label).to_string();
                    SessionKind::Unsupported {
                        kind_name: format!("Terminal ({label})"),
                        host: host.clone(),
                        port: port(0),
                        username: cred.user.clone(),
                    }
                }
            }
            Kind::Rdp => {
                use_fields(&[
                    "ConnectToAdministerOrConsole",
                    "ConsoleSession",
                    "DesktopWidth",
                    "DesktopHeight",
                    "ColorDepth",
                    "GatewayHostName",
                    "GatewayUsageMethod",
                    "RemoteDesktopGatewayComputerName",
                    "RemoteDesktopGatewayUsage",
                    "RedirectClipboard",
                    "RedirectDrives",
                    "AudioRedirectionMode",
                ]);
                let (domain, user) = match cred.user.split_once('\\') {
                    Some((d, u)) => (d.to_string(), u.to_string()),
                    None => (String::new(), cred.user.clone()),
                };
                let gateway = match n.fmt {
                    Fmt::Xml if n.int(&["GatewayUsageMethod"]).unwrap_or(0) != 0 => {
                        n.s(&["GatewayHostName"])
                    }
                    Fmt::Json
                        if !n
                            .s(&["RemoteDesktopGatewayUsage"])
                            .eq_ignore_ascii_case("never") =>
                    {
                        n.s(&["RemoteDesktopGatewayComputerName"])
                    }
                    _ => String::new(),
                };
                let size = |k| {
                    n.int(&[k])
                        .and_then(|v| u32::try_from(v).ok())
                        .filter(|v| *v > 0)
                };
                let d = RdpProfile::default();
                SessionKind::Rdp(RdpProfile {
                    host: host.clone(),
                    port: port(3389),
                    username: user,
                    domain,
                    width: size("DesktopWidth"),
                    height: size("DesktopHeight"),
                    color_depth: n
                        .int(&["ColorDepth"])
                        .filter(|c| [8, 15, 16, 24, 32].contains(c))
                        .and_then(|c| u8::try_from(c).ok()),
                    gateway,
                    admin: n
                        .flag(&["ConnectToAdministerOrConsole", "ConsoleSession"])
                        .unwrap_or(false),
                    clipboard: n.flag(&["RedirectClipboard"]).unwrap_or(d.clipboard),
                    drives: n.flag(&["RedirectDrives"]).unwrap_or(d.drives),
                    audio: n.int(&["AudioRedirectionMode"]).map_or(d.audio, |m| m == 0),
                    ..d
                })
            }
            Kind::Vnc => {
                use_fields(&[
                    "ViewOnly",
                    "SharedConnection",
                    "SSHTunnelEnabled",
                    "SSHTunnelHost",
                ]);
                tunnel_for = Some("vnc");
                SessionKind::Vnc(VncProfile {
                    host: host.clone(),
                    port: port(5900),
                    username: cred.user.clone(),
                    view_only: n.flag(&["ViewOnly"]).unwrap_or(false),
                    shared: n.flag(&["SharedConnection"]).unwrap_or(false),
                    ssh_tunnel: None,
                })
            }
            Kind::Web => {
                let mut url = uri.clone();
                if !url.is_empty() && !url.contains("://") {
                    url = format!("https://{url}");
                    notes_issues
                        .push((false, format!("The address had no scheme; {url} was used.")));
                }
                if name == host {
                    name = n.name();
                    if name.is_empty() {
                        name = url.clone();
                    }
                }
                SessionKind::Web(WebProfile { url })
            }
            Kind::FileTransfer => {
                let t = n.s(&["FileTransferConnectionType"]);
                if t.eq_ignore_ascii_case("sftp") {
                    notes_issues.push((
                        false,
                        "Royal TS SFTP connection: imported as an SSH session; use its file browser for transfers.".into(),
                    ));
                    tunnel_for = Some("ssh");
                    if cred.key_path.is_some()
                        && let Some(p) = &cred.passphrase
                    {
                        secrets.push((Secret::Passphrase, p.clone()));
                    }
                    SessionKind::Ssh(SshProfile {
                        host: host.clone(),
                        port: port(22),
                        username: cred.user.clone(),
                        auth: if cred.key_path.is_some() {
                            SshAuth::Key
                        } else {
                            SshAuth::Password
                        },
                        key_path: cred.key_path.clone(),
                        ..SshProfile::default()
                    })
                } else {
                    SessionKind::Unsupported {
                        kind_name: if t.is_empty() {
                            "File transfer".into()
                        } else {
                            format!("File transfer ({t})")
                        },
                        host: host.clone(),
                        port: port(0),
                        username: cred.user.clone(),
                    }
                }
            }
            Kind::OtherConnection(label) => SessionKind::Unsupported {
                kind_name: label.clone(),
                host: host.clone(),
                port: port(0),
                username: cred.user.clone(),
            },
            _ => return,
        };
        if matches!(profile_kind, SessionKind::Unsupported { .. }) {
            notes_issues.push((
                false,
                "facterm cannot open this type of session; it was kept as an unsupported session."
                    .into(),
            ));
        }
        // Password: what the source holds, or a prompt when a user is set.
        let wants_password = match &profile_kind {
            SessionKind::Ssh(s) => s.auth == SshAuth::Password,
            SessionKind::Rdp(_) | SessionKind::Vnc(_) => true,
            _ => false,
        };
        if wants_password {
            match &cred.password {
                Some(p) => secrets.push((Secret::Password, p.clone())),
                None if !cred.user.is_empty() => {
                    secrets.push((Secret::Password, SecretState::Prompt));
                }
                None => {}
            }
        }

        let mut notes = n.s(&["Description"]);
        let html = strip_html(&n.s(&["Notes"]));
        if !html.is_empty() {
            if !notes.is_empty() {
                notes.push_str("\n\n");
            }
            notes.push_str(&html);
        }
        let favorite = n.flag(&["Favorite"]).unwrap_or(false);
        let unsupported: Vec<String> = n
            .fields
            .iter()
            .filter(|(k, v)| {
                !used.contains(&k.to_ascii_lowercase()) && !ignored_field(k) && !default_value(v)
            })
            .map(|(k, v)| {
                if secret_field(k) {
                    format!("{k} (value hidden, not imported)")
                } else {
                    let v = v.trim();
                    let v = if v.chars().count() > 80 {
                        format!("{}…", v.chars().take(80).collect::<String>())
                    } else {
                        v.to_string()
                    };
                    format!("{k} = {v}")
                }
            })
            .collect();
        let vnc_tunnel_host = (n.fmt == Fmt::Xml && n.flag(&["SSHTunnelEnabled"]).unwrap_or(false))
            .then(|| n.s(&["SSHTunnelHost"]))
            .filter(|h| !h.is_empty());

        let key = self.unique_key(&key_src);
        let k = Some(key.as_str());
        let mut profile = SessionProfile {
            name,
            folder: folder.clone(),
            kind: profile_kind,
            notes,
            favorite,
            origin: Some(format!("royalts:{}", self.fname)),
            ..SessionProfile::default()
        };

        // Secure gateway / VNC SSH tunnel.
        let mut issues = Vec::new();
        if let Some(gid) = gw {
            match (self.gateway(&gid, &folder), &mut profile.kind) {
                (Some(t), SessionKind::Ssh(s)) if tunnel_for.is_some() => s.jumps.push(t),
                (Some(t), SessionKind::Vnc(v)) => v.ssh_tunnel = Some(t),
                (Some(t), _) => {
                    let gname = self
                        .gateways
                        .get(&gid)
                        .and_then(|c| c.as_ref())
                        .map(|c| c.profile.name.clone())
                        .unwrap_or(t);
                    issues.push(Issue::warning(
                        k,
                        format!("Royal TS reached it through the secure gateway “{gname}”; facterm has no tunnel setting for this type, so it connects directly."),
                    ));
                }
                (None, _) => issues.push(Issue::warning(
                    k,
                    "It uses a secure gateway that is not in this file; it connects directly.",
                )),
            }
        } else if let (Some(th), SessionKind::Vnc(v)) = (vnc_tunnel_host, &mut profile.kind) {
            let (user, rest) = match th.rsplit_once('@') {
                Some((u, r)) => (u.to_string(), r.to_string()),
                None => (String::new(), th.clone()),
            };
            let (h, p) = host_port(&rest);
            let tkey = format!("vnc-tunnel:{th}");
            v.ssh_tunnel = Some(tkey.clone());
            self.gateways.entry(format!("vnc:{th}")).or_insert_with(|| {
                let mut c = Candidate::new(
                    tkey,
                    SessionProfile {
                        name: format!("{h} (SSH tunnel)"),
                        folder: folder.clone(),
                        kind: SessionKind::Ssh(SshProfile {
                            host: h,
                            port: p.unwrap_or(22),
                            username: user,
                            ..SshProfile::default()
                        }),
                        origin: Some(format!("royalts:{}", self.fname)),
                        ..SessionProfile::default()
                    },
                );
                c.secrets.push((Secret::Password, SecretState::Prompt));
                c.helper = true;
                Some(c)
            });
        }
        for (warn, m) in notes_issues {
            issues.push(if warn {
                Issue::warning(k, m)
            } else {
                Issue::info(k, m)
            });
        }
        let mut c = Candidate::new(key, profile);
        c.secrets = secrets;
        c.unsupported = unsupported;
        self.issues.extend(issues);
        self.cands.push(c);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uri_host_port() {
        assert_eq!(host_port("vnc://192.0.2.3/"), ("192.0.2.3".into(), None));
        assert_eq!(
            host_port("h.example.com:3390"),
            ("h.example.com".into(), Some(3390))
        );
        assert_eq!(
            host_port("[2001:db8::1]:22"),
            ("2001:db8::1".into(), Some(22))
        );
        assert_eq!(host_port("2001:db8::1"), ("2001:db8::1".into(), None));
        assert_eq!(host_port("u@h:x"), ("h:x".into(), None));
    }

    #[test]
    fn xml_entities_and_errors() {
        let e = parse_xml("<a><b>x &amp; &#65;&lt;<![CDATA[<c>]]></b><d/></a>").unwrap();
        assert_eq!(e.kids[0].text, "x & A<<c>");
        assert_eq!(e.kids[1].tag, "d");
        assert!(parse_xml("<a><b></a>").is_err());
        assert!(parse_xml("<a><b>").is_err());
        assert!(parse_xml("").is_err());
    }

    #[test]
    fn html_notes() {
        assert_eq!(
            strip_html("<p>Rack&nbsp;4</p><p>row &amp; slot</p>"),
            "Rack 4 row & slot"
        );
    }

    #[test]
    fn hidden_fields() {
        assert!(secret_field("GatewayPassword"));
        assert!(secret_field("CustomField14"));
        assert!(!secret_field("CustomField4"));
        assert!(secret_field("MfaTotpSecret"));
    }

    #[test]
    fn unpack_rejects_damage() {
        assert!(unpack(b"PK\x03\x04garbage").is_err());
        assert!(unpack(&[0x1f, 0x8b, 0, 0]).is_err());
        assert_eq!(unpack(b"<x/>").unwrap(), b"<x/>");
    }
}
