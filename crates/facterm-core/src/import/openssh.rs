//! OpenSSH client configuration (`~/.ssh/config`, ssh_config(5)) import.
//!
//! The file is read the way `ssh -G <alias>` evaluates it, minus `Match`:
//!
//! * keywords are case-insensitive; `Keyword value` and `Keyword=value`;
//!   double- or single-quoted arguments; `#` starts a comment;
//! * every concrete `Host` alias (no `*`, `?` or `!`) becomes a session.
//!   Its settings come from walking all lines in order, applying those whose
//!   block matches the alias (`*`, `?`, `!negation`); the first value
//!   obtained for a keyword wins (`IdentityFile`, the forwards, `SendEnv`
//!   and `CertificateFile` accumulate). `ProxyJump` and `ProxyCommand`
//!   exclude each other: whichever comes first wins, as in ssh;
//! * `Match` blocks are skipped (noted in the report);
//! * `Include` inherits the current block; a `Host` line inside the included
//!   file only applies to that file. Relative paths are looked up next to
//!   the main file, then in `~/.ssh` (the two are the same for
//!   `~/.ssh/config`); `*` and `?` are expanded.
//!
//! **Commands are never imported.** A `ProxyCommand` that is exactly an
//! `ssh -W %h:%p host` hop becomes a jump host, an `nc -X … -x proxy:port
//! %h %p` or `connect -S|-H proxy:port %h %p` one becomes a SOCKS/HTTP
//! proxy; anything else is left out with a warning.
//!
//! **Authentication** (OpenSSH stores no passwords):
//! 1. `PreferredAuthentications` starting with `password` or
//!    `keyboard-interactive` → password (the report asks for it);
//! 2. else an `IdentityFile` → key (the first one; the others are listed);
//! 3. else agent when an agent is clearly in use: `IdentityAgent` (not
//!    `none`), `ForwardAgent yes`, `AddKeysToAgent` (not `no`),
//!    `PasswordAuthentication no`, or `PreferredAuthentications` starting
//!    with `publickey` — unless `PubkeyAuthentication no`;
//! 4. else password.

use super::framework::{
    Candidate, Confidence, ImportFile, Issue, Parsed, SecretState, SessionImporter,
};
use crate::profile::{
    ForwardKind, PortForward, ProxyConfig, ProxyKind, SessionKind, SessionProfile, SshAuth,
    SshProfile,
};
use crate::secrets::Secret;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

const ID: &str = "openssh";
/// Nested `Include` limit (ssh uses 16 too).
const MAX_DEPTH: usize = 16;

/// [`SessionImporter`] for OpenSSH client configuration files.
pub struct OpenSshImporter;

impl SessionImporter for OpenSshImporter {
    fn id(&self) -> &'static str {
        ID
    }

    fn name(&self) -> &'static str {
        "OpenSSH"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["config", "conf", ""]
    }

    fn hint(&self) -> &'static str {
        "Choose your SSH client configuration, usually ~/.ssh/config. Included files are read too."
    }

    fn detect(&self, file: &ImportFile) -> Confidence {
        let (text, _) = file.text();
        let (mut known, mut other, mut hosts) = (0usize, 0usize, 0usize);
        for line in text.lines() {
            let t = line.trim();
            if t.starts_with('[') {
                other += 1;
                continue;
            }
            if let LineParse::Line(l) = split_line(line) {
                let kw = l.keyword.to_ascii_lowercase();
                if matches!(kw.as_str(), "host" | "match") {
                    hosts += 1;
                }
                if is_known(&kw) {
                    known += 1;
                } else {
                    other += 1;
                }
            }
        }
        if hosts > 0 && known >= 2 * other {
            return Confidence::Yes;
        }
        let name = file.file_name().to_ascii_lowercase();
        if name == "config" || name == "ssh_config" || name.ends_with(".conf") {
            Confidence::Maybe
        } else {
            Confidence::No
        }
    }

    fn parse(&self, files: &[ImportFile]) -> Parsed {
        parse_files(files)
    }
}

// ---------------------------------------------------------------------------
// Lexing
// ---------------------------------------------------------------------------

struct RawLine {
    /// As written.
    keyword: String,
    args: Vec<String>,
}

enum LineParse {
    Empty,
    Line(RawLine),
    Bad(String),
}

/// Keywords whose value is the rest of the line (a command), not words.
const COMMAND_KEYWORDS: [&str; 4] = [
    "proxycommand",
    "localcommand",
    "remotecommand",
    "knownhostscommand",
];

fn split_line(line: &str) -> LineParse {
    let t = line
        .trim_start_matches('\u{feff}')
        .trim_end_matches('\r')
        .trim();
    if t.is_empty() || t.starts_with('#') {
        return LineParse::Empty;
    }
    let end = t
        .find(|c: char| c.is_whitespace() || c == '=')
        .unwrap_or(t.len());
    let (keyword, rest) = t.split_at(end);
    let mut rest = rest.trim_start();
    if let Some(r) = rest.strip_prefix('=') {
        rest = r.trim_start();
    }
    if keyword.is_empty() {
        return LineParse::Bad("the line has no keyword".into());
    }
    if COMMAND_KEYWORDS.contains(&keyword.to_ascii_lowercase().as_str()) {
        let args = if rest.is_empty() {
            Vec::new()
        } else {
            vec![rest.to_string()]
        };
        return LineParse::Line(RawLine {
            keyword: keyword.to_string(),
            args,
        });
    }
    match split_args(rest) {
        Ok(args) => LineParse::Line(RawLine {
            keyword: keyword.to_string(),
            args,
        }),
        Err(e) => LineParse::Bad(e),
    }
}

