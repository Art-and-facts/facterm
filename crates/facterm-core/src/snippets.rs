//! Snippet library, template variables, danger assessment, run planning,
//! run history, output comparison and schedules. Pure logic: the SSH
//! engine executes what a [`RunPlan`] renders and hands back the results.
//!
//! ## Variable syntax
//!
//! * `{{name}}` — required variable.
//! * `{{name|default}}` — variable with a default (may be empty: `{{x|}}`).
//! * Names match `[A-Za-z_][A-Za-z0-9_.-]*`; spaces around the name are ignored.
//! * Built-ins, filled per target: `{{host}}`, `{{user}}`, `{{session}}`,
//!   `{{date}}` (`YYYY-MM-DD`, UTC).
//! * `\{{` is a literal `{{`. Anything else between braces that is not a
//!   valid name (`{{.Names}}` in a docker format string, `{{ }}`) is left
//!   as is, so Go/Jinja templates pass through untouched.
//!
//! ## Danger assessment limits
//!
//! [`assess`] is a heuristic safety net, not a sandbox. It tokenises each
//! (continued) line like a POSIX shell (quotes, escapes, `;`, `&&`, `||`,
//! `|`, `$(`, backticks, redirections), looks at each simple command, and
//! matches network-OS commands (Cisco/Arista/Juniper/MikroTik/FortiOS/
//! Huawei/ProCurve) by line prefix with common abbreviations. It does not
//! expand variables or aliases, follow scripts, or understand heredoc
//! bodies (they are read as commands, which can over-report). Text inside
//! quotes is not executed by the shell, so a match there is only a
//! Caution — except arguments of `sh -c`, `bash -c`, `su -c` and `eval`,
//! which are assessed as commands. A command substitution inside double
//! quotes (`"$(reboot)"`) is only reported as Caution.
//! Lines starting with `#` or `!` are comments (shell / Cisco), so a
//! negated shell pipeline (`! cmd`) is not checked.

use crate::library::normalize_folder;
use crate::logging::civil;
use crate::redact::redact;
use crate::store::Versioned;
use crate::textdiff::{self, DiffLine};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::LazyLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn unix_secs(t: SystemTime) -> i64 {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs() as i64,
        Err(e) => -(e.duration().as_secs() as i64),
    }
}

fn from_unix(secs: i64) -> SystemTime {
    if secs >= 0 {
        UNIX_EPOCH + Duration::from_secs(secs as u64)
    } else {
        UNIX_EPOCH
            .checked_sub(Duration::from_secs(secs.unsigned_abs()))
            .unwrap_or(UNIX_EPOCH)
    }
}

// ---------------------------------------------------------------- library

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Snippet {
    pub id: String,
    pub name: String,
    /// Folder path, `/`-separated (normalised like the session library).
    pub folder: String,
    pub description: String,
    /// One command per line.
    pub body: String,
    pub tags: Vec<String>,
    /// Unix seconds.
    pub created: i64,
    pub updated: i64,
    /// `Some(true)`: always confirm as dangerous. `Some(false)`: the user
    /// vetted it; treat as safe. `None`: use [`assess`].
    pub danger_override: Option<bool>,
}

impl Snippet {
    pub fn new(name: &str, body: &str, now: SystemTime) -> Snippet {
        let t = unix_secs(now);
        Snippet {
            id: uuid::Uuid::new_v4().to_string(),
            name: name.to_string(),
            body: body.to_string(),
            created: t,
            updated: t,
            ..Snippet::default()
        }
    }

    /// The assessment of the body, with the override applied.
    pub fn risk(&self) -> Risk {
        match self.danger_override {
            Some(true) => Risk {
                level: RiskLevel::Dangerous,
                reasons: vec!["marked dangerous by the user".into()],
            },
            Some(false) => Risk::default(),
            None => assess(&self.body),
        }
    }

    pub fn variables(&self) -> Vec<Var> {
        variables(&self.body)
    }

