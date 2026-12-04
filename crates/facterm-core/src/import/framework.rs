//! The common importer pipeline: detect → parse → validate → preview →
//! import → report. Each source format (MobaXterm, Remmina, Royal TS,
//! OpenSSH…) implements [`SessionImporter`]; everything after parsing is
//! shared, so facterm's session model never depends on a source format.
//!
//! Secrets are handled apart from profiles: a candidate lists what the
//! source holds ([`SecretState`]) and, only when the source stores it in a
//! recoverable form, the value itself. Values are never written to the
//! report and never logged; the app stores them in the secret store only when
//! the user asks for it.

use crate::library::{Library, natural_cmp, new_id, normalize_folder};
use crate::profile::{SessionKind, SessionProfile};
use crate::secrets::Secret;
use std::collections::{BTreeSet, HashMap};

/// One input file (a directory import passes several).
#[derive(Clone, PartialEq, Eq)]
pub struct ImportFile {
    /// Path as chosen by the user, for messages and `origin`.
    pub path: String,
    pub bytes: Vec<u8>,
}

impl std::fmt::Debug for ImportFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ImportFile")
            .field("path", &self.path)
            .field("len", &self.bytes.len())
            .finish()
    }
}

impl ImportFile {
    pub fn new(path: impl Into<String>, bytes: impl Into<Vec<u8>>) -> ImportFile {
        ImportFile {
            path: path.into(),
            bytes: bytes.into(),
        }
    }

    /// File name without directories.
    pub fn file_name(&self) -> &str {
        self.path.rsplit(['/', '\\']).next().unwrap_or(&self.path)
    }

    /// Lower-case extension, without the dot.
    pub fn extension(&self) -> String {
        let n = self.file_name();
        n.rsplit_once('.')
            .map(|(_, e)| e.to_ascii_lowercase())
            .unwrap_or_default()
    }

    /// The content as text: UTF-8 (BOM stripped), UTF-16 with a BOM, or
    /// Windows-1252 as a last resort. The flag is true when it was not UTF-8.
    pub fn text(&self) -> (String, bool) {
        let b = &self.bytes;
        if let Some(rest) = b.strip_prefix(b"\xff\xfe") {
            let u: Vec<u16> = rest
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_le_bytes(*c))
                .collect();
            return (String::from_utf16_lossy(&u), true);
        }
        if let Some(rest) = b.strip_prefix(b"\xfe\xff") {
            let u: Vec<u16> = rest
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_be_bytes(*c))
                .collect();
            return (String::from_utf16_lossy(&u), true);
        }
        super::mobaxterm::decode(b)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Info,
    Warning,
    Error,
}

/// A note for the report. `candidate` is the key of the session it is
/// about, if any.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    pub severity: Severity,
    pub candidate: Option<String>,
    pub message: String,
}

impl Issue {
    pub fn info(c: Option<&str>, m: impl Into<String>) -> Issue {
        Issue {
            severity: Severity::Info,
            candidate: c.map(str::to_string),
            message: m.into(),
        }
    }
    pub fn warning(c: Option<&str>, m: impl Into<String>) -> Issue {
        Issue {
            severity: Severity::Warning,
            candidate: c.map(str::to_string),
            message: m.into(),
        }
    }
    pub fn error(c: Option<&str>, m: impl Into<String>) -> Issue {
        Issue {
            severity: Severity::Error,
            candidate: c.map(str::to_string),
            message: m.into(),
        }
    }
}

/// What the source holds for one secret of a session.
#[derive(Clone, PartialEq, Eq)]
pub enum SecretState {
    /// The value was recovered and can be stored if the user agrees.
    Available(String),
    /// The source has it, encrypted with a key facterm does not have
    /// (master password, document password…). It must be typed again.
    Encrypted,
    /// The source says a password is used but does not store it.
    Prompt,
}

impl std::fmt::Debug for SecretState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SecretState::Available(_) => f.write_str("Available(••••)"),
            SecretState::Encrypted => f.write_str("Encrypted"),
            SecretState::Prompt => f.write_str("Prompt"),
        }
    }
}