/// Words with ssh's quoting: `"…"`, `'…'`, `\` before a quote, a backslash
/// or a space. An unquoted word starting with `#` ends the line.
fn split_args(s: &str) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_word = false;
    let mut quote: Option<char> = None;
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if let Some(q) = quote {
            if c == q {
                quote = None;
            } else if c == '\\' && chars.peek().is_some_and(|n| *n == q || *n == '\\') {
                cur.extend(chars.next());
            } else {
                cur.push(c);
            }
            continue;
        }
        match c {
            c if c.is_whitespace() => {
                if in_word {
                    out.push(std::mem::take(&mut cur));
                    in_word = false;
                }
            }
            '#' if !in_word => break,
            '"' | '\'' => {
                quote = Some(c);
                in_word = true;
            }
            '\\' if chars
                .peek()
                .is_some_and(|n| matches!(n, '"' | '\'' | '\\') || n.is_whitespace()) =>
            {
                cur.extend(chars.next());
                in_word = true;
            }
            c => {
                cur.push(c);
                in_word = true;
            }
        }
    }
    if quote.is_some() {
        return Err("a quote is not closed".into());
    }
    if in_word {
        out.push(cur);
    }
    Ok(out)
}

/// ssh_config(5) keywords (OpenSSH 9.x, plus deprecated and Apple ones that
/// ssh still accepts).
const KNOWN: &[&str] = &[
    "host",
    "match",
    "include",
    "addkeystoagent",
    "addressfamily",
    "batchmode",
    "bindaddress",
    "bindinterface",
    "canonicaldomains",
    "canonicalizefallbacklocal",
    "canonicalizehostname",
    "canonicalizemaxdots",
    "canonicalizepermittedcnames",
    "casignaturealgorithms",
    "certificatefile",
    "challengeresponseauthentication",
    "channeltimeout",
    "checkhostip",
    "cipher",
    "ciphers",
    "clearallforwardings",
    "compression",
    "compressionlevel",
    "connectionattempts",
    "connecttimeout",
    "controlmaster",
    "controlpath",
    "controlpersist",
    "dynamicforward",
    "enableescapecommandline",
    "enablesshkeysign",
    "escapechar",
    "exitonforwardfailure",
    "fingerprinthash",
    "forkafterauthentication",
    "forwardagent",
    "forwardx11",
    "forwardx11timeout",
    "forwardx11trusted",
    "gatewayports",
    "globalknownhostsfile",
    "gssapiauthentication",
    "gssapidelegatecredentials",
    "gssapikeyexchange",
    "gssapiclientidentity",
    "gssapiserveridentity",
    "gssapirenewalforcesrekey",
    "gssapitrustdns",
    "hashknownhosts",
    "hostbasedacceptedalgorithms",
    "hostbasedauthentication",
    "hostbasedkeytypes",
    "hostkeyalgorithms",
    "hostkeyalias",
    "hostname",
    "identitiesonly",
    "identityagent",
    "identityfile",
    "ignoreunknown",
    "ipqos",
    "kbdinteractiveauthentication",
    "kbdinteractivedevices",
    "kexalgorithms",
    "knownhostscommand",
    "localcommand",
    "localforward",
    "loglevel",
    "logverbose",
    "macs",
    "nohostauthenticationforlocalhost",
    "numberofpasswordprompts",
    "obscurekeystroketiming",
    "passwordauthentication",
    "permitlocalcommand",
    "permitremoteopen",
    "pkcs11provider",
    "port",
    "preferredauthentications",
    "protocol",
    "proxycommand",
    "proxyjump",
    "proxyusefdpass",
    "pubkeyacceptedalgorithms",
    "pubkeyacceptedkeytypes",
    "pubkeyauthentication",
    "refuseconnection",
    "rekeylimit",
    "remotecommand",
    "remoteforward",
    "requesttty",
    "requiredrsasize",
    "revokedhostkeys",
    "rhostsrsaauthentication",
    "rsaauthentication",
    "securitykeyprovider",
    "sendenv",
    "serveralivecountmax",
    "serveraliveinterval",
    "sessiontype",
    "setenv",
    "stdinnull",
    "streamlocalbindmask",
    "streamlocalbindunlink",
    "stricthostkeychecking",
    "syslogfacility",
    "tag",
    "tcpkeepalive",
    "tunnel",
    "tunneldevice",
    "updatehostkeys",
    "usekeychain",
    "useprivilegedport",
    "useroaming",
    "user",
    "userknownhostsfile",
    "verifyhostkeydns",
    "visualhostkey",
    "xauthlocation",
];

fn is_known(kw: &str) -> bool {
    KNOWN.contains(&kw)
}

/// Keywords that add a value each time instead of keeping the first.
const MULTI: [&str; 6] = [
    "identityfile",
    "certificatefile",
    "localforward",
    "remoteforward",
    "dynamicforward",
    "sendenv",
];

/// The `seen` key for first-value-wins (aliases share one slot).
fn slot(kw: &str) -> &str {
    match kw {
        "proxycommand" | "proxyjump" => "proxy",
        "pubkeyacceptedkeytypes" => "pubkeyacceptedalgorithms",
        "hostbasedkeytypes" => "hostbasedacceptedalgorithms",
        "challengeresponseauthentication" => "kbdinteractiveauthentication",
        k => k,
    }
}

// ---------------------------------------------------------------------------
// Patterns and paths
// ---------------------------------------------------------------------------

/// `*` / `?` wildcard match. With `path`, wildcards do not cross `/`.
fn wild(pattern: &str, text: &str, path: bool) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star: Option<(usize, usize)> = None;
    while ti < t.len() {
        match p.get(pi) {
            Some('*') => {
                star = Some((pi, ti));
                pi += 1;
            }
            Some('?') if !(path && t[ti] == '/') => {
                pi += 1;
                ti += 1;
            }
            Some(c) if *c == t[ti] => {
                pi += 1;
                ti += 1;
            }
            _ => match star {
                Some((sp, st)) if !(path && t[st] == '/') => {
                    pi = sp + 1;
                    ti = st + 1;
                    star = Some((sp, st + 1));
                }
                _ => return false,
            },
        }
    }
    p[pi.min(p.len())..].iter().all(|c| *c == '*')
}

fn has_wildcard(s: &str) -> bool {
    s.contains(['*', '?'])
}

fn home_dir() -> Option<String> {
    std::env::var("HOME")
        .ok()
        .or_else(|| std::env::var("USERPROFILE").ok())
        .filter(|h| !h.is_empty())
}