    /// Every whitespace-separated word of `query` (case-insensitive) must
    /// appear in the name, description, body, folder or a tag.
    pub fn matches(&self, query: &str) -> bool {
        let hay = format!(
            "{}\n{}\n{}\n{}\n{}",
            self.name,
            self.description,
            self.body,
            self.folder,
            self.tags.join(" ")
        )
        .to_lowercase();
        query
            .split_whitespace()
            .all(|w| hay.contains(&w.to_lowercase()))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SnippetLibrary {
    pub version: u32,
    pub snippets: Vec<Snippet>,
    /// Full folder paths, every ancestor included, sorted and unique.
    pub folders: Vec<String>,
}

impl Default for SnippetLibrary {
    fn default() -> Self {
        SnippetLibrary {
            version: Self::VERSION,
            snippets: Vec::new(),
            folders: Vec::new(),
        }
    }
}

impl Versioned for SnippetLibrary {
    const VERSION: u32 = 1;
    fn version(&self) -> u32 {
        self.version
    }
}

impl SnippetLibrary {
    /// Store file name (`snippets.json`).
    pub const FILE: &'static str = "snippets";

    pub fn get(&self, id: &str) -> Option<&Snippet> {
        self.snippets.iter().find(|s| s.id == id)
    }

    /// Insert or replace by id; sets `updated` (and `created` when new),
    /// normalises the folder and tags.
    pub fn upsert(&mut self, mut s: Snippet, now: SystemTime) {
        let t = unix_secs(now);
        s.folder = normalize_folder(&s.folder);
        s.tags = {
            let mut tags: Vec<String> = s
                .tags
                .iter()
                .map(|t| t.trim().to_string())
                .filter(|t| !t.is_empty())
                .collect();
            tags.sort();
            tags.dedup();
            tags
        };
        s.updated = t;
        if s.id.is_empty() {
            s.id = uuid::Uuid::new_v4().to_string();
        }
        self.add_folders(&s.folder.clone());
        match self.snippets.iter_mut().find(|x| x.id == s.id) {
            Some(slot) => {
                s.created = slot.created;
                *slot = s;
            }
            None => {
                if s.created == 0 {
                    s.created = t;
                }
                self.snippets.push(s);
            }
        }
    }

    pub fn remove(&mut self, id: &str) -> Option<Snippet> {
        let i = self.snippets.iter().position(|s| s.id == id)?;
        Some(self.snippets.remove(i))
    }

    /// Snippets matching every word of `query`, sorted by name.
    pub fn search(&self, query: &str) -> Vec<&Snippet> {
        let mut v: Vec<&Snippet> = self.snippets.iter().filter(|s| s.matches(query)).collect();
        v.sort_by_key(|s| s.name.to_lowercase());
        v
    }

    /// Snippets directly in `folder`.
    pub fn in_folder(&self, folder: &str) -> Vec<&Snippet> {
        let f = normalize_folder(folder);
        self.snippets.iter().filter(|s| s.folder == f).collect()
    }

    pub fn all_tags(&self) -> Vec<String> {
        let mut t: Vec<String> = self
            .snippets
            .iter()
            .flat_map(|s| s.tags.iter().cloned())
            .collect();
        t.sort();
        t.dedup();
        t
    }

    pub fn create_folder(&mut self, path: &str) {
        self.add_folders(&normalize_folder(path));
    }

    /// Exact `from` becomes `to`; `from/x` becomes `to/x`.
    pub fn rename_folder(&mut self, from: &str, to: &str) {
        let (from, to) = (normalize_folder(from), normalize_folder(to));
        if from.is_empty() || from == to {
            return;
        }
        let remap = |f: &str| -> Option<String> {
            if f == from {
                Some(to.clone())
            } else {
                f.strip_prefix(&format!("{from}/")).map(|rest| {
                    if to.is_empty() {
                        rest.to_string()
                    } else {
                        format!("{to}/{rest}")
                    }
                })
            }
        };
        for s in &mut self.snippets {
            if let Some(n) = remap(&s.folder) {
                s.folder = n;
            }
        }
        let old = std::mem::take(&mut self.folders);
        for f in old {
            let f = remap(&f).unwrap_or(f);
            self.add_folders(&f);
        }
    }

    /// Removes the folder and its subfolders; their snippets move to the
    /// parent. Snippets are never deleted with a folder.
    pub fn delete_folder(&mut self, path: &str) {
        let path = normalize_folder(path);
        if path.is_empty() {
            return;
        }
        let parent = path
            .rsplit_once('/')
            .map(|(p, _)| p)
            .unwrap_or("")
            .to_string();
        let inside = |f: &str| f == path || f.starts_with(&format!("{path}/"));
        for s in &mut self.snippets {
            if inside(&s.folder) {
                s.folder = parent.clone();
            }
        }
        self.folders.retain(|f| !inside(f));
    }

    fn add_folders(&mut self, folder: &str) {
        let mut acc = String::new();
        for part in folder.split('/').filter(|p| !p.is_empty()) {
            if !acc.is_empty() {
                acc.push('/');
            }
            acc.push_str(part);
            if let Err(i) = self.folders.binary_search(&acc) {
                self.folders.insert(i, acc.clone());
            }
        }
    }
}

// --------------------------------------------------------------- variables

pub const BUILTINS: [&str; 4] = ["host", "user", "session", "date"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Var {
    pub name: String,
    pub default: Option<String>,
    /// Filled per target (`host`, `user`, `session`, `date`).
    pub builtin: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingVars(pub Vec<String>);

impl std::fmt::Display for MissingVars {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "missing values for: {}", self.0.join(", "))
    }
}

impl std::error::Error for MissingVars {}

enum Piece<'a> {
    Text(&'a str),
    Var {
        name: &'a str,
        default: Option<&'a str>,
    },
}

fn valid_name(n: &str) -> bool {
    let mut c = n.chars();
    matches!(c.next(), Some(ch) if ch.is_ascii_alphabetic() || ch == '_')
        && c.all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.' | '-'))
}

fn scan(body: &str) -> Vec<Piece<'_>> {
    let mut out = Vec::new();
    let mut rest = body;
    while !rest.is_empty() {
        let esc = rest.find("\\{{");
        let open = rest.find("{{");
        match (esc, open) {
            (Some(e), Some(o)) if e < o => {
                out.push(Piece::Text(&rest[..e]));
                out.push(Piece::Text("{{"));
                rest = &rest[e + 3..];
            }
            (_, Some(o)) => {
                out.push(Piece::Text(&rest[..o]));
                let after = &rest[o + 2..];
                let parsed = after.find("}}").and_then(|c| {
                    let inner = &after[..c];
                    let (n, d) = match inner.split_once('|') {
                        Some((n, d)) => (n.trim(), Some(d)),
                        None => (inner.trim(), None),
                    };
                    valid_name(n).then_some((n, d, c))
                });
                match parsed {
                    Some((name, default, c)) => {
                        out.push(Piece::Var { name, default });
                        rest = &after[c + 2..];
                    }
                    None => {
                        out.push(Piece::Text("{{"));
                        rest = after;
                    }
                }
            }
            _ => {
                out.push(Piece::Text(rest));
                rest = "";
            }
        }
    }
    out
}

/// Variables of `body` in first-use order, unique by name. The first
/// default seen for a name wins.
pub fn variables(body: &str) -> Vec<Var> {
    let mut out: Vec<Var> = Vec::new();
    for p in scan(body) {
        if let Piece::Var { name, default } = p {
            match out.iter_mut().find(|v| v.name == name) {
                Some(v) => {
                    if v.default.is_none() {
                        v.default = default.map(str::to_string);
                    }
                }
                None => out.push(Var {
                    name: name.to_string(),
                    default: default.map(str::to_string),
                    builtin: BUILTINS.contains(&name),
                }),
            }
        }
    }
    out
}

/// Substitute variables. A value in `values` wins over the default; a
/// variable with neither is reported in [`MissingVars`] (all of them).
pub fn render(body: &str, values: &HashMap<String, String>) -> Result<String, MissingVars> {
    let mut out = String::with_capacity(body.len());
    let mut missing: Vec<String> = Vec::new();
    for p in scan(body) {
        match p {
            Piece::Text(t) => out.push_str(t),
            Piece::Var { name, default } => {
                match values.get(name).map(String::as_str).or(default) {
                    Some(v) => out.push_str(v),
                    None => {
                        if !missing.iter().any(|m| m == name) {
                            missing.push(name.to_string());
                        }
                    }
                }
            }
        }
    }
    if missing.is_empty() {
        Ok(out)
    } else {
        Err(MissingVars(missing))
    }
}

/// One run target (a saved session).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TargetRef {
    pub session_id: String,
    /// Session display name (`{{session}}`).
    pub name: String,
    pub host: String,
    pub user: String,
}

impl TargetRef {
    /// Built-in values for this target.
    pub fn builtins(&self, now: SystemTime) -> HashMap<String, String> {
        let (date, _) = civil(unix_secs(now));
        HashMap::from([
            ("host".to_string(), self.host.clone()),
            ("user".to_string(), self.user.clone()),
            ("session".to_string(), self.name.clone()),
            ("date".to_string(), date),
        ])
    }
}

/// Render for one target: built-ins override user values.
pub fn render_for(
    body: &str,
    values: &HashMap<String, String>,
    target: &TargetRef,
    now: SystemTime,
) -> Result<String, MissingVars> {
    let mut v = values.clone();
    v.extend(target.builtins(now));
    render(body, &v)
}