/// One session found in the source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    /// Unique within one parse; jump hosts and tunnels refer to it.
    pub key: String,
    /// The facterm profile, `id` empty until imported. Jump host ids in
    /// `SshProfile::jumps` and `VncProfile::ssh_tunnel` hold candidate keys.
    pub profile: SessionProfile,
    pub secrets: Vec<(Secret, SecretState)>,
    /// Source fields facterm does not use, as `name = value` lines.
    pub unsupported: Vec<String>,
    /// Added only because another session uses it (a jump host). Selected
    /// automatically with its user.
    pub helper: bool,
}

impl Candidate {
    pub fn new(key: impl Into<String>, profile: SessionProfile) -> Candidate {
        Candidate {
            key: key.into(),
            profile,
            secrets: Vec::new(),
            unsupported: Vec::new(),
            helper: false,
        }
    }

    /// Candidate keys this one needs (jump hosts, SSH tunnel for VNC).
    pub fn dependencies(&self) -> Vec<String> {
        match &self.profile.kind {
            SessionKind::Ssh(s) => s.jumps.clone(),
            SessionKind::Vnc(v) => v.ssh_tunnel.iter().cloned().collect(),
            _ => Vec::new(),
        }
    }
}

/// The parse result of one importer.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Parsed {
    pub importer: &'static str,
    pub candidates: Vec<Candidate>,
    pub issues: Vec<Issue>,
}

/// How sure an importer is that it understands a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Confidence {
    No,
    /// The extension fits, the content was not recognised.
    Maybe,
    /// The content was recognised.
    Yes,
}

/// What to do when an imported session already exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MergeStrategy {
    /// Keep the existing session, ignore the imported one.
    #[default]
    Skip,
    /// Overwrite the existing session's settings (its id is kept).
    Replace,
    /// Add the imported one too, with " (imported)" added to its name.
    KeepBoth,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Duplicate {
    /// Nothing alike.
    New,
    /// Same name, folder, type and endpoint as this saved session.
    Same(String),
    /// Same name in the same folder, different settings.
    NameClash(String),
}

/// One row of the preview.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewRow {
    pub key: String,
    pub name: String,
    pub folder: String,
    pub type_label: &'static str,
    pub endpoint: String,
    pub duplicate: Duplicate,
    /// Error-level problems: the session cannot be imported.
    pub invalid: Vec<String>,
    pub warnings: Vec<String>,
    pub unsupported: Vec<String>,
    pub secrets: Vec<(Secret, SecretState)>,
    pub helper: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Preview {
    pub rows: Vec<PreviewRow>,
    /// Folders the import would create (not already in the library).
    pub new_folders: Vec<String>,
    /// File-level notes (not tied to one session).
    pub general: Vec<Issue>,
}

/// The user's choices in the preview.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Selection {
    pub keys: BTreeSet<String>,
    pub strategy: MergeStrategy,
    /// Store secrets the source made available.
    pub import_secrets: bool,
    /// Put everything under this folder (e.g. "Imported/Remmina"); empty
    /// keeps the source folders at the root.
    pub root_folder: String,
}

impl Selection {
    /// Every valid candidate, skipping exact duplicates.
    pub fn defaults(p: &Preview) -> Selection {
        Selection {
            keys: p
                .rows
                .iter()
                .filter(|r| r.invalid.is_empty() && !matches!(r.duplicate, Duplicate::Same(_)))
                .map(|r| r.key.clone())
                .collect(),
            ..Selection::default()
        }
    }
}

/// What [`apply`] decided; the caller saves profiles and secrets.
#[derive(Debug, Clone, Default)]
pub struct Outcome {
    /// Profiles to upsert (new ids for added ones, existing ids for replaced).
    pub profiles: Vec<SessionProfile>,
    /// `(profile id, which, value)` to put in the secret store.
    pub secrets: Vec<(String, Secret, String)>,
    pub report: Report,
}

/// The final report. Contains no secret values.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    pub importer: String,
    pub added: Vec<String>,
    pub replaced: Vec<String>,
    pub skipped: Vec<String>,
    pub invalid: Vec<String>,
    pub secrets_stored: usize,
    /// Sessions whose password must be typed again, with the reason.
    pub secrets_missing: Vec<String>,
    pub unsupported: Vec<String>,
    pub issues: Vec<Issue>,
}