fn norm(p: &str) -> String {
    let p = p.replace('\\', "/");
    let mut out = p.replace("/./", "/");
    while out.contains("//") {
        out = out.replace("//", "/");
    }
    out
}

fn is_absolute(p: &str) -> bool {
    p.starts_with('/') || p.starts_with('\\') || p.get(1..2) == Some(":")
}

fn parent_of(p: &str) -> String {
    match p.rfind(['/', '\\']) {
        Some(i) => p[..i].to_string(),
        None => String::new(),
    }
}

/// Where an `Include` argument may point, most likely first: absolute (after
/// `~`), else next to the main file, then in `~/.ssh`.
fn include_candidates(arg: &str, main_dir: &str) -> Vec<String> {
    let home = home_dir();
    if let Some(rest) = arg.strip_prefix("~/") {
        return home
            .map(|h| vec![norm(&format!("{h}/{rest}"))])
            .unwrap_or_default();
    }
    if is_absolute(arg) {
        return vec![norm(arg)];
    }
    let mut out = Vec::new();
    if main_dir.is_empty() {
        out.push(norm(arg));
    } else {
        out.push(norm(&format!("{main_dir}/{arg}")));
    }
    if let Some(h) = home {
        let p = norm(&format!("{h}/.ssh/{arg}"));
        if !out.contains(&p) {
            out.push(p);
        }
    }
    out
}

/// Reads `path` and, recursively, the files its `Include` lines name, for
/// [`OpenSshImporter::parse`]. Glob characters are expanded in the last path
/// component only. Missing or unreadable included files are left out (the
/// parse reports them); only the main file's read error is returned.
pub fn load_with_includes(path: &Path) -> std::io::Result<Vec<ImportFile>> {
    let bytes = std::fs::read(path)?;
    let main = ImportFile::new(path.to_string_lossy(), bytes);
    let main_dir = parent_of(&main.path);
    let mut seen: HashSet<PathBuf> = HashSet::from([path.to_path_buf()]);
    let mut out = vec![main];
    let mut i = 0;
    // Breadth-first with a depth per file.
    let mut depth = vec![0usize];
    while i < out.len() {
        if depth[i] < MAX_DEPTH {
            let (text, _) = out[i].text();
            for p in include_args(&text)
                .iter()
                .flat_map(|a| expand_on_disk(a, &main_dir))
            {
                if seen.insert(p.clone())
                    && let Ok(b) = std::fs::read(&p)
                {
                    out.push(ImportFile::new(p.to_string_lossy(), b));
                    depth.push(depth[i] + 1);
                }
            }
        }
        i += 1;
    }
    Ok(out)
}

fn include_args(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|l| match split_line(l) {
            LineParse::Line(l) if l.keyword.eq_ignore_ascii_case("include") => Some(l.args),
            _ => None,
        })
        .flatten()
        .collect()
}

fn expand_on_disk(arg: &str, main_dir: &str) -> Vec<PathBuf> {
    for cand in include_candidates(arg, main_dir) {
        let found: Vec<PathBuf> = match cand.rsplit_once('/') {
            Some((dir, name)) if has_wildcard(name) => {
                let dir = if dir.is_empty() { "/" } else { dir };
                let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
                    .map(|rd| {
                        rd.filter_map(Result::ok)
                            .filter(|e| {
                                wild(name, &e.file_name().to_string_lossy(), true)
                                    && e.path().is_file()
                            })
                            .map(|e| e.path())
                            .collect()
                    })
                    .unwrap_or_default();
                v.sort();
                v
            }
            _ => {
                let p = PathBuf::from(&cand);
                if p.is_file() { vec![p] } else { Vec::new() }
            }
        };
        if !found.is_empty() {
            return found;
        }
    }
    Vec::new()
}

// ---------------------------------------------------------------------------
// Loading (Include, Host blocks)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
enum Cond {
    All,
    /// Lower-cased patterns of a `Host` line.
    Host(Vec<String>),
    /// `Match` (not evaluated) or a broken `Host` line.
    Never,
}

impl Cond {
    fn matches(&self, host: &str) -> bool {
        match self {
            Cond::All => true,
            Cond::Never => false,
            Cond::Host(pats) => {
                let mut hit = false;
                for p in pats {
                    if let Some(neg) = p.strip_prefix('!') {
                        if wild(neg, host, false) {
                            return false;
                        }
                    } else if wild(p, host, false) {
                        hit = true;
                    }
                }
                hit
            }
        }
    }
}

#[derive(Debug, Clone)]
struct Directive {
    /// Lower case.
    kw: String,
    /// As written.
    name: String,
    args: Vec<String>,
    cond: usize,
}

struct Loader<'a> {
    files: &'a [ImportFile],
    main_dir: String,
    conds: Vec<Cond>,
    lines: Vec<Directive>,
    /// (alias as written, file index), first occurrence, in order.
    aliases: Vec<(String, usize)>,
    alias_seen: HashSet<String>,
    ignore_unknown: Vec<String>,
    used: HashSet<usize>,
    issues: Vec<Issue>,
}