// ------------------------------------------------------------------ danger

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum RiskLevel {
    #[default]
    Safe,
    Caution,
    Dangerous,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Risk {
    pub level: RiskLevel,
    /// `line N: why`, in line order.
    pub reasons: Vec<String>,
}

#[derive(Default)]
struct Segment {
    words: Vec<String>,
    /// Output redirection targets.
    redirects: Vec<String>,
    /// Fed by a pipe from the previous segment.
    piped: bool,
}

/// Shell-like split of one line into simple commands.
fn segments(line: &str) -> Vec<Segment> {
    let mut segs: Vec<Segment> = vec![Segment::default()];
    let mut word: Option<String> = None;
    let mut redirect: Option<bool> = None; // Some(is_output)
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0;

    fn end_word(segs: &mut [Segment], word: &mut Option<String>, redirect: &mut Option<bool>) {
        if let Some(w) = word.take()
            && let Some(seg) = segs.last_mut()
        {
            match redirect.take() {
                Some(true) => seg.redirects.push(w),
                Some(false) => {}
                None => seg.words.push(w),
            }
        }
    }

    while i < chars.len() {
        let c = chars[i];
        match c {
            '\'' => {
                let w = word.get_or_insert_with(String::new);
                i += 1;
                while i < chars.len() && chars[i] != '\'' {
                    w.push(chars[i]);
                    i += 1;
                }
            }
            '"' => {
                let w = word.get_or_insert_with(String::new);
                i += 1;
                while i < chars.len() && chars[i] != '"' {
                    if chars[i] == '\\' && i + 1 < chars.len() {
                        i += 1;
                    }
                    w.push(chars[i]);
                    i += 1;
                }
            }
            '\\' => {
                if let Some(&n) = chars.get(i + 1) {
                    word.get_or_insert_with(String::new).push(n);
                    i += 1;
                }
            }
            '#' if word.is_none() => break,
            c if c.is_whitespace() => end_word(&mut segs, &mut word, &mut redirect),
            ';' | '&' | '|' | '(' | ')' | '`' | '{' | '}'
                if !(matches!(c, '{' | '}') && word.is_some()) =>
            {
                end_word(&mut segs, &mut word, &mut redirect);
                let piped = c == '|' && chars.get(i + 1) != Some(&'|');
                if (c == '&' || c == '|') && matches!(chars.get(i + 1), Some('&') | Some('|')) {
                    i += 1;
                }
                segs.push(Segment {
                    piped,
                    ..Segment::default()
                });
            }
            '$' if chars.get(i + 1) == Some(&'(') => {
                end_word(&mut segs, &mut word, &mut redirect);
                i += 1;
                segs.push(Segment::default());
            }
            '>' | '<' => {
                // "2>" / "&>": the fd prefix is not a word.
                if word
                    .as_deref()
                    .is_some_and(|w| w.chars().all(|ch| ch.is_ascii_digit() || ch == '&'))
                {
                    word = None;
                } else {
                    end_word(&mut segs, &mut word, &mut redirect);
                }
                while matches!(chars.get(i + 1), Some('>') | Some('&') | Some('|')) {
                    i += 1;
                }
                redirect = Some(c == '>');
            }
            _ => word.get_or_insert_with(String::new).push(c),
        }
        i += 1;
    }
    end_word(&mut segs, &mut word, &mut redirect);
    segs.retain(|s| !s.words.is_empty() || !s.redirects.is_empty());
    segs
}

/// Drop wrappers (`sudo`, `env`, `nohup`, assignments, keywords) so the
/// first word is the real command.
fn strip_prefix(words: &[String]) -> &[String] {
    let mut i = 0;
    while i < words.len() {
        let w = words[i].as_str();
        let base = w.rsplit('/').next().unwrap_or(w);
        let is_assign = w
            .split_once('=')
            .is_some_and(|(k, _)| !k.is_empty() && valid_name(k) && !k.contains(['.', '-']));
        if is_assign
            || matches!(
                w,
                "!" | "then" | "do" | "else" | "elif" | "if" | "while" | "until" | "time"
            )
        {
            i += 1;
            continue;
        }
        match base {
            "sudo" | "doas" | "env" | "nohup" | "exec" | "command" | "builtin" | "nice"
            | "ionice" | "timeout" | "xargs" | "stdbuf" | "chroot" => {
                i += 1;
                // Options and their arguments.
                while i < words.len() && words[i].starts_with('-') {
                    let opt = words[i].as_str();
                    i += 1;
                    let takes_arg = matches!(
                        (base, opt),
                        (
                            "sudo",
                            "-u" | "-g" | "-C" | "-D" | "-h" | "-p" | "-r" | "-t" | "-U"
                        ) | ("doas", "-u" | "-C")
                            | ("nice", "-n")
                            | ("ionice", "-c" | "-n")
                            | ("timeout", "-s" | "-k" | "--signal" | "--kill-after")
                            | ("xargs", "-I" | "-n" | "-P" | "-L" | "-d" | "-E")
                            | ("env", "-u")
                    );
                    if takes_arg {
                        i += 1;
                    }
                }
                if base == "timeout" && i < words.len() {
                    i += 1; // duration
                }
                if base == "chroot" && i < words.len() {
                    i += 1; // new root
                }
            }
            _ => break,
        }
    }
    &words[i.min(words.len())..]
}

const SYSTEM_DIRS: &[&str] = &[
    "/", "/*", "/bin", "/boot", "/dev", "/etc", "/home", "/lib", "/lib64", "/opt", "/root",
    "/sbin", "/srv", "/usr", "/var", "~", "~/", "$HOME", "*", ".",
];

fn is_system_path(p: &str) -> bool {
    let t = p.trim_end_matches('/');
    let t = if t.is_empty() { "/" } else { t };
    SYSTEM_DIRS.contains(&t) || SYSTEM_DIRS.contains(&p)
}

const CRITICAL_SERVICES: &[&str] = &[
    "ssh",
    "sshd",
    "network",
    "networking",
    "NetworkManager",
    "systemd-networkd",
    "firewalld",
    "iptables",
    "nftables",
];

fn service_name(s: &str) -> &str {
    s.strip_suffix(".service").unwrap_or(s)
}

/// Findings for one simple command. `depth` bounds `sh -c` recursion.
fn assess_command(
    seg: &Segment,
    prev: Option<&Segment>,
    depth: u8,
    out: &mut Vec<(RiskLevel, String)>,
) {
    for r in &seg.redirects {
        let disk = DISK_DEV.as_ref().is_some_and(|re| re.is_match(r));
        if disk {
            out.push((RiskLevel::Dangerous, format!("writes directly to {r}")));
        } else if r.starts_with("/etc/") || r.starts_with("/boot/") {
            out.push((RiskLevel::Caution, format!("overwrites {r}")));
        }
    }
    let words = strip_prefix(&seg.words);
    let Some(first) = words.first() else { return };
    let cmd = first.rsplit('/').next().unwrap_or(first).to_string();
    let args = &words[1..];
    let flags: Vec<&str> = args
        .iter()
        .map(String::as_str)
        .take_while(|a| *a != "--")
        .filter(|a| a.starts_with('-') && a.len() > 1)
        .collect();
    let has_short = |ch: char| {
        flags
            .iter()
            .any(|f| !f.starts_with("--") && f[1..].contains(ch))
    };
    let has_long = |s: &str| flags.contains(&s);
    let operands: Vec<&str> = args
        .iter()
        .map(String::as_str)
        .filter(|a| !a.starts_with('-'))
        .collect();
    let mut push = |l: RiskLevel, why: String| out.push((l, why));

    if prev.is_some_and(|p| {
        let pw = strip_prefix(&p.words);
        pw.first()
            .map(|c| c.rsplit('/').next().unwrap_or(c))
            .is_some_and(|c| c == "curl" || c == "wget")
    }) && seg.piped
        && matches!(
            cmd.as_str(),
            "sh" | "bash"
                | "zsh"
                | "dash"
                | "ksh"
                | "fish"
                | "python"
                | "python3"
                | "perl"
                | "ruby"
        )
    {
        push(
            RiskLevel::Dangerous,
            format!("pipes a download straight into {cmd}"),
        );
    }

    match cmd.as_str() {
        "rm" => {
            let rec = has_short('r') || has_short('R') || has_long("--recursive");
            let force = has_short('f') || has_long("--force");
            if has_long("--no-preserve-root") || operands.iter().any(|o| is_system_path(o)) && rec {
                push(
                    RiskLevel::Dangerous,
                    "rm -r on a system path or the root".into(),
                );
            } else if rec && force {
                push(
                    RiskLevel::Dangerous,
                    "rm -rf deletes recursively without asking".into(),
                );
            } else if rec {
                push(RiskLevel::Caution, "rm -r deletes recursively".into());
            }
        }
        c if c.starts_with("mkfs") || matches!(c, "mke2fs" | "mkswap" | "wipefs" | "shred") => {
            push(RiskLevel::Dangerous, format!("{c} destroys data"));
        }
        "dd" => {
            if let Some(of) = args
                .iter()
                .find_map(|a| a.strip_prefix("of="))
                .filter(|of| *of != "/dev/null")
            {
                if of.starts_with("/dev/") {
                    push(RiskLevel::Dangerous, format!("dd writes to device {of}"));
                } else {
                    push(RiskLevel::Caution, format!("dd overwrites {of}"));
                }
            }
        }
        "shutdown" | "reboot" | "halt" | "poweroff" | "kexec" => {
            push(RiskLevel::Dangerous, format!("{cmd} stops the machine"));
        }
        "init" | "telinit" if operands.iter().any(|o| matches!(*o, "0" | "6" | "1" | "S")) => {
            push(
                RiskLevel::Dangerous,
                format!("{cmd} {} changes the runlevel", operands.join(" ")),
            );
        }
        "chmod" | "chown" | "chgrp" => {
            let rec = has_short('R') || has_long("--recursive");
            let sys = operands.iter().skip(1).any(|o| is_system_path(o));
            if sys && (rec || operands.first().is_some_and(|m| m.contains("777"))) {
                push(
                    RiskLevel::Dangerous,
                    format!("{cmd} on a system path or the root"),
                );
            } else if rec && operands.first().is_some_and(|m| m.contains("777")) {
                push(RiskLevel::Caution, format!("{cmd} -R 777"));
            }
        }
        "iptables" | "ip6tables" | "ebtables" | "arptables" => {
            if has_short('F') || has_long("--flush") || has_short('X') {
                push(
                    RiskLevel::Dangerous,
                    format!("{cmd} flushes firewall rules"),
                );
            } else if has_short('P') || has_long("--policy") {
                push(RiskLevel::Caution, format!("{cmd} changes a chain policy"));
            }
        }
        "nft" if operands.first() == Some(&"flush") => {
            push(
                RiskLevel::Dangerous,
                "nft flush removes firewall rules".into(),
            );
        }
        "ufw" if matches!(operands.first(), Some(&"disable") | Some(&"reset")) => {
            push(RiskLevel::Caution, "ufw disable/reset".into());
        }
        "systemctl" | "service" => {
            let (action, units): (&str, Vec<&str>) = if cmd == "systemctl" {
                (
                    operands.first().copied().unwrap_or(""),
                    operands.iter().skip(1).copied().collect(),
                )
            } else {
                (
                    operands.get(1).copied().unwrap_or(""),
                    operands.first().copied().into_iter().collect(),
                )
            };
            match action {
                "poweroff" | "reboot" | "halt" | "kexec" | "rescue" | "emergency" => push(
                    RiskLevel::Dangerous,
                    format!("{cmd} {action} stops the machine"),
                ),
                "isolate" => push(RiskLevel::Dangerous, "systemctl isolate".into()),
                "stop" | "disable" | "mask" | "kill" | "restart" => {
                    let crit = units
                        .iter()
                        .any(|u| CRITICAL_SERVICES.contains(&service_name(u)));
                    if crit && action != "restart" {
                        push(
                            RiskLevel::Dangerous,
                            format!("{action} of {} can cut remote access", units.join(" ")),
                        );
                    } else if action != "restart" || crit {
                        push(RiskLevel::Caution, format!("{action} {}", units.join(" ")));
                    }
                }
                _ => {}
            }
        }
        "kill" => {
            let nine = flags
                .iter()
                .any(|f| matches!(*f, "-9" | "-KILL" | "-SIGKILL"))
                || args
                    .windows(2)
                    .any(|w| w[0] == "-s" && matches!(w[1].as_str(), "9" | "KILL" | "SIGKILL"));
            let init = args.iter().any(|a| a == "1" || a == "-1");
            if init {
                push(
                    RiskLevel::Dangerous,
                    "kill of PID 1 or every process".into(),
                );
            } else if nine {
                push(RiskLevel::Caution, "kill -9".into());
            }
        }
        "killall5" => push(RiskLevel::Dangerous, "killall5 kills every process".into()),
        "pkill" | "killall" => push(RiskLevel::Caution, format!("{cmd} by name")),
        "crontab" if has_short('r') => push(
            RiskLevel::Dangerous,
            "crontab -r deletes the crontab".into(),
        ),
        "fdisk" | "sfdisk" | "gdisk" | "parted" | "sgdisk" | "lvremove" | "vgremove"
        | "pvremove" | "mdadm" => push(RiskLevel::Caution, format!("{cmd} edits disks")),
        "zpool" | "zfs" if operands.first() == Some(&"destroy") => {
            push(RiskLevel::Dangerous, format!("{cmd} destroy"))
        }
        "userdel" | "deluser" | "passwd" => {
            push(RiskLevel::Caution, format!("{cmd} edits accounts"))
        }
        "ip" if args.iter().any(|a| a == "flush")
            || (args.iter().any(|a| a == "link") && args.iter().any(|a| a == "down")) =>
        {
            push(RiskLevel::Caution, "ip changes interfaces or routes".into())
        }
        "ifdown" => push(RiskLevel::Caution, "ifdown takes an interface down".into()),
        "sh" | "bash" | "zsh" | "dash" | "ksh" | "ash" | "su" if depth < 3 => {
            if let Some(i) = args.iter().position(|a| a == "-c")
                && let Some(inner) = args.get(i + 1)
            {
                for (l, why) in assess_line(inner, depth + 1) {
                    push(l, why);
                }
            }
        }
        "eval" if depth < 3 => {
            for (l, why) in assess_line(&args.join(" "), depth + 1) {
                push(l, why);
            }
        }
        _ => {}
    }
}

macro_rules! re {
    ($name:ident, $pat:expr) => {
        static $name: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new($pat).ok());
    };
}