impl Report {
    /// Plain text for the report window and for saving.
    pub fn text(&self) -> String {
        let mut s = format!(
            "{} import: {} added, {} replaced, {} skipped, {} invalid, {} secret(s) stored.\n",
            self.importer,
            self.added.len(),
            self.replaced.len(),
            self.skipped.len(),
            self.invalid.len(),
            self.secrets_stored
        );
        let mut section = |title: &str, lines: &[String]| {
            if !lines.is_empty() {
                s.push_str(&format!("\n{title}\n"));
                for l in lines {
                    s.push_str(&format!("  • {l}\n"));
                }
            }
        };
        section("Added", &self.added);
        section("Replaced", &self.replaced);
        section("Skipped (already saved)", &self.skipped);
        section("Not imported (invalid)", &self.invalid);
        section("Passwords to enter again", &self.secrets_missing);
        section("Settings facterm does not use", &self.unsupported);
        let notes: Vec<String> = self
            .issues
            .iter()
            .map(|i| {
                let tag = match i.severity {
                    Severity::Info => "note",
                    Severity::Warning => "warning",
                    Severity::Error => "error",
                };
                format!("[{tag}] {}", i.message)
            })
            .collect();
        section("Notes", &notes);
        s
    }
}

/// A source format. Implement `id`, `name`, `detect` and `parse`; the rest
/// has shared defaults.
pub trait SessionImporter: Send + Sync {
    /// Stable id, e.g. `"remmina"`.
    fn id(&self) -> &'static str;
    /// Shown to the user, e.g. `"Remmina"`.
    fn name(&self) -> &'static str;
    /// File extensions offered in the file picker.
    fn extensions(&self) -> &'static [&'static str];
    /// One line on what to export from the source app.
    fn hint(&self) -> &'static str;
    fn detect(&self, file: &ImportFile) -> Confidence;
    fn parse(&self, files: &[ImportFile]) -> Parsed;

    /// Error-level problems per candidate key. The default checks what
    /// every session type needs; importers can add their own.
    fn validate(&self, parsed: &Parsed) -> Vec<Issue> {
        validate_candidates(&parsed.candidates)
    }

    fn preview(&self, parsed: &Parsed, lib: &Library) -> Preview {
        let mut issues = parsed.issues.clone();
        issues.extend(self.validate(parsed));
        build_preview(&parsed.candidates, &issues, lib)
    }

    fn import(&self, parsed: &Parsed, sel: &Selection, lib: &Library) -> Outcome {
        let mut issues = parsed.issues.clone();
        issues.extend(self.validate(parsed));
        apply(self.name(), &parsed.candidates, &issues, sel, lib)
    }

    fn report(&self, outcome: &Outcome) -> String {
        outcome.report.text()
    }
}

/// Problems that make a candidate unusable.
pub fn validate_candidates(cands: &[Candidate]) -> Vec<Issue> {
    let keys: BTreeSet<&str> = cands.iter().map(|c| c.key.as_str()).collect();
    let mut out = Vec::new();
    for c in cands {
        let k = Some(c.key.as_str());
        if c.profile.name.trim().is_empty() {
            out.push(Issue::error(k, "The session has no name."));
        }
        let missing_host = match &c.profile.kind {
            SessionKind::Ssh(s) => s.host.trim().is_empty(),
            SessionKind::Telnet(t) => t.host.trim().is_empty(),
            SessionKind::Rdp(r) => r.host.trim().is_empty(),
            SessionKind::Vnc(v) => v.host.trim().is_empty(),
            _ => false,
        };
        if missing_host {
            out.push(Issue::error(k, "The session has no host."));
        }
        if let SessionKind::Web(w) = &c.profile.kind
            && !(w.url.starts_with("http://") || w.url.starts_with("https://"))
        {
            out.push(Issue::error(
                k,
                format!("“{}” is not an http(s) address.", w.url),
            ));
        }
        if let SessionKind::Ssh(s) = &c.profile.kind {
            for fw in &s.forwards {
                for e in fw.validate() {
                    out.push(Issue::warning(
                        k,
                        format!(
                            "Port forward {}: {e} It was kept but will not start.",
                            fw.spec()
                        ),
                    ));
                }
            }
        }
        for d in c.dependencies() {
            if !keys.contains(d.as_str()) {
                out.push(Issue::error(
                    k,
                    format!("It needs the session “{d}”, which is not in the file."),
                ));
            }
        }
    }
    out
}