impl Loader<'_> {
    fn warn(&mut self, fi: usize, line: usize, m: impl std::fmt::Display) {
        let f = self.files.get(fi).map(|f| f.file_name()).unwrap_or("?");
        self.issues
            .push(Issue::warning(None, format!("{f}, line {line}: {m}")));
    }

    fn info(&mut self, fi: usize, line: usize, m: impl std::fmt::Display) {
        let f = self.files.get(fi).map(|f| f.file_name()).unwrap_or("?");
        self.issues
            .push(Issue::info(None, format!("{f}, line {line}: {m}")));
    }

    fn cond(&mut self, c: Cond) -> usize {
        self.conds.push(c);
        self.conds.len() - 1
    }

    /// Provided files an `Include` argument names, sorted by path.
    fn resolve(&self, arg: &str) -> Vec<usize> {
        for cand in include_candidates(arg, &self.main_dir) {
            let mut hits: Vec<(String, usize)> = self
                .files
                .iter()
                .enumerate()
                .map(|(i, f)| (norm(&f.path), i))
                .filter(|(p, _)| wild(&cand, p, true))
                .collect();
            if !hits.is_empty() {
                hits.sort();
                return hits.into_iter().map(|(_, i)| i).collect();
            }
        }
        Vec::new()
    }

    fn load(&mut self, fi: usize, inherited: usize, depth: usize, stack: &mut Vec<usize>) {
        if stack.contains(&fi) {
            let f = self
                .files
                .get(fi)
                .map(|f| f.path.clone())
                .unwrap_or_default();
            self.issues.push(Issue::warning(
                None,
                format!("{f} includes itself (directly or through other files); the loop was cut."),
            ));
            return;
        }
        let Some(file) = self.files.get(fi) else {
            return;
        };
        stack.push(fi);
        self.used.insert(fi);
        let (text, _) = file.text();
        let mut cur = inherited;
        for (i, raw) in text.split('\n').enumerate() {
            let n = i + 1;
            let l = match split_line(raw) {
                LineParse::Empty => continue,
                LineParse::Bad(e) => {
                    self.warn(fi, n, format!("{e}; the line was ignored."));
                    continue;
                }
                LineParse::Line(l) => l,
            };
            let kw = l.keyword.to_ascii_lowercase();
            match kw.as_str() {
                "host" => {
                    if l.args.is_empty() {
                        self.warn(fi, n, "“Host” has no pattern; its block was ignored.");
                        cur = self.cond(Cond::Never);
                        continue;
                    }
                    for a in &l.args {
                        if !a.starts_with('!')
                            && !has_wildcard(a)
                            && self.alias_seen.insert(a.to_lowercase())
                        {
                            self.aliases.push((a.clone(), fi));
                        }
                    }
                    let pats = l.args.iter().map(|a| a.to_lowercase()).collect();
                    cur = self.cond(Cond::Host(pats));
                }
                "match" => {
                    self.info(
                        fi,
                        n,
                        format!(
                            "“Match {}” is not evaluated; its block was skipped.",
                            l.args.join(" ")
                        ),
                    );
                    cur = self.cond(Cond::Never);
                }
                "include" => {
                    if l.args.is_empty() {
                        self.warn(fi, n, "“Include” has no file name.");
                    }
                    for a in &l.args {
                        let hits = self.resolve(a);
                        if hits.is_empty() {
                            self.info(
                                fi,
                                n,
                                format!("“Include {a}”: no such file was provided; skipped."),
                            );
                        }
                        for h in hits {
                            if depth + 1 > MAX_DEPTH {
                                self.warn(
                                    fi,
                                    n,
                                    format!("“Include {a}” is nested too deeply; skipped."),
                                );
                                break;
                            }
                            self.load(h, cur, depth + 1, stack);
                        }
                    }
                }
                _ => {
                    if !is_known(&kw) {
                        if !self.ignore_unknown.iter().any(|p| wild(p, &kw, false)) {
                            self.warn(
                                fi,
                                n,
                                format!("unknown keyword “{}”; the line was ignored.", l.keyword),
                            );
                        }
                        continue;
                    }
                    if l.args.is_empty() {
                        self.warn(
                            fi,
                            n,
                            format!("“{}” has no value; the line was ignored.", l.keyword),
                        );
                        continue;
                    }
                    if let Err(e) = check_value(&kw, &l.args) {
                        self.warn(
                            fi,
                            n,
                            format!(
                                "{} {}: {e}; the line was ignored.",
                                l.keyword,
                                l.args.join(" ")
                            ),
                        );
                        continue;
                    }
                    if kw == "ignoreunknown" {
                        self.ignore_unknown.extend(
                            l.args
                                .iter()
                                .flat_map(|a| a.split(','))
                                .map(|p| p.trim().to_ascii_lowercase()),
                        );
                    }
                    self.lines.push(Directive {
                        kw,
                        name: l.keyword,
                        args: l.args,
                        cond: cur,
                    });
                }
            }
        }
        stack.pop();
    }

    /// The lines that apply to `host`, first value per keyword.
    fn effective(&self, host: &str) -> Vec<&Directive> {
        let host = host.to_lowercase();
        let mut seen = HashSet::new();
        self.lines
            .iter()
            .filter(|d| self.conds.get(d.cond).is_some_and(|c| c.matches(&host)))
            .filter(|d| MULTI.contains(&d.kw.as_str()) || seen.insert(slot(&d.kw)))
            .collect()
    }
}

fn yes_no(v: &str) -> Option<bool> {
    match v.to_ascii_lowercase().as_str() {
        "yes" | "true" => Some(true),
        "no" | "false" => Some(false),
        _ => None,
    }
}

/// Values facterm maps and ssh would refuse.
fn check_value(kw: &str, args: &[String]) -> Result<(), String> {
    let v = args.first().map(String::as_str).unwrap_or("");
    match kw {
        "port" => match v.parse::<u16>() {
            Ok(p) if p > 0 => Ok(()),
            _ => Err("not a port number".into()),
        },
        "serveraliveinterval" | "serveralivecountmax" => v
            .parse::<u32>()
            .map(|_| ())
            .map_err(|_| "not a number".into()),
        "compression" | "identitiesonly" | "passwordauthentication" => yes_no(v)
            .map(|_| ())
            .ok_or_else(|| "expected yes or no".into()),
        _ => Ok(()),
    }
}

// ---------------------------------------------------------------------------
// Mapping
// ---------------------------------------------------------------------------

/// One hop: `[user@]host[:port]`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Hop {
    user: Option<String>,
    host: String,
    port: Option<u16>,
    /// As written, for names.
    text: String,
}

fn parse_hop(s: &str) -> Option<Hop> {
    let text = s.trim();
    let s = text.strip_prefix("ssh://").unwrap_or(text);
    let (user, hostport) = match s.rsplit_once('@') {
        Some((u, h)) if !u.is_empty() => (Some(u.to_string()), h),
        Some(_) => return None,
        None => (None, s),
    };
    let (host, port) = split_host_port(hostport)?;
    if host.is_empty() || host.contains(['%', '/', ' ']) {
        return None;
    }
    Some(Hop {
        user,
        host,
        port,
        text: text.to_string(),
    })
}