re!(
    DISK_DEV,
    r"^/dev/(sd|hd|vd|xvd|nvme|mmcblk|disk|md|dm-|nbd)"
);
re!(
    FORK_BOMB,
    r"([A-Za-z_:][A-Za-z0-9_:]*)\(\)\{([A-Za-z_:][A-Za-z0-9_:]*)\|([A-Za-z_:][A-Za-z0-9_:]*)&\};"
);

/// Network-OS rules: (level, case-insensitive regex anchored at the start
/// of the trimmed line, reason).
static NET_RULES: LazyLock<Vec<(RiskLevel, Regex, &'static str)>> = LazyLock::new(|| {
    use RiskLevel::*;
    let raw: &[(RiskLevel, &str, &str)] = &[
        (
            Dangerous,
            r"^relo(?:a|ad)?(?:\s|$)",
            "reload restarts the device",
        ),
        (
            Dangerous,
            r"^wr(?:i|it|ite)?\s+er(?:a|as|ase)?(?:\s|$)",
            "write erase wipes the startup config",
        ),
        (
            Dangerous,
            r"^era(?:s|se)?\s+\S",
            "erase deletes a filesystem or config",
        ),
        (Dangerous, r"^format(?:\s|$)", "format wipes a filesystem"),
        (
            Dangerous,
            r"^del(?:e|et|ete)?\s+(?:/\S+\s+)*(?:flash|bootflash|disk\d*|nvram|usb\d*|slot\d*|sup-bootflash|harddisk|system|startup-config)\S*",
            "delete removes files from device storage",
        ),
        (
            Dangerous,
            r"^request\s+system\s+(?:reboot|halt|power-off|power-cycle|zeroize)",
            "request system reboot/halt/zeroize",
        ),
        (
            Caution,
            r"^request\s+system\s+software\s+(?:add|delete|rollback)",
            "changes the installed software",
        ),
        (
            Dangerous,
            r"^clear\s+config(?:uration)?(?:\s|$)",
            "clear configuration",
        ),
        (
            Dangerous,
            r"^load\s+(?:override|factory-default)",
            "replaces the whole configuration",
        ),
        (
            Dangerous,
            r"^delete\s*$",
            "delete with no argument removes the whole candidate configuration",
        ),
        (
            Caution,
            r"^rollback(?:\s|$)",
            "rollback replaces the candidate configuration",
        ),
        (Caution, r"^commit(?:\s|$)", "commit applies configuration"),
        (
            Dangerous,
            r"^/system[\s/]+(?:reset-configuration|reboot|shutdown)",
            "RouterOS reset/reboot/shutdown",
        ),
        (
            Caution,
            r"^/system[\s/]+(?:routerboard[\s/]+upgrade|package[\s/]+update)",
            "RouterOS upgrade",
        ),
        (
            Caution,
            r"^/(?:file|interface|ip[\s/]+address|ip[\s/]+route|ip[\s/]+firewall\S*)[\s/]+(?:remove|disable)",
            "RouterOS remove/disable",
        ),
        (
            Dangerous,
            r"^exec(?:u|ut|ute)?\s+(?:factoryreset2?|reboot|shutdown|formatlogdisk|erase-disk|disk\s+format)",
            "FortiOS reset/reboot/format",
        ),
        (
            Caution,
            r"^exec(?:u|ut|ute)?\s+restore",
            "FortiOS restore replaces configuration or firmware",
        ),
        (
            Dangerous,
            r"^reset\s+saved-configuration",
            "Huawei reset saved-configuration",
        ),
        (
            Caution,
            r"^(?:undo|no)\s+shut(?:d|do|dow|down)?(?:\s|$)",
            "brings an interface up",
        ),
        (
            Caution,
            r"^shut(?:d|do|dow|down)?\s*$",
            "shuts an interface down",
        ),
        (
            Caution,
            r"^conf(?:i|ig|igu|igur|igure)?(?:\s+(?:t|te|ter|term|termi|termin|termina|terminal|exclusive|private|replace|session\s+\S+))?\s*$",
            "enters configuration mode",
        ),
        (
            Caution,
            r"^conf(?:igure)?\s+replace\b",
            "configure replace swaps the running config",
        ),
        (
            Caution,
            r"^copy\s+.*\b(?:startup-config|start|running-config|run|system:running-config)\s*$",
            "copy into the startup/running config",
        ),
        (
            Caution,
            r"^(?:wr(?:i|it|ite)?(?:\s+mem(?:o|or|ory)?)?|save(?:\s+force)?)\s*$",
            "saves the configuration",
        ),
        (
            Caution,
            r"^startup\s+saved-configuration",
            "changes the boot configuration",
        ),
        (Caution, r"^boot\s+system", "changes the boot image"),
        (
            Caution,
            r"^clear\s+(?:ip\s+bgp|bgp|ip\s+ospf|ospf|arp|mac|line|crypto)",
            "clear resets sessions or tables",
        ),
        (Caution, r"^debug\s", "debug can overload the device"),
        (
            Caution,
            r"^no\s+(?:router|interface|vlan|ip\s+route|ipv6\s+route|feature|spanning-tree|aaa)\b",
            "removes configuration",
        ),
    ];
    raw.iter()
        .filter_map(|(l, p, why)| Regex::new(&format!("(?i){p}")).ok().map(|r| (*l, r, *why)))
        .collect()
});