fn same_settings(a: &SessionProfile, b: &SessionProfile) -> bool {
    a.type_label() == b.type_label() && a.endpoint() == b.endpoint() && user_of(a) == user_of(b)
}

fn user_of(p: &SessionProfile) -> String {
    match &p.kind {
        SessionKind::Ssh(s) => s.username.clone(),
        SessionKind::Rdp(r) => r.username.clone(),
        SessionKind::Vnc(v) => v.username.clone(),
        SessionKind::Unsupported { username, .. } | SessionKind::Sim { username, .. } => {
            username.clone()
        }
        _ => String::new(),
    }
}

/// Where a candidate would land, given the root folder.
fn target_folder(root: &str, folder: &str) -> String {
    normalize_folder(&format!("{root}/{folder}"))
}

pub fn find_duplicate(lib: &Library, p: &SessionProfile, folder: &str) -> Duplicate {
    let mut clash = None;
    for e in &lib.profiles {
        if same_settings(e, p) && (e.name == p.name || folder == e.folder) {
            if e.name == p.name {
                return Duplicate::Same(e.id.clone());
            }
        } else if e.name == p.name && e.folder == folder && clash.is_none() {
            clash = Some(e.id.clone());
        }
    }
    match clash {
        Some(id) => Duplicate::NameClash(id),
        None => Duplicate::New,
    }
}

fn endpoint_text(p: &SessionProfile) -> String {
    match (&p.kind, p.endpoint()) {
        (SessionKind::Web(w), _) => w.url.clone(),
        (SessionKind::Serial(s), _) => s
            .port
            .clone()
            .unwrap_or_else(|| "serial (port chosen when connecting)".into()),
        (_, Some((h, port))) => {
            let u = user_of(p);
            let h = if h.contains(':') { format!("[{h}]") } else { h };
            if u.is_empty() {
                format!("{h}:{port}")
            } else {
                format!("{u}@{h}:{port}")
            }
        }
        (_, None) => String::new(),
    }
}

pub fn build_preview(cands: &[Candidate], issues: &[Issue], lib: &Library) -> Preview {
    let mut by_key: HashMap<&str, (Vec<String>, Vec<String>)> = HashMap::new();
    let mut general = Vec::new();
    for i in issues {
        match &i.candidate {
            Some(k) => {
                let e = by_key.entry(k.as_str()).or_default();
                if i.severity == Severity::Error {
                    e.0.push(i.message.clone());
                } else {
                    e.1.push(i.message.clone());
                }
            }
            None => general.push(i.clone()),
        }
    }
    let mut rows: Vec<PreviewRow> = cands
        .iter()
        .map(|c| {
            let (invalid, warnings) = by_key.remove(c.key.as_str()).unwrap_or_default();
            PreviewRow {
                key: c.key.clone(),
                name: c.profile.name.clone(),
                folder: c.profile.folder.clone(),
                type_label: c.profile.type_label(),
                endpoint: endpoint_text(&c.profile),
                duplicate: find_duplicate(lib, &c.profile, &c.profile.folder),
                invalid,
                warnings,
                unsupported: c.unsupported.clone(),
                secrets: c.secrets.clone(),
                helper: c.helper,
            }
        })
        .collect();
    rows.sort_by(|a, b| {
        natural_cmp(&a.folder, &b.folder).then_with(|| natural_cmp(&a.name, &b.name))
    });
    let mut new_folders = BTreeSet::new();
    for c in cands {
        for a in crate::library::folder_ancestors(&c.profile.folder) {
            if lib.folders.binary_search(&a).is_err() {
                new_folders.insert(a);
            }
        }
    }
    Preview {
        rows,
        new_folders: new_folders.into_iter().collect(),
        general,
    }
}

/// Keys to import: the selection plus, transitively, what they depend on.
pub fn with_dependencies(cands: &[Candidate], keys: &BTreeSet<String>) -> BTreeSet<String> {
    let by_key: HashMap<&str, &Candidate> = cands.iter().map(|c| (c.key.as_str(), c)).collect();
    let mut out = keys.clone();
    let mut stack: Vec<String> = keys.iter().cloned().collect();
    while let Some(k) = stack.pop() {
        if let Some(c) = by_key.get(k.as_str()) {
            for d in c.dependencies() {
                if by_key.contains_key(d.as_str()) && out.insert(d.clone()) {
                    stack.push(d);
                }
            }
        }
    }
    out
}