/// `host`, `host:port`, `[v6]`, `[v6]:port`, or a bare IPv6 address.
fn split_host_port(s: &str) -> Option<(String, Option<u16>)> {
    if let Some(rest) = s.strip_prefix('[') {
        let (h, after) = rest.split_once(']')?;
        let port = match after {
            "" => None,
            a => Some(
                a.strip_prefix(':')?
                    .parse::<u16>()
                    .ok()
                    .filter(|p| *p > 0)?,
            ),
        };
        return Some((h.to_string(), port));
    }
    match s.matches(':').count() {
        0 => Some((s.to_string(), None)),
        1 => {
            let (h, p) = s.split_once(':')?;
            Some((
                h.to_string(),
                Some(p.parse::<u16>().ok().filter(|p| *p > 0)?),
            ))
        }
        _ => Some((s.to_string(), None)),
    }
}

/// `%h` → host, `%%` → `%` (the tokens ssh allows in `HostName`).
fn expand_h(v: &str, host: &str) -> String {
    let mut out = String::new();
    let mut chars = v.chars();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('h') => out.push_str(host),
            Some('%') => out.push('%'),
            Some(o) => {
                out.push('%');
                out.push(o);
            }
            None => out.push('%'),
        }
    }
    out
}

/// `[bind:]port` → (bind, port). `*` means every address.
fn parse_listen(s: &str, allow_zero: bool) -> Result<(String, u16), String> {
    if s.contains('/') {
        return Err("Unix socket forwards are not supported".into());
    }
    let (addr, port) = if let Some(rest) = s.strip_prefix('[') {
        let (a, after) = rest
            .split_once(']')
            .ok_or("an IPv6 address is not closed")?;
        let p = after
            .strip_prefix(':')
            .ok_or("the listening port is missing")?;
        (a.to_string(), p)
    } else {
        match s.rsplit_once(':') {
            Some((a, p)) => (a.to_string(), p),
            None => (String::new(), s),
        }
    };
    let port = port
        .parse::<u16>()
        .ok()
        .filter(|p| *p > 0 || allow_zero)
        .ok_or_else(|| format!("“{port}” is not a port number"))?;
    let addr = if addr == "*" { "0.0.0.0".into() } else { addr };
    Ok((addr, port))
}

/// `host:port` or `[v6]:port`.
fn parse_dest(s: &str) -> Result<(String, u16), String> {
    if s.contains('/') {
        return Err("Unix socket forwards are not supported".into());
    }
    let (h, p) = if let Some(rest) = s.strip_prefix('[') {
        let (h, after) = rest
            .split_once(']')
            .ok_or("an IPv6 address is not closed")?;
        (
            h,
            after
                .strip_prefix(':')
                .ok_or("the destination port is missing")?,
        )
    } else {
        let (h, p) = s
            .rsplit_once(':')
            .ok_or("the destination port is missing")?;
        if h.contains(':') {
            return Err("an IPv6 destination must be written in brackets".into());
        }
        (h, p)
    };
    let port = p
        .parse::<u16>()
        .ok()
        .filter(|p| *p > 0)
        .ok_or_else(|| format!("“{p}” is not a port number"))?;
    if h.is_empty() {
        return Err("the destination host is missing".into());
    }
    Ok((h.to_string(), port))
}

/// Splits `[bind:]port:host:hostport` (the one-word form) into listen and
/// destination.
fn split_one_word_forward(s: &str) -> Option<(String, String)> {
    let (rest, dport) = s.rsplit_once(':')?;
    let (listen, host) = if let Some(open) = rest.strip_suffix(']') {
        let i = open.rfind('[')?;
        let listen = open[..i].strip_suffix(':').unwrap_or(&open[..i]);
        (listen.to_string(), format!("{}]", &open[i..]))
    } else {
        let (l, h) = rest.rsplit_once(':')?;
        (l.to_string(), h.to_string())
    };
    Some((listen, format!("{host}:{dport}")))
}

fn parse_forward(kind: ForwardKind, args: &[String]) -> Result<PortForward, String> {
    let first = args.first().map(String::as_str).unwrap_or("");
    let (listen, dest) = match (kind, args.len()) {
        (ForwardKind::Dynamic, _) => (first.to_string(), None),
        (_, n) if n >= 2 => (first.to_string(), Some(args[1].clone())),
        _ => match split_one_word_forward(first) {
            Some((l, d)) => (l, Some(d)),
            None if kind == ForwardKind::Remote => {
                return Err("a remote dynamic (SOCKS) forward is not supported".into());
            }
            None => return Err("the destination is missing".into()),
        },
    };
    let (bind_address, bind_port) = parse_listen(&listen, kind == ForwardKind::Remote)?;
    let (dest_host, dest_port) = match dest {
        Some(d) => parse_dest(&d)?,
        None => (String::new(), 0),
    };
    Ok(PortForward {
        kind,
        bind_address,
        bind_port,
        dest_host,
        dest_port,
        ..PortForward::default()
    })
}

const LEGACY_ALGORITHMS: &[&str] = &[
    "ssh-rsa",
    "ssh-dss",
    "ssh-rsa-cert-v01@openssh.com",
    "ssh-dss-cert-v01@openssh.com",
    "diffie-hellman-group1-sha1",
    "diffie-hellman-group14-sha1",
    "diffie-hellman-group-exchange-sha1",
    "3des-cbc",
    "aes128-cbc",
    "aes192-cbc",
    "aes256-cbc",
    "blowfish-cbc",
    "cast128-cbc",
    "arcfour",
    "arcfour128",
    "arcfour256",
    "hmac-md5",
    "hmac-md5-96",
    "hmac-sha1-96",
];

/// An algorithm list that turns on (adds or sets) a legacy algorithm.
fn enables_legacy(v: &str) -> bool {
    let v = v.trim();
    !v.starts_with('-')
        && v.trim_start_matches(['+', '^'])
            .split(',')
            .any(|a| LEGACY_ALGORITHMS.contains(&a.trim().to_ascii_lowercase().as_str()))
}