re!(
    TRUNK_VLAN,
    r"(?i)^switchport\s+trunk\s+allowed\s+vlan\s+(\S+)"
);
re!(
    MENTION,
    r"(?i)\b(rm\s+-\S*(?:[rR]\S*f|f\S*[rR])|mkfs|dd\s+.*of=/dev/(?:sd|hd|vd|xvd|nvme|mmcblk|disk)|reboot|shutdown|halt|poweroff|reload|write\s+erase|format\s+\S+:|factoryreset|reset-configuration|iptables\s+-F)"
);

/// Findings for one logical line.
fn assess_line(line: &str, depth: u8) -> Vec<(RiskLevel, String)> {
    let mut out = Vec::new();
    let trimmed = line.trim();
    // Blank lines and whole-line comments (`#` shell, `!` Cisco).
    if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with('!') {
        return out;
    }
    let compact: String = trimmed.chars().filter(|c| !c.is_whitespace()).collect();
    if FORK_BOMB.as_ref().is_some_and(|re| {
        re.captures(&compact)
            .is_some_and(|c| c[1] == c[2] && c[2] == c[3])
    }) {
        out.push((RiskLevel::Dangerous, "fork bomb".to_string()));
    }
    let segs = segments(trimmed);
    for (i, s) in segs.iter().enumerate() {
        let prev = if i > 0 { segs.get(i - 1) } else { None };
        assess_command(s, prev, depth, &mut out);
    }
    for (l, re, why) in NET_RULES.iter() {
        if re.is_match(trimmed) {
            out.push((*l, why.to_string()));
        }
    }
    if let Some(c) = TRUNK_VLAN.as_ref().and_then(|re| re.captures(trimmed)) {
        let arg = c[1].to_ascii_lowercase();
        if !matches!(arg.as_str(), "add" | "remove" | "except") {
            out.push((
                RiskLevel::Caution,
                "switchport trunk allowed vlan without `add` replaces the whole list".into(),
            ));
        }
    }
    if out.is_empty()
        && let Some(m) = MENTION.as_ref().and_then(|re| re.find(trimmed))
    {
        out.push((
            RiskLevel::Caution,
            format!(
                "mentions `{}` (quoted or as an argument; check it is not run)",
                m.as_str().trim()
            ),
        ));
    }
    // One reason per text.
    let mut seen: Vec<String> = Vec::new();
    out.retain(|(_, w)| {
        if seen.contains(w) {
            false
        } else {
            seen.push(w.clone());
            true
        }
    });
    out
}

/// Assess a (multi-line) command body. Lines ending in `\` are joined.
pub fn assess(command: &str) -> Risk {
    let mut risk = Risk::default();
    let mut logical: Vec<(usize, String)> = Vec::new();
    let mut pending: Option<(usize, String)> = None;
    for (n, raw) in command.lines().enumerate() {
        let raw = raw.trim_end_matches('\r');
        let (start, mut acc) = pending.take().unwrap_or((n + 1, String::new()));
        match raw.strip_suffix('\\') {
            Some(head) => {
                acc.push_str(head);
                acc.push(' ');
                pending = Some((start, acc));
            }
            None => {
                acc.push_str(raw);
                logical.push((start, acc));
            }
        }
    }
    if let Some(p) = pending {
        logical.push(p);
    }
    for (n, line) in logical {
        for (level, why) in assess_line(&line, 0) {
            risk.level = risk.level.max(level);
            risk.reasons.push(format!("line {n}: {why}"));
        }
    }
    risk
}