pub fn apply(
    importer: &str,
    cands: &[Candidate],
    issues: &[Issue],
    sel: &Selection,
    lib: &Library,
) -> Outcome {
    let mut report = Report {
        importer: importer.to_string(),
        ..Report::default()
    };
    let invalid: BTreeSet<&str> = issues
        .iter()
        .filter(|i| i.severity == Severity::Error)
        .filter_map(|i| i.candidate.as_deref())
        .collect();
    let wanted = with_dependencies(cands, &sel.keys);
    // Pass 1: decide the id of every wanted candidate.
    let mut ids: HashMap<&str, String> = HashMap::new();
    let mut plan: Vec<(&Candidate, String, bool)> = Vec::new(); // (cand, folder, replace)
    for c in cands.iter().filter(|c| wanted.contains(&c.key)) {
        let label = if c.profile.folder.is_empty() {
            c.profile.name.clone()
        } else {
            format!("{}/{}", c.profile.folder, c.profile.name)
        };
        if invalid.contains(c.key.as_str()) {
            let why: Vec<&str> = issues
                .iter()
                .filter(|i| i.severity == Severity::Error && i.candidate.as_deref() == Some(&c.key))
                .map(|i| i.message.as_str())
                .collect();
            report.invalid.push(format!("{label}: {}", why.join(" ")));
            continue;
        }
        let folder = target_folder(&sel.root_folder, &c.profile.folder);
        match (find_duplicate(lib, &c.profile, &folder), sel.strategy) {
            (Duplicate::Same(id), MergeStrategy::Skip) => {
                // Reuse the saved one for anything that depends on it.
                ids.insert(&c.key, id);
                report.skipped.push(label);
            }
            (Duplicate::Same(id) | Duplicate::NameClash(id), MergeStrategy::Replace) => {
                ids.insert(&c.key, id);
                plan.push((c, folder, true));
                report.replaced.push(label);
            }
            (Duplicate::NameClash(_), MergeStrategy::Skip) => {
                ids.insert(&c.key, new_id());
                plan.push((c, folder, false));
                report
                    .added
                    .push(format!("{label} (a different session has this name)"));
            }
            _ => {
                ids.insert(&c.key, new_id());
                plan.push((c, folder, false));
                report.added.push(label);
            }
        }
    }
    let mut out = Outcome::default();
    let taken: BTreeSet<(String, String)> = lib
        .profiles
        .iter()
        .map(|p| (p.folder.clone(), p.name.clone()))
        .collect();
    for (c, folder, replace) in plan {
        let id = ids[c.key.as_str()].clone();
        let mut p = c.profile.clone();
        p.id = id.clone();
        p.folder = folder.clone();
        if !replace
            && sel.strategy == MergeStrategy::KeepBoth
            && taken.contains(&(folder, p.name.clone()))
        {
            p.name.push_str(" (imported)");
        }
        if replace && let Some(old) = lib.get(&id) {
            // Keep what the user set in facterm and the source cannot know.
            p.color = p.color.or(old.color);
            p.favorite = old.favorite;
            if p.notes.is_empty() {
                p.notes = old.notes.clone();
            }
        }
        // Candidate keys → profile ids. A dependency that was invalid is dropped.
        match &mut p.kind {
            SessionKind::Ssh(s) => {
                let before = s.jumps.len();
                s.jumps = s
                    .jumps
                    .iter()
                    .filter_map(|k| ids.get(k.as_str()).cloned())
                    .collect();
                if s.jumps.len() != before {
                    report.issues.push(Issue::warning(
                        Some(&c.key),
                        format!(
                            "“{}”: a jump host could not be imported; check the session.",
                            p.name
                        ),
                    ));
                }
            }
            SessionKind::Vnc(v) => {
                v.ssh_tunnel = v
                    .ssh_tunnel
                    .as_ref()
                    .and_then(|k| ids.get(k.as_str()).cloned());
            }
            _ => {}
        }
        for (which, state) in &c.secrets {
            let what = match which {
                Secret::Password => "password",
                Secret::Passphrase => "key passphrase",
                Secret::ProxyPassword => "proxy password",
            };
            match state {
                SecretState::Available(v) if sel.import_secrets => {
                    out.secrets.push((id.clone(), *which, v.clone()));
                    report.secrets_stored += 1;
                }
                SecretState::Available(_) => report.secrets_missing.push(format!(
                    "{}: {what} (you chose not to import passwords)",
                    p.name
                )),
                SecretState::Encrypted => report.secrets_missing.push(format!(
                    "{}: {what} (encrypted by the source app; type it when connecting)",
                    p.name
                )),
                SecretState::Prompt => report
                    .secrets_missing
                    .push(format!("{}: {what} (not saved in the source)", p.name)),
            }
        }
        for u in &c.unsupported {
            report.unsupported.push(format!("{}: {u}", p.name));
        }
        out.profiles.push(p);
    }
    report.issues.extend(
        issues
            .iter()
            .filter(|i| i.severity != Severity::Error)
            .filter(|i| {
                i.candidate
                    .as_ref()
                    .is_none_or(|k| wanted.contains(k.as_str()))
            })
            .cloned(),
    );
    out.report = report;
    out
}