enum ProxyCmd {
    Disabled,
    Jump(Hop),
    Proxy(ProxyConfig),
    Refused,
}

/// Recognises the safe ProxyCommand shapes. Nothing is ever run.
fn convert_proxy_command(cmd: &str) -> ProxyCmd {
    let cmd = cmd.trim();
    if cmd.eq_ignore_ascii_case("none") {
        return ProxyCmd::Disabled;
    }
    if cmd.contains(['|', ';', '&', '`', '$', '>', '<', '(', ')', '\n']) {
        return ProxyCmd::Refused;
    }
    let Ok(argv) = split_args(cmd) else {
        return ProxyCmd::Refused;
    };
    let argv = match argv.split_first() {
        Some((e, rest)) if e == "exec" => rest,
        _ => &argv[..],
    };
    let Some((prog, args)) = argv.split_first() else {
        return ProxyCmd::Refused;
    };
    let prog = prog.rsplit(['/', '\\']).next().unwrap_or(prog);
    let r = match prog {
        "ssh" | "ssh.exe" => ssh_w(args),
        "nc" | "ncat" | "netcat" => nc_proxy(args),
        "connect" | "connect-proxy" => connect_proxy(args),
        _ => None,
    };
    r.unwrap_or(ProxyCmd::Refused)
}

/// `ssh [-q] [-T] [-l user] [-p port] -W %h:%p [user@]host`, any order.
fn ssh_w(args: &[String]) -> Option<ProxyCmd> {
    let (mut w, mut user, mut port, mut host) = (None, None, None, None::<String>);
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if let Some(flags) = a.strip_prefix('-').filter(|f| !f.is_empty()) {
            for (j, c) in flags.char_indices() {
                match c {
                    'q' | 'T' | '4' | '6' | 'C' | 'x' | 'a' | 'v' | 'N' => {}
                    'W' | 'l' | 'p' => {
                        let attached = &flags[j + c.len_utf8()..];
                        let val = if attached.is_empty() {
                            i += 1;
                            args.get(i)?.clone()
                        } else {
                            attached.to_string()
                        };
                        match c {
                            'W' => w = Some(val),
                            'l' => user = Some(val),
                            _ => port = Some(val.parse::<u16>().ok().filter(|p| *p > 0)?),
                        }
                        break;
                    }
                    _ => return None,
                }
            }
        } else if host.is_some() {
            return None; // a remote command
        } else {
            host = Some(a.clone());
        }
        i += 1;
    }
    if !matches!(w.as_deref(), Some("%h:%p" | "[%h]:%p")) {
        return None;
    }
    let mut hop = parse_hop(&host?)?;
    if hop.user.is_none() {
        hop.user = user;
    }
    if hop.port.is_none() {
        hop.port = port;
    }
    hop.text = match (&hop.user, hop.port) {
        (Some(u), Some(p)) => format!("{u}@{}:{p}", hop.host),
        (Some(u), None) => format!("{u}@{}", hop.host),
        (None, Some(p)) => format!("{}:{p}", hop.host),
        (None, None) => hop.host.clone(),
    };
    Some(ProxyCmd::Jump(hop))
}

/// `-x value` / `-xvalue` style options.
fn take_opt<'a>(args: &'a [String], i: &mut usize, flag: &str) -> Option<Option<&'a str>> {
    let a = args.get(*i)?;
    let rest = a.strip_prefix(flag)?;
    if rest.is_empty() {
        *i += 1;
        Some(args.get(*i).map(String::as_str))
    } else {
        Some(Some(rest))
    }
}

fn proxy_endpoint(kind: ProxyKind, spec: &str, user: Option<String>) -> Option<ProxyConfig> {
    let (u, hp) = match spec.rsplit_once('@') {
        Some((u, h)) => (Some(u.to_string()), h),
        None => (None, spec),
    };
    let (host, port) = split_host_port(hp)?;
    if host.is_empty() {
        return None;
    }
    let default = if kind == ProxyKind::Http { 3128 } else { 1080 };
    Some(ProxyConfig {
        kind,
        host,
        port: port.unwrap_or(default),
        username: u.or(user).unwrap_or_default(),
        command: String::new(),
    })
}

/// `nc [-X 4|5|connect] -x proxy[:port] [-P user] %h %p`.
fn nc_proxy(args: &[String]) -> Option<ProxyCmd> {
    let (mut kind, mut proxy, mut user, mut pos) = (ProxyKind::Socks5, None, None, Vec::new());
    let mut i = 0;
    while i < args.len() {
        if let Some(v) = take_opt(args, &mut i, "-X") {
            kind = match v?.to_ascii_lowercase().as_str() {
                "5" => ProxyKind::Socks5,
                "4" => ProxyKind::Socks4,
                "connect" => ProxyKind::Http,
                _ => return None,
            };
        } else if let Some(v) = take_opt(args, &mut i, "-x") {
            proxy = Some(v?.to_string());
        } else if let Some(v) = take_opt(args, &mut i, "-P") {
            user = Some(v?.to_string());
        } else if args[i].starts_with('-') {
            return None;
        } else {
            pos.push(args[i].as_str());
        }
        i += 1;
    }
    if pos != ["%h", "%p"] {
        return None;
    }
    proxy_endpoint(kind, &proxy?, user).map(ProxyCmd::Proxy)
}

/// `connect [-4|-5] -S [user@]proxy[:port] %h %p` or `connect -H … %h %p`.
fn connect_proxy(args: &[String]) -> Option<ProxyCmd> {
    let (mut socks4, mut spec, mut pos) = (false, None, Vec::new());
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-4" => socks4 = true,
            "-5" => socks4 = false,
            _ => {
                if let Some(v) = take_opt(args, &mut i, "-S") {
                    spec = Some((false, v?.to_string()));
                } else if let Some(v) = take_opt(args, &mut i, "-H") {
                    spec = Some((true, v?.to_string()));
                } else if args[i].starts_with('-') {
                    return None;
                } else {
                    pos.push(args[i].as_str());
                }
            }
        }
        i += 1;
    }
    if pos != ["%h", "%p"] {
        return None;
    }
    let (http, spec) = spec?;
    let kind = match (http, socks4) {
        (true, _) => ProxyKind::Http,
        (false, true) => ProxyKind::Socks4,
        (false, false) => ProxyKind::Socks5,
    };
    proxy_endpoint(kind, &spec, None).map(ProxyCmd::Proxy)
}