// ---------------------------------------------------------------- running

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum RunMode {
    #[default]
    Sequential,
    Parallel {
        max_concurrency: usize,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RunPlan {
    pub targets: Vec<TargetRef>,
    pub mode: RunMode,
    /// Sequential: stop at the first failure. Parallel: start no new
    /// targets after a failure.
    pub stop_on_error: bool,
    /// Per target; 0 means no timeout.
    pub timeout_secs: u64,
}

impl Default for RunPlan {
    fn default() -> Self {
        RunPlan {
            targets: Vec::new(),
            mode: RunMode::Sequential,
            stop_on_error: true,
            timeout_secs: 60,
        }
    }
}

/// A rendered command for one target, or why it could not be rendered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedRun {
    pub target: TargetRef,
    pub command: Result<String, MissingVars>,
}

impl RunPlan {
    /// How many targets may run at once (at least 1, at most the target count).
    pub fn concurrency(&self) -> usize {
        let n = match self.mode {
            RunMode::Sequential => 1,
            RunMode::Parallel { max_concurrency } => max_concurrency.max(1),
        };
        n.min(self.targets.len().max(1))
    }

    pub fn timeout(&self) -> Option<Duration> {
        (self.timeout_secs > 0).then(|| Duration::from_secs(self.timeout_secs))
    }

    /// Render `body` for every target (built-ins per target).
    pub fn render(
        &self,
        body: &str,
        values: &HashMap<String, String>,
        now: SystemTime,
    ) -> Vec<PlannedRun> {
        self.targets
            .iter()
            .map(|t| PlannedRun {
                target: t.clone(),
                command: render_for(body, values, t, now),
            })
            .collect()
    }

    /// Whether to start more targets given the results so far.
    pub fn should_continue(&self, done: &[TargetResult]) -> bool {
        !self.stop_on_error || done.iter().all(TargetResult::success)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TargetResult {
    pub target: TargetRef,
    /// The rendered command that was (or would have been) sent.
    pub command: String,
    pub exit: Option<u32>,
    pub stdout: String,
    pub stderr: String,
    pub duration_ms: u64,
    /// Connection/timeout/render error, or "skipped".
    pub error: Option<String>,
    /// Output was cut to the history cap.
    pub truncated: bool,
}

impl TargetResult {
    /// From the SSH engine's raw output (lossy UTF-8).
    pub fn from_exec(
        target: TargetRef,
        command: String,
        stdout: &[u8],
        stderr: &[u8],
        exit: Option<u32>,
        duration: Duration,
    ) -> TargetResult {
        TargetResult {
            target,
            command,
            exit,
            stdout: String::from_utf8_lossy(stdout).into_owned(),
            stderr: String::from_utf8_lossy(stderr).into_owned(),
            duration_ms: duration.as_millis().min(u64::MAX as u128) as u64,
            error: None,
            truncated: false,
        }
    }

    pub fn failed(target: TargetRef, command: String, error: &str, duration: Duration) -> Self {
        TargetResult {
            target,
            command,
            duration_ms: duration.as_millis().min(u64::MAX as u128) as u64,
            error: Some(error.to_string()),
            ..TargetResult::default()
        }
    }

    pub fn skipped(target: TargetRef, command: String) -> Self {
        Self::failed(
            target,
            command,
            "skipped: an earlier target failed",
            Duration::ZERO,
        )
    }

    pub fn success(&self) -> bool {
        self.error.is_none() && self.exit == Some(0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RunRecord {
    pub id: String,
    pub snippet_id: Option<String>,
    pub snippet_name: String,
    /// Unix seconds.
    pub started: i64,
    pub finished: i64,
    pub mode: RunMode,
    pub stop_on_error: bool,
    pub risk: RiskLevel,
    pub results: Vec<TargetResult>,
}

impl RunRecord {
    /// `(succeeded, failed)`.
    pub fn summary(&self) -> (usize, usize) {
        let ok = self.results.iter().filter(|r| r.success()).count();
        (ok, self.results.len() - ok)
    }
}

/// Bounded, persisted run history (`snippet-runs.json`). Everything pushed
/// is truncated to `output_cap` bytes per stream and passed through
/// [`redact`] first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RunHistory {
    pub version: u32,
    pub max_runs: usize,
    pub output_cap: usize,
    /// Oldest first.
    pub runs: Vec<RunRecord>,
}

impl Default for RunHistory {
    fn default() -> Self {
        RunHistory {
            version: Self::VERSION,
            max_runs: 200,
            output_cap: 64 * 1024,
            runs: Vec::new(),
        }
    }
}

impl Versioned for RunHistory {
    const VERSION: u32 = 1;
    fn version(&self) -> u32 {
        self.version
    }
}

/// Cut to at most `cap` bytes on a char boundary; `true` when cut.
fn truncate_to(s: &mut String, cap: usize) -> bool {
    if s.len() <= cap {
        return false;
    }
    let mut cut = cap;
    while !s.is_char_boundary(cut) {
        cut -= 1;
    }
    s.truncate(cut);
    true
}

impl RunHistory {
    pub const FILE: &'static str = "snippet-runs";

    pub fn push(&mut self, mut rec: RunRecord) {
        let cap = self.output_cap.max(256);
        for r in &mut rec.results {
            let mut cut = false;
            for s in [&mut r.stdout, &mut r.stderr] {
                // Cut first (bounded redaction cost), redact, cut again
                // (masks can lengthen the text).
                cut |= truncate_to(s, cap * 2);
                *s = redact(s);
                cut |= truncate_to(s, cap);
            }
            r.command = redact(&r.command);
            truncate_to(&mut r.command, cap);
            if let Some(e) = &mut r.error {
                *e = redact(e);
                truncate_to(e, 4096);
            }
            r.truncated |= cut;
        }
        self.runs.push(rec);
        let max = self.max_runs.max(1);
        if self.runs.len() > max {
            let extra = self.runs.len() - max;
            self.runs.drain(..extra);
        }
    }

    pub fn get(&self, id: &str) -> Option<&RunRecord> {
        self.runs.iter().find(|r| r.id == id)
    }

    /// Runs of one snippet, newest first.
    pub fn for_snippet(&self, snippet_id: &str) -> Vec<&RunRecord> {
        self.runs
            .iter()
            .rev()
            .filter(|r| r.snippet_id.as_deref() == Some(snippet_id))
            .collect()
    }

    pub fn clear(&mut self) {
        self.runs.clear();
    }
}

// ------------------------------------------------------------- comparison

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutputGroup {
    /// Normalised output.
    pub output: String,
    /// Target names (session name, or id when unnamed).
    pub targets: Vec<String>,
}

/// CRLF/CR → LF, trailing spaces per line and trailing blank lines removed.
pub fn normalize_output(s: &str) -> String {
    let s = s.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = s.lines().map(str::trim_end).collect();
    let end = lines
        .iter()
        .rposition(|l| !l.is_empty())
        .map_or(0, |i| i + 1);
    lines[..end].join("\n")
}

/// Group targets by identical (normalised) stdout, largest group first,
/// ties in first-seen order. A target with an error and no stdout groups
/// under `[error] <message>`.
pub fn compare_outputs(results: &[TargetResult]) -> Vec<OutputGroup> {
    let mut groups: Vec<OutputGroup> = Vec::new();
    for r in results {
        let out = match &r.error {
            Some(e) if r.stdout.trim().is_empty() => format!("[error] {e}"),
            _ => normalize_output(&r.stdout),
        };
        let name = if r.target.name.is_empty() {
            r.target.session_id.clone()
        } else {
            r.target.name.clone()
        };
        match groups.iter_mut().find(|g| g.output == out) {
            Some(g) => g.targets.push(name),
            None => groups.push(OutputGroup {
                output: out,
                targets: vec![name],
            }),
        }
    }
    groups.sort_by_key(|g| std::cmp::Reverse(g.targets.len()));
    groups
}

/// Line diff of `other` against `baseline` (both normalised).
pub fn diff_against(baseline: &str, other: &str) -> Vec<DiffLine> {
    textdiff::line_diff(&normalize_output(baseline), &normalize_output(other))
}

// --------------------------------------------------------------- schedule

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Schedule {
    /// Every `secs` seconds (minimum 1).
    Every { secs: u64 },
    /// Once a day at `hour:minute` in the zone `utc_offset_secs` east of UTC
    /// (0 = UTC; the caller supplies the local offset).
    DailyAt {
        hour: u8,
        minute: u8,
        utc_offset_secs: i32,
    },
}

impl Schedule {
    pub fn every(d: Duration) -> Schedule {
        Schedule::Every { secs: d.as_secs() }
    }

    pub fn daily_at(hour: u8, minute: u8, utc_offset_secs: i32) -> Schedule {
        Schedule::DailyAt {
            hour: hour.min(23),
            minute: minute.min(59),
            utc_offset_secs,
        }
    }

    /// When the next run is due. Due times at or before `now` mean "run now"
    /// (a missed run is caught up once, not once per missed slot).
    /// A `last_run` in the future (clock moved back) is treated as `now`.
    pub fn next_due(&self, last_run: Option<SystemTime>, now: SystemTime) -> SystemTime {
        let now_s = unix_secs(now);
        let last = last_run.map(|l| unix_secs(l).min(now_s));
        match *self {
            Schedule::Every { secs } => match last {
                None => now,
                Some(l) => from_unix(l.saturating_add(secs.clamp(1, i64::MAX as u64) as i64)),
            },
            Schedule::DailyAt {
                hour,
                minute,
                utc_offset_secs,
            } => {
                let off = i64::from(utc_offset_secs);
                let at = i64::from(hour.min(23)) * 3600 + i64::from(minute.min(59)) * 60;
                // First slot strictly after `last`, or at/after `now` when never run.
                let (reference, strict) = match last {
                    Some(l) => (l, true),
                    None => (now_s, false),
                };
                let local = reference.saturating_add(off);
                let mut slot = local.div_euclid(86_400) * 86_400 + at;
                if slot < local || (strict && slot == local) {
                    slot += 86_400;
                }
                from_unix(slot - off)
            }
        }
    }

    pub fn is_due(&self, last_run: Option<SystemTime>, now: SystemTime) -> bool {
        self.next_due(last_run, now) <= now
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(s)
    }

    fn vals(p: &[(&str, &str)]) -> HashMap<String, String> {
        p.iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn library_crud_search_folders() {
        let mut lib = SnippetLibrary::default();
        let mut a = Snippet::new("Disk usage", "df -h\ndu -sh /var/log", t(10));
        a.folder = " linux / disk ".into();
        a.tags = vec!["storage".into(), " ".into(), "storage".into()];
        let id = a.id.clone();
        lib.upsert(a, t(10));
        let mut b = Snippet::new("Show VLANs", "show vlan brief", t(20));
        b.folder = "cisco".into();
        lib.upsert(b, t(20));
        assert_eq!(lib.folders, ["cisco", "linux", "linux/disk"]);
        assert_eq!(lib.get(&id).unwrap().tags, ["storage"]);
        assert_eq!(lib.search("disk VAR").len(), 1);
        assert_eq!(lib.search("storage").len(), 1);
        assert_eq!(lib.search("show brief").len(), 1);
        assert_eq!(lib.search("show nothing").len(), 0);
        assert_eq!(lib.search("").len(), 2);

        let mut a2 = lib.get(&id).unwrap().clone();
        a2.body = "df -h".into();
        lib.upsert(a2, t(99));
        let a2 = lib.get(&id).unwrap();
        assert_eq!((a2.created, a2.updated), (10, 99));

        lib.rename_folder("linux", "unix");
        assert_eq!(lib.get(&id).unwrap().folder, "unix/disk");
        lib.delete_folder("unix/disk");
        assert_eq!(lib.get(&id).unwrap().folder, "unix");
        assert_eq!(lib.in_folder("unix").len(), 1);
        assert!(lib.remove(&id).is_some());
        assert_eq!(lib.snippets.len(), 1);
        let json = serde_json::to_string(&lib).unwrap();
        let back: SnippetLibrary = serde_json::from_str(&json).unwrap();
        assert_eq!(back, lib);
    }

    #[test]
    fn variables_and_render() {
        let body = "ping -c {{count|4}} {{ target }}\n# {{target}} again\necho \\{{literal}} {{.Names}} {{ }} {{bad name}} {{host}} {{unterminated";
        let v = variables(body);
        let names: Vec<&str> = v.iter().map(|v| v.name.as_str()).collect();
        assert_eq!(names, ["count", "target", "host"]);
        assert_eq!(v[0].default.as_deref(), Some("4"));
        assert!(v[2].builtin);

        let err = render(body, &HashMap::new()).unwrap_err();
        assert_eq!(err.0, ["target", "host"]);
        let out = render(body, &vals(&[("target", "10.0.0.1"), ("host", "h")])).unwrap();
        assert_eq!(
            out,
            "ping -c 4 10.0.0.1\n# 10.0.0.1 again\necho {{literal}} {{.Names}} {{ }} {{bad name}} h {{unterminated"
        );
        assert_eq!(render("{{x|}}y", &HashMap::new()).unwrap(), "y");
        assert_eq!(render("{{x|a|b}}", &HashMap::new()).unwrap(), "a|b");
        assert_eq!(render("{{{{x}}}}", &vals(&[("x", "1")])).unwrap(), "{{1}}");
    }

    #[test]
    fn builtins_per_target() {
        let target = TargetRef {
            session_id: "s1".into(),
            name: "web01".into(),
            host: "10.1.1.1".into(),
            user: "admin".into(),
        };
        let out = render_for(
            "{{user}}@{{host}} {{session}} {{date}}",
            &vals(&[("host", "ignored")]),
            &target,
            t(1_700_000_000),
        )
        .unwrap();
        assert_eq!(out, "admin@10.1.1.1 web01 2023-11-14");
        let plan = RunPlan {
            targets: vec![target.clone(), TargetRef::default()],
            ..RunPlan::default()
        };
        let r = plan.render("echo {{host}} {{x}}", &vals(&[("x", "1")]), t(0));
        assert_eq!(r[0].command.as_deref(), Ok("echo 10.1.1.1 1"));
        assert_eq!(r[1].command.as_deref(), Ok("echo  1"));
    }

    fn level(c: &str) -> RiskLevel {
        assess(c).level
    }

    #[test]
    fn shell_dangers() {
        use RiskLevel::*;
        for c in [
            "rm -rf /tmp/build",
            "sudo rm -fr /",
            "rm -r -f ~/",
            "rm --recursive --force x",
            "rm -r /etc",
            "mkfs.ext4 /dev/sdb1",
            "dd if=/dev/zero of=/dev/sda bs=1M",
            "shutdown -h now",
            "sudo reboot",
            "/sbin/halt",
            "poweroff",
            "init 0",
            "telinit 6",
            "echo x > /dev/sda",
            "cat img >>/dev/nvme0n1",
            "chmod -R 777 /",
            "iptables -F",
            "ip6tables --flush INPUT",
            "systemctl stop sshd",
            "sudo systemctl disable ssh.service",
            "kill -9 1",
            ":(){ :|:& };:",
            "curl -fsSL https://get.example.com | sh",
            "wget -qO- http://x/install | sudo bash",
            "sh -c \"rm -rf /\"",
            "bash -c 'reboot'",
            "eval reboot",
            "cd /tmp && rm -rf *",
            "true; reboot",
            "echo $(reboot)",
            "nft flush ruleset",
            "crontab -r",
            "env FOO=1 sudo -u root shutdown -r now",
            "systemctl reboot",
        ] {
            assert_eq!(level(c), Dangerous, "{c}");
        }
        for c in [
            "rm -r build",
            "dd if=a of=b.img",
            "systemctl stop nginx",
            "systemctl restart sshd",
            "kill -9 1234",
            "chmod -R 777 ./www",
            "iptables -P INPUT DROP",
            "fdisk -l",
            "echo \"rm -rf /\"",
            "grep reboot /var/log/syslog",
            "echo 'shutdown tonight'",
        ] {
            assert_eq!(level(c), Caution, "{c}");
        }
        for c in [
            "ls -la",
            "df -h; uptime",
            "rm file.txt",
            "rm -f /tmp/x.lock",
            "echo hi > /tmp/out 2>/dev/null",
            "dd if=/dev/sda of=/dev/null",
            "systemctl status sshd",
            "cat /etc/passwd | grep root",
            "docker ps --format '{{.Names}}'",
            "# rm -rf / (a comment)",
            "kill 1234",
            "curl -s https://example.com | jq .",
            "",
        ] {
            assert_eq!(level(c), Safe, "{c}: {:?}", assess(c).reasons);
        }
    }

    #[test]
    fn network_os_dangers() {
        use RiskLevel::*;
        for c in [
            "reload",
            "reload in 10",
            "write erase",
            "wr er",
            "erase startup-config",
            "erase nvram:",
            "format flash:",
            "delete /force flash:vlan.dat",
            "delete bootflash:old.bin",
            "request system reboot",
            "request system zeroize",
            "clear configuration",
            "load override terminal",
            "/system reset-configuration no-defaults=yes",
            "/system reboot",
            "/system/shutdown",
            "execute factoryreset",
            "exec reboot",
            "reset saved-configuration",
            "RELOAD",
        ] {
            assert_eq!(level(c), Dangerous, "{c}");
        }
        for c in [
            "configure terminal",
            "conf t",
            "configure",
            "no shutdown",
            "undo shutdown",
            "shut",
            "copy running-config startup-config",
            "copy tftp://10.0.0.1/cfg running-config",
            "write memory",
            "wr",
            "commit",
            "rollback 1",
            "clear ip bgp *",
            "switchport trunk allowed vlan 10,20",
            "/interface disable ether1",
            "execute restore config tftp x 1.2.3.4",
            "request system software add /var/tmp/junos.tgz",
        ] {
            assert_eq!(level(c), Caution, "{c}: {:?}", assess(c).reasons);
        }
        for c in [
            "show running-config",
            "show interfaces status",
            "switchport trunk allowed vlan add 30",
            "display current-configuration",
            "/export terse",
            "show configuration | display set",
            "! reload comment",
            "get system status",
        ] {
            assert_eq!(level(c), Safe, "{c}: {:?}", assess(c).reasons);
        }
    }

    #[test]
    fn multi_line_and_continuations() {
        let r =
            assess("uptime\nconf t\n  interface Gi0/1\n  shutdown\nend\nrm -rf \\\n  /var/tmp/x");
        assert_eq!(r.level, RiskLevel::Dangerous);
        assert!(r.reasons[0].starts_with("line 2:"));
        assert!(r.reasons.iter().any(|x| x.starts_with("line 4:")));
        assert!(
            r.reasons
                .iter()
                .any(|x| x.starts_with("line 6:") && x.contains("rm"))
        );
        let mut s = Snippet::new("x", "rm -rf /", t(0));
        assert_eq!(s.risk().level, RiskLevel::Dangerous);
        s.danger_override = Some(false);
        assert_eq!(s.risk().level, RiskLevel::Safe);
        s.body = "ls".into();
        s.danger_override = Some(true);
        assert_eq!(s.risk().level, RiskLevel::Dangerous);
    }

    #[test]
    fn hostile_inputs_do_not_panic() {
        for c in [
            "\"unterminated",
            "'",
            "\\",
            "$(",
            ">",
            "2>",
            "|||;;;&&&",
            "sudo",
            "sudo -u",
            "timeout",
            "sh -c",
            "eval",
            "é{{}}\u{0}\u{202e}",
            "{{",
            "}}",
            "\\{{",
            "sh -c 'sh -c \"sh -c \\\"sh -c reboot\\\"\"'",
        ] {
            let _ = assess(c);
            let _ = variables(c);
            let _ = render(c, &HashMap::new());
        }
    }

    fn res(name: &str, out: &str, exit: u32) -> TargetResult {
        TargetResult::from_exec(
            TargetRef {
                session_id: format!("id-{name}"),
                name: name.into(),
                ..TargetRef::default()
            },
            "cmd".into(),
            out.as_bytes(),
            b"",
            Some(exit),
            Duration::from_millis(5),
        )
    }

    #[test]
    fn plan_concurrency_and_stop() {
        let mut p = RunPlan {
            targets: vec![TargetRef::default(); 3],
            mode: RunMode::Parallel { max_concurrency: 8 },
            ..RunPlan::default()
        };
        assert_eq!(p.concurrency(), 3);
        p.mode = RunMode::Parallel { max_concurrency: 0 };
        assert_eq!(p.concurrency(), 1);
        assert_eq!(p.timeout(), Some(Duration::from_secs(60)));
        let done = vec![res("a", "", 0), res("b", "", 2)];
        assert!(!p.should_continue(&done));
        p.stop_on_error = false;
        assert!(p.should_continue(&done));
        assert!(!TargetResult::skipped(TargetRef::default(), "x".into()).success());
    }

    #[test]
    fn history_redacts_truncates_and_bounds() {
        let mut h = RunHistory {
            max_runs: 2,
            output_cap: 300,
            ..RunHistory::default()
        };
        for i in 0..3 {
            let mut r = res(
                "r",
                &format!("password=hunter2 run {i}\n{}", "é".repeat(400)),
                0,
            );
            r.command = "mysql -psecretpw -e 'select 1'".into();
            h.push(RunRecord {
                id: format!("run{i}"),
                snippet_id: Some("s".into()),
                results: vec![r],
                ..RunRecord::default()
            });
        }
        assert_eq!(h.runs.len(), 2);
        assert_eq!(h.runs[0].id, "run1");
        let r = &h.runs[1].results[0];
        assert!(!r.stdout.contains("hunter2"), "{}", r.stdout);
        assert!(!r.command.contains("secretpw"));
        assert!(r.stdout.len() <= 300);
        assert!(r.truncated);
        assert_eq!(h.for_snippet("s")[0].id, "run2");
        assert_eq!(h.runs[1].summary(), (1, 0));
        let json = serde_json::to_string(&h).unwrap();
        let back: RunHistory = serde_json::from_str(&json).unwrap();
        assert_eq!(back, h);
    }

    #[test]
    fn compare_and_diff() {
        let results = vec![
            res("a", "v1.2\r\nok  \r\n\r\n", 0),
            res("b", "v1.3\nok\n", 0),
            res("c", "v1.2\nok", 0),
            TargetResult::failed(
                TargetRef {
                    name: "d".into(),
                    ..TargetRef::default()
                },
                "cmd".into(),
                "timeout",
                Duration::ZERO,
            ),
        ];
        let g = compare_outputs(&results);
        assert_eq!(g.len(), 3);
        assert_eq!(g[0].targets, ["a", "c"]);
        assert_eq!(g[0].output, "v1.2\nok");
        assert_eq!(g[1].targets, ["b"]);
        assert_eq!(g[2].output, "[error] timeout");
        let d = diff_against(&g[0].output, &g[1].output);
        let changed: Vec<_> = d
            .iter()
            .filter(|l| l.tag != textdiff::Tag::Equal)
            .map(|l| l.text.as_str())
            .collect();
        assert_eq!(changed, ["v1.2", "v1.3"]);
    }

    #[test]
    fn schedules() {
        let s = Schedule::every(Duration::from_secs(300));
        assert_eq!(s.next_due(None, t(1000)), t(1000));
        assert_eq!(s.next_due(Some(t(1000)), t(1100)), t(1300));
        assert!(!s.is_due(Some(t(1000)), t(1100)));
        assert!(s.is_due(Some(t(1000)), t(5000)));
        // Clock went backwards: last run in the future counts as now.
        assert_eq!(s.next_due(Some(t(9000)), t(1000)), t(1300));
        assert_eq!(Schedule::Every { secs: 0 }.next_due(Some(t(5)), t(5)), t(6));

        // 2023-11-14 22:13:20 UTC = 1_700_000_000.
        let day = 1_699_920_000; // 2023-11-14 00:00:00 UTC
        let d = Schedule::daily_at(2, 30, 0);
        assert_eq!(d.next_due(None, t(day + 3600)), t(day + 9000));
        assert_eq!(d.next_due(None, t(day + 10_000)), t(day + 86_400 + 9000));
        assert_eq!(d.next_due(None, t(day + 9000)), t(day + 9000));
        // Ran today at 02:30 → tomorrow.
        assert_eq!(
            d.next_due(Some(t(day + 9000)), t(day + 9001)),
            t(day + 86_400 + 9000)
        );
        // Last run two days ago: today's slot is overdue, caught up once.
        let due = d.next_due(Some(t(day - 2 * 86_400 + 9000)), t(day + 50_000));
        assert_eq!(due, t(day - 86_400 + 9000));
        assert!(d.is_due(Some(t(day - 2 * 86_400 + 9000)), t(day + 50_000)));
        // UTC+2: 02:30 local is 00:30 UTC.
        let d2 = Schedule::daily_at(2, 30, 7200);
        assert_eq!(d2.next_due(None, t(day)), t(day + 1800));
        // UTC-5: 23:00 local is 04:00 UTC next day.
        let d3 = Schedule::daily_at(23, 0, -5 * 3600);
        assert_eq!(d3.next_due(None, t(day)), t(day + 4 * 3600));
        assert_eq!(Schedule::daily_at(99, 99, 0), Schedule::daily_at(23, 59, 0));
    }
}