/// Picks the importer that recognises the file best.
pub fn detect<'a>(
    importers: &'a [Box<dyn SessionImporter>],
    file: &ImportFile,
) -> Option<&'a dyn SessionImporter> {
    importers
        .iter()
        .map(|i| (i.detect(file), i))
        .filter(|(c, _)| *c > Confidence::No)
        .max_by_key(|(c, _)| *c)
        .map(|(_, i)| i.as_ref())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::{SshProfile, VncProfile};

    fn ssh(key: &str, name: &str, host: &str, jumps: &[&str]) -> Candidate {
        Candidate::new(
            key,
            SessionProfile {
                name: name.into(),
                folder: "Lab".into(),
                kind: SessionKind::Ssh(SshProfile {
                    host: host.into(),
                    username: "u".into(),
                    jumps: jumps.iter().map(|s| s.to_string()).collect(),
                    ..SshProfile::default()
                }),
                ..Default::default()
            },
        )
    }

    #[test]
    fn dependencies_follow_jumps_transitively() {
        let c = vec![
            ssh("a", "a", "h1", &["b"]),
            ssh("b", "b", "h2", &["c"]),
            ssh("c", "c", "h3", &[]),
            ssh("d", "d", "h4", &[]),
        ];
        let k = with_dependencies(&c, &BTreeSet::from(["a".to_string()]));
        assert_eq!(k.into_iter().collect::<Vec<_>>(), vec!["a", "b", "c"]);
    }

    #[test]
    fn missing_dependency_is_invalid() {
        let c = vec![ssh("a", "a", "h1", &["zz"])];
        let v = validate_candidates(&c);
        assert!(
            v.iter()
                .any(|i| i.severity == Severity::Error && i.message.contains("zz"))
        );
    }

    #[test]
    fn apply_maps_jump_keys_to_new_ids_and_root_folder() {
        let c = vec![ssh("a", "a", "h1", &["b"]), ssh("b", "bastion", "h2", &[])];
        let sel = Selection {
            keys: BTreeSet::from(["a".to_string()]),
            root_folder: "Imported".into(),
            ..Selection::default()
        };
        let out = apply("t", &c, &[], &sel, &Library::default());
        assert_eq!(out.profiles.len(), 2);
        let a = out.profiles.iter().find(|p| p.name == "a").unwrap();
        let b = out.profiles.iter().find(|p| p.name == "bastion").unwrap();
        assert_eq!(a.folder, "Imported/Lab");
        assert_eq!(a.ssh().unwrap().jumps, vec![b.id.clone()]);
        assert!(!b.id.is_empty());
    }

    #[test]
    fn exact_duplicate_is_skipped_and_reused_by_dependants() {
        let mut lib = Library::default();
        let mut existing = ssh("x", "bastion", "h2", &[]).profile;
        existing.id = "saved".into();
        lib.upsert(existing);
        let c = vec![ssh("a", "a", "h1", &["b"]), ssh("b", "bastion", "h2", &[])];
        let p = build_preview(&c, &[], &lib);
        let b = p.rows.iter().find(|r| r.key == "b").unwrap();
        assert_eq!(b.duplicate, Duplicate::Same("saved".into()));
        let sel = Selection::defaults(&p);
        assert!(!sel.keys.contains("b"));
        let out = apply("t", &c, &[], &sel, &lib);
        assert_eq!(out.profiles.len(), 1);
        assert_eq!(
            out.profiles[0].ssh().unwrap().jumps,
            vec!["saved".to_string()]
        );
        assert_eq!(out.report.skipped.len(), 1);
    }

    #[test]
    fn strategies_replace_and_keep_both() {
        let mut lib = Library::default();
        let mut existing = ssh("x", "web", "old-host", &[]).profile;
        existing.id = "saved".into();
        existing.favorite = true;
        lib.upsert(existing);
        let c = vec![ssh("a", "web", "new-host", &[])];
        let p = build_preview(&c, &[], &lib);
        assert_eq!(p.rows[0].duplicate, Duplicate::NameClash("saved".into()));
        let mut sel = Selection::defaults(&p);
        sel.strategy = MergeStrategy::Replace;
        let out = apply("t", &c, &[], &sel, &lib);
        assert_eq!(out.profiles[0].id, "saved");
        assert!(out.profiles[0].favorite, "user flags survive a replace");
        assert_eq!(out.profiles[0].ssh().unwrap().host, "new-host");
        sel.strategy = MergeStrategy::KeepBoth;
        let out = apply("t", &c, &[], &sel, &lib);
        assert_ne!(out.profiles[0].id, "saved");
        assert_eq!(out.profiles[0].name, "web (imported)");
    }

    #[test]
    fn secrets_only_when_allowed_and_never_in_report() {
        let mut c = ssh("a", "a", "h", &[]);
        c.secrets = vec![
            (Secret::Password, SecretState::Available("hunter2".into())),
            (Secret::Passphrase, SecretState::Encrypted),
        ];
        let mut sel = Selection {
            keys: BTreeSet::from(["a".into()]),
            ..Selection::default()
        };
        let out = apply(
            "t",
            std::slice::from_ref(&c),
            &[],
            &sel,
            &Library::default(),
        );
        assert!(out.secrets.is_empty());
        assert_eq!(out.report.secrets_missing.len(), 2);
        sel.import_secrets = true;
        let out = apply("t", &[c], &[], &sel, &Library::default());
        assert_eq!(out.secrets.len(), 1);
        assert_eq!(out.report.secrets_stored, 1);
        assert!(!out.report.text().contains("hunter2"));
        assert!(!format!("{:?}", out.report).contains("hunter2"));
    }

    #[test]
    fn invalid_candidates_are_reported_not_imported() {
        let mut c = ssh("a", "a", "", &[]);
        c.profile.name = "nohost".into();
        let issues = validate_candidates(std::slice::from_ref(&c));
        let sel = Selection {
            keys: BTreeSet::from(["a".into()]),
            ..Selection::default()
        };
        let out = apply("t", &[c], &issues, &sel, &Library::default());
        assert!(out.profiles.is_empty());
        assert_eq!(out.report.invalid.len(), 1);
    }

    #[test]
    fn vnc_tunnel_key_is_mapped() {
        let tunnel = ssh("t", "gw", "gw", &[]);
        let vnc = Candidate::new(
            "v",
            SessionProfile {
                name: "desk".into(),
                kind: SessionKind::Vnc(VncProfile {
                    host: "10.0.0.5".into(),
                    ssh_tunnel: Some("t".into()),
                    ..VncProfile::default()
                }),
                ..Default::default()
            },
        );
        let sel = Selection {
            keys: BTreeSet::from(["v".into()]),
            ..Selection::default()
        };
        let out = apply("t", &[tunnel, vnc], &[], &sel, &Library::default());
        let gw = out.profiles.iter().find(|p| p.name == "gw").unwrap();
        let v = out.profiles.iter().find(|p| p.name == "desk").unwrap();
        let SessionKind::Vnc(v) = &v.kind else {
            panic!()
        };
        assert_eq!(v.ssh_tunnel.as_deref(), Some(gw.id.as_str()));
    }

    #[test]
    fn utf16_files_are_decoded() {
        let mut b = vec![0xff, 0xfe];
        for u in "[remmina]\nname=é".encode_utf16() {
            b.extend_from_slice(&u.to_le_bytes());
        }
        let (t, _) = ImportFile::new("x.remmina", b).text();
        assert_eq!(t, "[remmina]\nname=é");
    }
}