/// The SSH settings of one host, before jump hosts are linked.
#[derive(Default)]
struct Built {
    ssh: SshProfile,
    secrets: Vec<(Secret, SecretState)>,
    unsupported: Vec<String>,
    /// (severity is warning) messages for this candidate.
    warnings: Vec<String>,
    /// `None`: no ProxyJump; `Some(empty)`: `ProxyJump none`.
    hops: Option<Vec<Hop>>,
}

/// `for_hop`: settings for an ad-hoc jump host (its own ProxyJump and
/// ProxyCommand are not followed).
fn build(loader: &Loader, host: &str, for_hop: bool) -> Built {
    let mut b = Built {
        ssh: SshProfile {
            host: host.to_string(),
            ..SshProfile::default()
        },
        ..Built::default()
    };
    let mut identity_files: Vec<String> = Vec::new();
    let mut identity_agent = false;
    let mut preferred: Option<String> = None;
    let mut password_auth = None;
    let mut pubkey_auth = true;
    let mut add_keys = false;
    for d in loader.effective(host) {
        let v = d.args.first().map(String::as_str).unwrap_or("");
        let all = d.args.join(" ");
        let unsupported = format!("{} = {all}", d.name);
        match d.kw.as_str() {
            "hostname" => b.ssh.host = expand_h(v, host),
            "user" => b.ssh.username = v.to_string(),
            "port" => b.ssh.port = v.parse().unwrap_or(22),
            "identityfile" => {
                if !v.eq_ignore_ascii_case("none") {
                    identity_files.push(v.to_string());
                }
            }
            "identityagent" => {
                identity_agent = !v.eq_ignore_ascii_case("none");
                if !v.eq_ignore_ascii_case("SSH_AUTH_SOCK") && identity_agent {
                    b.unsupported.push(unsupported);
                }
            }
            "identitiesonly" => {}
            "preferredauthentications" => preferred = Some(v.to_ascii_lowercase()),
            "passwordauthentication" => password_auth = yes_no(v),
            "pubkeyauthentication" => pubkey_auth = yes_no(v) != Some(false),
            "addkeystoagent" => {
                add_keys = !v.eq_ignore_ascii_case("no");
                b.unsupported.push(unsupported);
            }
            "forwardagent" => {
                b.ssh.agent_forwarding = yes_no(v) != Some(false);
                if yes_no(v).is_none() {
                    b.unsupported.push(unsupported);
                }
            }
            "compression" => b.ssh.compression = yes_no(v) == Some(true),
            "serveraliveinterval" => b.ssh.keepalive_secs = v.parse().unwrap_or(15),
            "serveralivecountmax" => b.ssh.keepalive_count_max = v.parse().unwrap_or(0),
            "localforward" | "remoteforward" | "dynamicforward" => {
                let kind = match d.kw.as_str() {
                    "localforward" => ForwardKind::Local,
                    "remoteforward" => ForwardKind::Remote,
                    _ => ForwardKind::Dynamic,
                };
                match parse_forward(kind, &d.args) {
                    Ok(f) => b.ssh.forwards.push(f),
                    Err(e) => {
                        b.warnings
                            .push(format!("{} {all}: {e}; it was not imported.", d.name));
                        b.unsupported.push(unsupported);
                    }
                }
            }
            "proxyjump" if !for_hop => {
                if v.eq_ignore_ascii_case("none") {
                    b.hops = Some(Vec::new());
                    continue;
                }
                let hops: Option<Vec<Hop>> = all.split(',').map(parse_hop).collect();
                match hops {
                    Some(h) if !h.is_empty() => b.hops = Some(h),
                    _ => {
                        b.warnings.push(format!(
                            "ProxyJump “{all}” could not be read; it was not imported."
                        ));
                        b.unsupported.push(unsupported);
                    }
                }
            }
            "proxycommand" if !for_hop => match convert_proxy_command(v) {
                ProxyCmd::Disabled => {}
                ProxyCmd::Jump(h) => b.hops = Some(vec![h]),
                ProxyCmd::Proxy(p) => b.ssh.proxy = Some(p),
                ProxyCmd::Refused => {
                    b.warnings.push(
                        "ProxyCommand was not imported (never executed automatically).".into(),
                    );
                    b.unsupported.push(unsupported);
                }
            },
            "proxyjump" | "proxycommand" => {}
            "hostkeyalgorithms"
            | "kexalgorithms"
            | "pubkeyacceptedalgorithms"
            | "pubkeyacceptedkeytypes"
            | "ciphers"
            | "macs"
                if enables_legacy(&all) =>
            {
                b.ssh.legacy_algorithms = true;
            }
            _ => b.unsupported.push(unsupported),
        }
    }
    let mut ids = identity_files.into_iter();
    b.ssh.key_path = ids.next();
    b.unsupported
        .extend(ids.map(|k| format!("IdentityFile = {k} (only the first key is used)")));
    let first_method = preferred
        .as_deref()
        .and_then(|p| p.split(',').next())
        .unwrap_or("");
    b.ssh.auth = if matches!(first_method, "password" | "keyboard-interactive") {
        b.secrets.push((Secret::Password, SecretState::Prompt));
        SshAuth::Password
    } else if b.ssh.key_path.is_some() {
        SshAuth::Key
    } else if pubkey_auth
        && (identity_agent
            || b.ssh.agent_forwarding
            || add_keys
            || password_auth == Some(false)
            || first_method == "publickey")
    {
        SshAuth::Agent
    } else {
        SshAuth::Password
    };
    b
}

fn alias_key(alias: &str) -> String {
    format!("host:{}", alias.to_lowercase())
}

struct Linker<'a> {
    loader: &'a Loader<'a>,
    /// Lower-cased alias → index into `built`.
    alias_index: HashMap<String, usize>,
    built: Vec<Built>,
    names: Vec<String>,
    /// Alias index → its full jump chain (keys).
    chains: HashMap<usize, Vec<String>>,
    helpers: BTreeMap<String, Candidate>,
    origin: String,
}

impl Linker<'_> {
    /// Keys to go through, in order, to reach alias `i`; `visiting` guards
    /// against loops.
    fn chain(&mut self, i: usize, visiting: &mut Vec<usize>) -> Vec<String> {
        if let Some(c) = self.chains.get(&i) {
            return c.clone();
        }
        if visiting.contains(&i) {
            let name = self.names.get(i).cloned().unwrap_or_default();
            if let Some(b) = self.built.get_mut(i) {
                b.warnings.push(format!(
                    "the jump hosts of “{name}” form a loop; the loop was cut."
                ));
            }
            return Vec::new();
        }
        visiting.push(i);
        let hops = self
            .built
            .get(i)
            .and_then(|b| b.hops.clone())
            .unwrap_or_default();
        let mut out = Vec::new();
        for h in hops {
            out.extend(self.hop(i, &h, visiting));
        }
        visiting.pop();
        self.chains.insert(i, out.clone());
        out
    }

    /// Keys for one hop of alias `from`.
    fn hop(&mut self, from: usize, h: &Hop, visiting: &mut Vec<usize>) -> Vec<String> {
        let target = self.alias_index.get(&h.host.to_lowercase()).copied();
        if target == Some(from) {
            let name = self.names.get(from).cloned().unwrap_or_default();
            if let Some(b) = self.built.get_mut(from) {
                b.warnings.push(format!(
                    "“{name}” uses itself as a jump host; that hop was ignored."
                ));
            }
            return Vec::new();
        }
        if let Some(t) = target {
            let mut keys = self.chain(t, visiting);
            if h.user.is_none() && h.port.is_none() {
                keys.push(alias_key(&self.names[t]));
                return keys;
            }
            keys.push(self.helper(h));
            return keys;
        }
        vec![self.helper(h)]
    }

    /// An ad-hoc hop: the host's own settings with the hop's user and port.
    fn helper(&mut self, h: &Hop) -> String {
        let b = build(self.loader, &h.host, true);
        let mut ssh = b.ssh;
        if let Some(u) = &h.user {
            ssh.username = u.clone();
        }
        if let Some(p) = h.port {
            ssh.port = p;
        }
        let key = format!("jump:{}@{}:{}", ssh.username, ssh.host, ssh.port).to_lowercase();
        if !self.helpers.contains_key(&key) {
            let mut c = Candidate::new(
                key.clone(),
                SessionProfile {
                    name: h.text.clone(),
                    kind: SessionKind::Ssh(ssh),
                    origin: Some(self.origin.clone()),
                    ..SessionProfile::default()
                },
            );
            c.helper = true;
            c.secrets = b.secrets;
            c.unsupported = b.unsupported;
            self.helpers.insert(key.clone(), c);
        }
        key
    }
}

/// The OpenSSH parse for the shared pipeline. `files[0]` is the main file;
/// the others are only read through its `Include` lines.
pub fn parse_files(files: &[ImportFile]) -> Parsed {
    let mut out = Parsed {
        importer: ID,
        ..Parsed::default()
    };
    let Some(main) = files.first() else {
        out.issues.push(Issue::warning(None, "No file was given."));
        return out;
    };
    let mut loader = Loader {
        files,
        main_dir: parent_of(&main.path),
        conds: vec![Cond::All],
        lines: Vec::new(),
        aliases: Vec::new(),
        alias_seen: HashSet::new(),
        ignore_unknown: Vec::new(),
        used: HashSet::new(),
        issues: Vec::new(),
    };
    loader.load(0, 0, 0, &mut Vec::new());
    for (i, f) in files.iter().enumerate() {
        if !loader.used.contains(&i) {
            loader.issues.push(Issue::info(
                None,
                format!("{} was not read: no Include line refers to it.", f.path),
            ));
        }
    }
    if loader.aliases.is_empty() {
        loader.issues.push(Issue::warning(
            None,
            "No Host entries with a plain name were found (patterns such as “Host *” only hold defaults).",
        ));
    }
    let aliases = loader.aliases.clone();
    let built: Vec<Built> = aliases
        .iter()
        .map(|(a, _)| build(&loader, a, false))
        .collect();
    let mut linker = Linker {
        loader: &loader,
        alias_index: aliases
            .iter()
            .enumerate()
            .map(|(i, (a, _))| (a.to_lowercase(), i))
            .collect(),
        built,
        names: aliases.iter().map(|(a, _)| a.clone()).collect(),
        chains: HashMap::new(),
        helpers: BTreeMap::new(),
        origin: format!("{ID}:{}", main.path),
    };
    let chains: Vec<Vec<String>> = (0..aliases.len())
        .map(|i| linker.chain(i, &mut Vec::new()))
        .collect();
    let Linker { built, helpers, .. } = linker;
    for (((alias, fi), b), jumps) in aliases.iter().zip(built).zip(chains) {
        let key = alias_key(alias);
        for w in &b.warnings {
            out.issues.push(Issue::warning(Some(&key), w.clone()));
        }
        let mut ssh = b.ssh;
        ssh.jumps = jumps;
        let path = files.get(*fi).map(|f| f.path.as_str()).unwrap_or("");
        let mut c = Candidate::new(
            key,
            SessionProfile {
                name: alias.clone(),
                kind: SessionKind::Ssh(ssh),
                origin: Some(format!("{ID}:{path}")),
                ..SessionProfile::default()
            },
        );
        c.secrets = b.secrets;
        c.unsupported = b.unsupported;
        out.candidates.push(c);
    }
    out.candidates.extend(helpers.into_values());
    let mut issues = loader.issues;
    issues.append(&mut out.issues);
    out.issues = issues;
    out
}
