//! Simulated Ubuntu shell (baseline §4.2), backed by the shared VFS.

use super::clock::{DAY_MS, civil, now_ms};
use super::editor::visible;
use super::vfs::{Kind, Node, Vfs, normalize, seed_linux, split};
use super::{Interpreter, Job, Run, SharedVfs, Tick, hash, sgr};
use std::collections::{BTreeSet, VecDeque};
use std::sync::Arc;
use std::time::Duration;

pub const COMMAND_NAMES: &[&str] = &[
    "cat",
    "cd",
    "clear",
    "cp",
    "date",
    "df",
    "du",
    "echo",
    "env",
    "exit",
    "free",
    "grep",
    "head",
    "help",
    "history",
    "hostname",
    "id",
    "ip",
    "journalctl",
    "ll",
    "ls",
    "mkdir",
    "mv",
    "ping",
    "ps",
    "pwd",
    "rm",
    "rmdir",
    "sort",
    "ss",
    "sudo",
    "systemctl",
    "tail",
    "top",
    "touch",
    "traceroute",
    "uname",
    "uniq",
    "uptime",
    "wc",
    "which",
    "whoami",
];

const CLEAR: &str = "\x1b[2J\x1b[3J\x1b[H";

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Word(String),
    Pipe,
    Out,
    Append,
    And,
    Semi,
}

/// `$NAME` / `$?` at `ch[i]` (which is `$`): (name, chars consumed).
fn var_at(ch: &[char], i: usize, allow_status: bool) -> Option<(String, usize)> {
    let next = *ch.get(i + 1)?;
    if allow_status && next == '?' {
        return Some(("?".into(), 2));
    }
    if !(next.is_ascii_alphabetic() || next == '_') {
        return None;
    }
    let name: String = ch[i + 1..]
        .iter()
        .take_while(|c| c.is_ascii_alphanumeric() || **c == '_')
        .collect();
    let n = name.chars().count() + 1;
    Some((name, n))
}

/// Quote-aware tokenizer with `$VAR` expansion.
fn tokenize(line: &str, env: &Env) -> Vec<Tok> {
    let ch: Vec<char> = line.chars().collect();
    let mut toks = Vec::new();
    let mut cur = String::new();
    let mut has = false;
    let mut quote: Option<char> = None;
    let flush = |toks: &mut Vec<Tok>, cur: &mut String, has: &mut bool| {
        if *has {
            toks.push(Tok::Word(std::mem::take(cur)));
        }
        cur.clear();
        *has = false;
    };
    let mut i = 0;
    while i < ch.len() {
        let c = ch[i];
        if let Some(q) = quote {
            if c == q {
                quote = None;
            } else if c == '$' && q == '"' {
                match var_at(&ch, i, false) {
                    Some((name, n)) => {
                        cur.push_str(env.get(&name));
                        i += n - 1;
                    }
                    None => cur.push(c),
                }
            } else {
                cur.push(c);
            }
        } else if c == '"' || c == '\'' {
            quote = Some(c);
            has = true;
        } else if c == '\\' && i + 1 < ch.len() {
            i += 1;
            cur.push(ch[i]);
            has = true;
        } else if c == ' ' || c == '\t' {
            flush(&mut toks, &mut cur, &mut has);
        } else if c == '|' {
            flush(&mut toks, &mut cur, &mut has);
            toks.push(Tok::Pipe);
        } else if c == '&' && ch.get(i + 1) == Some(&'&') {
            flush(&mut toks, &mut cur, &mut has);
            i += 1;
            toks.push(Tok::And);
        } else if c == ';' {
            flush(&mut toks, &mut cur, &mut has);
            toks.push(Tok::Semi);
        } else if c == '>' {
            flush(&mut toks, &mut cur, &mut has);
            if ch.get(i + 1) == Some(&'>') {
                i += 1;
                toks.push(Tok::Append);
            } else {
                toks.push(Tok::Out);
            }
        } else if c == '$' {
            match var_at(&ch, i, true) {
                Some((name, n)) => {
                    cur.push_str(env.get(&name));
                    i += n - 1;
                }
                None => cur.push(c),
            }
            has = true;
        } else {
            cur.push(c);
            has = true;
        }
        i += 1;
    }
    flush(&mut toks, &mut cur, &mut has);
    toks
}

fn op_text(t: &Tok) -> &'static str {
    match t {
        Tok::Pipe => "|",
        Tok::Out => ">",
        Tok::Append => ">>",
        Tok::And => "&&",
        Tok::Semi => ";",
        Tok::Word(_) => "",
    }
}

/// Shell variables, in insertion order.
#[derive(Default)]
struct Env(Vec<(String, String)>);

impl Env {
    fn get(&self, k: &str) -> &str {
        self.0
            .iter()
            .find(|(n, _)| n == k)
            .map(|(_, v)| v.as_str())
            .unwrap_or("")
    }

    fn set(&mut self, k: &str, v: &str) {
        match self.0.iter_mut().find(|(n, _)| n == k) {
            Some(e) => e.1 = v.into(),
            None => self.0.push((k.into(), v.into())),
        }
    }
}

/// `*` and `?` wildcard match, in linear time (greedy with backtracking
/// to the last `*` only).
fn wild(p: &[char], s: &[char]) -> bool {
    let (mut pi, mut si) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while si < s.len() {
        if pi < p.len() && (p[pi] == '?' || (p[pi] != '*' && p[pi] == s[si])) {
            pi += 1;
            si += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some((pi, si));
            pi += 1;
        } else if let Some((sp, ss)) = star {
            pi = sp + 1;
            si = ss + 1;
            star = Some((sp, ss + 1));
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|c| *c == '*')
}

fn human(n: u64) -> String {
    if n < 1024 {
        return n.to_string();
    }
    let units = ['K', 'M', 'G'];
    let mut v = n as f64 / 1024.0;
    let mut i = 0;
    while v >= 1024.0 && i < 2 {
        v /= 1024.0;
        i += 1;
    }
    if v < 10.0 {
        format!("{v:.1}{}", units[i])
    } else {
        format!("{}{}", v.round(), units[i])
    }
}

fn split_flags(args: &[String]) -> (BTreeSet<char>, Vec<String>) {
    let is_flag = |a: &str| {
        a.len() > 1 && a.starts_with('-') && a[1..].chars().all(|c| c.is_ascii_alphabetic())
    };
    let flags = args
        .iter()
        .filter(|a| is_flag(a))
        .flat_map(|a| a[1..].chars().collect::<Vec<_>>())
        .collect();
    let mut rest: Vec<String> = args.iter().filter(|a| !is_flag(a)).cloned().collect();
    // `--` ends the options (`cd -- 'dir'`, §10.9).
    if let Some(i) = rest.iter().position(|a| a == "--") {
        rest.remove(i);
    }
    (flags, rest)
}

fn lines_of(text: &str) -> Vec<&str> {
    let mut v: Vec<&str> = text.split('\n').collect();
    if v.last() == Some(&"") {
        v.pop();
    }
    v
}

struct Segment {
    tokens: Vec<Tok>,
    and_then: bool,
}

struct PipeResult {
    output: String,
    ok: bool,
    job: Option<Box<dyn Job>>,
    exit: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Role {
    Web,
    Db,
    Generic,
}

pub struct LinuxShell {
    vfs: SharedVfs,
    cwd: String,
    user: String,
    host: String,
    ip: String,
    cols: usize,
    env: Env,
    history: Vec<String>,
    role: Role,
    boot_ms: i64,
    pending: VecDeque<Segment>,
    clock: fn() -> i64,
}

fn is_ipv4(s: &str) -> bool {
    let parts: Vec<&str> = s.split('.').collect();
    parts.len() == 4
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.len() <= 3 && p.chars().all(|c| c.is_ascii_digit()))
}

/// (host, ip) for a profile: the name (or address) and an IPv4 address.
fn identity(name: &str, address: &str) -> (String, String) {
    let host = [name, address]
        .into_iter()
        .find(|s| !s.trim().is_empty())
        .unwrap_or("sim-host")
        .to_string();
    let ip = if is_ipv4(address) {
        address.to_string()
    } else {
        "10.20.0.99".to_string()
    };
    (host, ip)
}

impl LinuxShell {
    /// A fresh filesystem for a profile.
    pub fn seed(name: &str, address: &str, user: &str) -> Vfs {
        let (host, ip) = identity(name, address);
        seed_linux(&host, if user.is_empty() { "admin" } else { user }, &ip)
    }

    pub fn new(name: &str, address: &str, user: &str, vfs: SharedVfs) -> LinuxShell {
        Self::with_clock(name, address, user, vfs, now_ms)
    }

    pub fn with_clock(
        name: &str,
        address: &str,
        user: &str,
        vfs: SharedVfs,
        clock: fn() -> i64,
    ) -> LinuxShell {
        let user = if user.is_empty() {
            "admin".to_string()
        } else {
            user.to_string()
        };
        let (host, ip) = identity(name, address);
        let h = i64::from(hash(&host));
        let role = if host.starts_with("web") {
            Role::Web
        } else if host.starts_with("db") {
            Role::Db
        } else {
            Role::Generic
        };
        let home = format!("/home/{user}");
        let mut env = Env::default();
        for (k, v) in [
            ("HOME", home.as_str()),
            ("USER", &user),
            ("HOSTNAME", &host),
            ("SHELL", "/bin/bash"),
            ("PWD", &home),
            (
                "PATH",
                "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin",
            ),
            ("LANG", "en_US.UTF-8"),
            ("TERM", "xterm-256color"),
        ] {
            env.set(k, v);
        }
        LinuxShell {
            vfs,
            cwd: home,
            boot_ms: clock() - (9 + h % 30) * DAY_MS - (h % 80_000) * 1000,
            user,
            host,
            ip,
            cols: 80,
            env,
            history: Vec::new(),
            role,
            pending: VecDeque::new(),
            clock,
        }
    }

    fn display_cwd(&self) -> String {
        let home = self.env.get("HOME");
        if self.cwd == home {
            "~".into()
        } else if let Some(rest) = self.cwd.strip_prefix(&format!("{home}/")) {
            format!("~/{rest}")
        } else {
            self.cwd.clone()
        }
    }

    fn abs(&self, p: &str) -> String {
        match p.strip_prefix('~') {
            Some(rest) => normalize(&self.cwd, &format!("{}{rest}", self.env.get("HOME"))),
            None => normalize(&self.cwd, p),
        }
    }

    /// Expand `*` and `?` against the filesystem; other words stay as is.
    fn glob(&self, fs: &Vfs, word: &str) -> Vec<String> {
        if !word.contains(['*', '?']) {
            return vec![word.into()];
        }
        let full = if word.contains('/') {
            word.to_string()
        } else {
            format!("./{word}")
        };
        let (dir, name) = split(&full);
        let Some(names) = fs.names(&self.abs(&dir)) else {
            return vec![word.into()];
        };
        let pat: Vec<char> = name.chars().collect();
        let mut hits: Vec<String> = names
            .into_iter()
            .map(|(n, _)| n)
            .filter(|n| {
                wild(&pat, &n.chars().collect::<Vec<_>>())
                    && (!n.starts_with('.') || name.starts_with('.'))
            })
            .collect();
        hits.sort();
        let prefix = if word.contains('/') {
            format!("{}/", dir.trim_end_matches('/'))
        } else {
            String::new()
        };
        if hits.is_empty() {
            vec![word.into()]
        } else {
            hits.into_iter().map(|h| format!("{prefix}{h}")).collect()
        }
    }

    fn drive(&mut self, mut ok: bool) -> Run {
        let mut out = String::new();
        while let Some(seg) = self.pending.pop_front() {
            if seg.and_then && !ok {
                continue;
            }
            if seg.tokens.is_empty() {
                continue;
            }
            let r = self.pipeline(seg.tokens);
            out.push_str(&r.output);
            if r.exit {
                self.pending.clear();
                return Run {
                    output: out,
                    job: None,
                    exit: true,
                };
            }
            if r.job.is_some() {
                return Run {
                    output: out,
                    job: r.job,
                    exit: false,
                };
            }
            ok = r.ok;
        }
        Run {
            output: out,
            job: None,
            exit: false,
        }
    }

    fn pipeline(&mut self, tokens: Vec<Tok>) -> PipeResult {
        let fail = |msg: &str| PipeResult {
            output: msg.into(),
            ok: false,
            job: None,
            exit: false,
        };
        let mut stages: Vec<Vec<String>> = vec![vec![]];
        let mut redirect: Option<(String, bool)> = None;
        let mut it = tokens.into_iter();
        while let Some(t) = it.next() {
            match t {
                Tok::Word(w) => stages.last_mut().unwrap().push(w),
                Tok::Pipe => stages.push(vec![]),
                op => match it.next() {
                    Some(Tok::Word(target)) => redirect = Some((target, op == Tok::Append)),
                    _ => return fail("bash: syntax error near unexpected token `newline'\n"),
                },
            }
        }
        if stages.iter().any(Vec::is_empty) {
            return fail("bash: syntax error near unexpected token `|'\n");
        }
        for st in &mut stages {
            if st[0] == "sudo" && st.len() > 1 {
                st.remove(0);
            }
        }
        let first = &stages[0];
        let streaming = matches!(first[0].as_str(), "ping" | "traceroute" | "journalctl")
            || (first[0] == "tail" && first.iter().any(|a| a == "-f"));
        if stages.len() == 1 && redirect.is_none() && streaming {
            let (output, job) = self.stream(&first.clone());
            self.env.set("?", "0");
            return PipeResult {
                output,
                ok: true,
                job,
                exit: false,
            };
        }

        let vfs = Arc::clone(&self.vfs);
        let mut fs = vfs.lock();
        let mut output = String::new();
        let mut failed = false;
        let mut exit = false;
        for (i, argv) in stages.iter().enumerate() {
            let args: Vec<String> = argv[1..]
                .iter()
                .flat_map(|a| {
                    if a.starts_with('-') {
                        vec![a.clone()]
                    } else {
                        self.glob(&fs, a)
                    }
                })
                .collect();
            let input = if i == 0 { None } else { Some(output.as_str()) };
            match self.exec(&mut fs, &argv[0], &args, input) {
                Ok(Out::Text(o)) => output = o,
                Ok(Out::Exit) => {
                    exit = true;
                    output.clear();
                    break;
                }
                Err(e) => {
                    failed = true;
                    output = e;
                    break;
                }
            }
        }
        self.env.set("?", if failed { "1" } else { "0" });
        if let Some((path, append)) = redirect
            && !failed
            && !exit
        {
            let p = self.abs(&path);
            if !output.is_empty() && !output.ends_with('\n') {
                output.push('\n');
            }
            output = match fs.write(&p, output.as_bytes(), &self.user, 0o644, append) {
                Ok(()) => String::new(),
                Err(e) => format!("bash: {e}"),
            };
        }
        if !output.is_empty() && !output.ends_with('\n') {
            output.push('\n');
        }
        PipeResult {
            output,
            ok: !failed,
            job: None,
            exit,
        }
    }

    fn read_file(&self, fs: &Vfs, cmd: &str, p: &str) -> Result<String, String> {
        match fs.stat(&self.abs(p)) {
            None => Err(format!("{cmd}: {p}: No such file or directory")),
            Some(Node {
                kind: Kind::Dir(_), ..
            }) => Err(format!("{cmd}: {p}: Is a directory")),
            Some(Node {
                kind: Kind::File(d),
                ..
            }) => {
                if d.contains(&0) {
                    Err(format!("{cmd}: {p}: binary file"))
                } else {
                    Ok(String::from_utf8_lossy(d).into_owned())
                }
            }
            Some(_) => Ok(String::new()),
        }
    }

    fn exec(
        &mut self,
        fs: &mut Vfs,
        cmd: &str,
        args: &[String],
        input: Option<&str>,
    ) -> Result<Out, String> {
        let (flags, rest) = split_flags(args);
        let fail = |msg: String| -> Result<Out, String> { Err(format!("{cmd}: {msg}")) };
        let text = |o: String| Ok(Out::Text(o));
        let text_of = |me: &Self, fs: &Vfs| -> Result<String, String> {
            match input {
                Some(i) => Ok(i.to_string()),
                None => match rest.last() {
                    Some(f) => me.read_file(fs, cmd, f),
                    None => Ok(String::new()),
                },
            }
        };
        match cmd {
            "help" => text(format!(
                "{} — commands: {}\nPipes (|) into grep/head/tail/wc/sort, and > / >> redirects work. Tab completes. Ctrl+C stops ping/tail -f.",
                sgr("1", "Simulated Linux shell"),
                COMMAND_NAMES.join(" ")
            )),
            "pwd" => text(self.cwd.clone()),
            "cd" => {
                let target = match rest.first().map(String::as_str) {
                    Some("-") => {
                        let old = self.env.get("OLDPWD");
                        if old.is_empty() { self.cwd.clone() } else { old.to_string() }
                    }
                    Some(p) => self.abs(p),
                    None => self.abs("~"),
                };
                let shown = rest.first().cloned().unwrap_or_default();
                match fs.stat(&target) {
                    None => fail(format!("{shown}: No such file or directory")),
                    Some(n) if !n.is_dir() => fail(format!("{shown}: Not a directory")),
                    Some(_) => {
                        let old = std::mem::replace(&mut self.cwd, target.clone());
                        self.env.set("OLDPWD", &old);
                        self.env.set("PWD", &target);
                        text(String::new())
                    }
                }
            }
            "ls" | "ll" => {
                let mut a: Vec<String> = if cmd == "ll" { vec!["-alF".into()] } else { vec![] };
                a.extend_from_slice(args);
                text(self.ls(fs, &a))
            }
            "cat" => {
                if input.is_some() && rest.is_empty() {
                    return text(input.unwrap_or_default().to_string());
                }
                let mut out = String::new();
                for p in &rest {
                    out.push_str(&self.read_file(fs, cmd, p)?);
                }
                text(out)
            }
            "echo" => text(args.iter().filter(|a| *a != "-n").cloned().collect::<Vec<_>>().join(" ")),
            "touch" => {
                for p in &rest {
                    let abs = self.abs(p);
                    match fs.get_mut(&abs) {
                        Some(n) => n.mtime = (self.clock)(),
                        None => {
                            if let Err(e) = fs.write(&abs, b"", &self.user, 0o644, false) {
                                return fail(format!("cannot touch '{p}': {}", e.rsplit(": ").next().unwrap_or(&e)));
                            }
                        }
                    }
                }
                text(String::new())
            }
            "mkdir" => {
                for p in &rest {
                    let abs = self.abs(p);
                    let r = if flags.contains(&'p') {
                        fs.mkdir_p(&abs, &self.user)
                    } else {
                        fs.mkdir(&abs, &self.user, 0o755)
                    };
                    if let Err(e) = r {
                        return fail(e.replace(&abs, p));
                    }
                }
                text(String::new())
            }
            "rmdir" => {
                for p in &rest {
                    let abs = self.abs(p);
                    match fs.get(&abs, false) {
                        None => return fail(format!("failed to remove '{p}': No such file or directory")),
                        Some(Node { kind: Kind::Dir(c), .. }) if !c.is_empty() => {
                            return fail(format!("failed to remove '{p}': Directory not empty"));
                        }
                        Some(Node { kind: Kind::Dir(_), .. }) => {
                            let _ = fs.remove(&abs, false);
                        }
                        Some(_) => return fail(format!("failed to remove '{p}': Not a directory")),
                    }
                }
                text(String::new())
            }
            "rm" => {
                let recursive = flags.contains(&'r') || flags.contains(&'R');
                for p in &rest {
                    let abs = self.abs(p);
                    match fs.get(&abs, false) {
                        None if flags.contains(&'f') => continue,
                        None => return fail(format!("cannot remove '{p}': No such file or directory")),
                        Some(n) if n.is_dir() && !recursive => {
                            return fail(format!("cannot remove '{p}': Is a directory"));
                        }
                        Some(_) => {
                            if let Err(e) = fs.remove(&abs, recursive) {
                                return fail(e.replace(&abs, p));
                            }
                        }
                    }
                }
                text(String::new())
            }
            "mv" | "cp" => {
                if rest.len() < 2 {
                    return fail("missing file operand".into());
                }
                let dest = self.abs(&rest[rest.len() - 1]);
                let dest_is_dir = fs.stat(&dest).is_some_and(Node::is_dir);
                for p in &rest[..rest.len() - 1] {
                    let src = self.abs(p);
                    let target = if dest_is_dir { normalize(&dest, &split(&src).1) } else { dest.clone() };
                    if cmd == "mv" {
                        if let Err(e) = fs.rename(&src, &target) {
                            return fail(e.replace(&src, p));
                        }
                    } else {
                        let (data, mode) = match fs.stat(&src) {
                            Some(Node { kind: Kind::File(d), mode, .. }) => (d.clone(), *mode),
                            Some(_) => return fail(format!("-r not specified; omitting directory '{p}'")),
                            None => return fail(format!("cannot stat '{p}': No such file or directory")),
                        };
                        if let Err(e) = fs.write(&target, &data, &self.user, mode, false) {
                            return fail(e);
                        }
                    }
                }
                text(String::new())
            }
            "head" | "tail" => {
                let n_idx = args.iter().position(|a| a == "-n");
                let numeric = args.iter().find(|a| a.len() > 1 && a.starts_with('-') && a[1..].chars().all(|c| c.is_ascii_digit()));
                let n: usize = match (n_idx, numeric) {
                    (Some(i), _) => args.get(i + 1).and_then(|v| v.parse().ok()).unwrap_or(10),
                    (None, Some(v)) => v[1..].parse().unwrap_or(10),
                    _ => 10,
                };
                let count_arg = n_idx.and_then(|i| args.get(i + 1));
                let files: Vec<&String> = rest.iter().filter(|a| Some(*a) != count_arg && !a.starts_with('-')).collect();
                let body = match (input, files.last()) {
                    (Some(i), _) => i.to_string(),
                    (None, Some(f)) => self.read_file(fs, cmd, f)?,
                    _ => String::new(),
                };
                let lines = lines_of(&body);
                let pick = if cmd == "head" { &lines[..n.min(lines.len())] } else { &lines[lines.len().saturating_sub(n)..] };
                text(pick.join("\n"))
            }
            "wc" => {
                let t = text_of(self, fs)?;
                let lines = t.matches('\n').count() + usize::from(!t.is_empty() && !t.ends_with('\n'));
                if flags.contains(&'l') {
                    return text(lines.to_string());
                }
                text(format!("{lines:>7} {:>7} {:>7}", t.split_whitespace().count(), t.len()))
            }
            "sort" => {
                let t = text_of(self, fs)?;
                let mut v: Vec<&str> = t.split('\n').filter(|l| !l.is_empty()).collect();
                v.sort();
                if flags.contains(&'r') {
                    v.reverse();
                }
                text(v.join("\n"))
            }
            "uniq" => {
                let t = text_of(self, fs)?;
                let mut out: Vec<&str> = Vec::new();
                for l in t.split('\n') {
                    if out.last() != Some(&l) {
                        out.push(l);
                    }
                }
                text(out.join("\n"))
            }
            "grep" => self.grep(fs, &flags, &rest, input),
            "whoami" => text(self.user.clone()),
            "id" => {
                let u = &self.user;
                text(format!("uid=1000({u}) gid=1000({u}) groups=1000({u}),27(sudo),100(users)"))
            }
            "hostname" => text(self.host.clone()),
            "uname" => text(if flags.contains(&'a') {
                format!("Linux {} 6.8.0-45-generic #45-Ubuntu SMP PREEMPT_DYNAMIC x86_64 x86_64 x86_64 GNU/Linux", self.host)
            } else if flags.contains(&'r') {
                "6.8.0-45-generic".into()
            } else {
                "Linux".into()
            }),
            "date" => text(format!("{} UTC", civil((self.clock)()).rfc())),
            "uptime" => {
                let now = (self.clock)();
                let up = (now - self.boot_ms) / 60_000;
                let l = f64::from(hash(&self.host) % 40) / 100.0;
                text(format!(
                    " {} up {} days, {}:{:02},  2 users,  load average: {l:.2}, {:.2}, {:.2}",
                    civil(now).time(),
                    up / 1440,
                    up % 1440 / 60,
                    up % 60,
                    l + 0.04,
                    l + 0.09
                ))
            }
            "df" => text(
                [
                    "Filesystem      Size  Used Avail Use% Mounted on",
                    "tmpfs           794M  1.4M  793M   1% /run",
                    "/dev/sda2        78G   31G   44G  42% /",
                    "/dev/sda1       511M  6.1M  505M   2% /boot/efi",
                    if self.role == Role::Db {
                        "/dev/sdb1       200G  118G   72G  63% /var/lib/postgresql"
                    } else {
                        "tmpfs           3.9G     0  3.9G   0% /dev/shm"
                    },
                ]
                .join("\n"),
            ),
            "free" => text(
                [
                    "               total        used        free      shared  buff/cache   available",
                    "Mem:            7936        2310        3105          12        2520        5391",
                    "Swap:           2047           0        2047",
                ]
                .join("\n"),
            ),
            "ps" => text(self.ps(flags.contains(&'a') || flags.contains(&'e') || flags.contains(&'x') || args.iter().any(|a| a == "aux"))),
            "top" => text(self.top()),
            "ip" => text(self.ip_cmd(args)),
            "ss" | "netstat" => text(self.ss()),
            "systemctl" => self.systemctl(args).map(Out::Text),
            "history" => text(
                self.history
                    .iter()
                    .enumerate()
                    .map(|(i, h)| format!("{:>5}  {h}", i + 1))
                    .collect::<Vec<_>>()
                    .join("\n"),
            ),
            "env" => text(
                self.env
                    .0
                    .iter()
                    .filter(|(k, _)| k.starts_with(|c: char| c.is_ascii_uppercase()))
                    .map(|(k, v)| format!("{k}={v}"))
                    .collect::<Vec<_>>()
                    .join("\n"),
            ),
            "which" => text(
                rest.iter()
                    .filter(|r| COMMAND_NAMES.contains(&r.as_str()))
                    .map(|r| format!("/usr/bin/{r}"))
                    .collect::<Vec<_>>()
                    .join("\n"),
            ),
            "du" => {
                let size = if flags.contains(&'h') { "48K" } else { "48" };
                let v: Vec<String> = rest.iter().map(|p| format!("{size}\t{p}")).collect();
                text(if v.is_empty() { "48K\t.".into() } else { v.join("\n") })
            }
            // In a pipe or a redirect these run to completion at once (§10.13).
            "ping" => self.ping_once(fs, args).map(Out::Text),
            "traceroute" => self.traceroute_once(fs, &rest),
            "journalctl" => {
                let log = fs.read("/var/log/syslog").map(|d| String::from_utf8_lossy(d).into_owned()).unwrap_or_default();
                let lines = lines_of(&log);
                text(lines[lines.len().saturating_sub(10)..].join("\n"))
            }
            "clear" => text(CLEAR.into()),
            "exit" | "logout" => Ok(Out::Exit),
            "vim" | "vi" | "nano" | "less" | "more" => {
                text(format!("{cmd}: full-screen programs are not available in the simulator (use cat / echo >)"))
            }
            "curl" | "wget" | "ssh" | "scp" => text(format!("{cmd}: networking tools are disabled in simulated sessions")),
            _ => Err(format!("{cmd}: command not found")),
        }
    }

    fn grep(
        &self,
        fs: &Vfs,
        flags: &BTreeSet<char>,
        rest: &[String],
        input: Option<&str>,
    ) -> Result<Out, String> {
        let Some(pattern) = rest.first() else {
            return Err("grep: usage: grep [-ivcn] pattern [file...]".into());
        };
        let re = regex::RegexBuilder::new(pattern)
            .case_insensitive(flags.contains(&'i'))
            .size_limit(1 << 20)
            .build()
            .map_err(|_| "grep: invalid regular expression".to_string())?;
        let files = &rest[1..];
        let sources: Vec<(Option<&str>, String)> = match input {
            Some(i) if files.is_empty() => vec![(None, i.to_string())],
            _ if files.is_empty() => vec![(None, String::new())],
            _ => {
                let mut v = Vec::new();
                for f in files {
                    v.push((Some(f.as_str()), self.read_file(fs, "grep", f)?));
                }
                v
            }
        };
        let multi = sources.len() > 1;
        let (invert, number, count) = (
            flags.contains(&'v'),
            flags.contains(&'n'),
            flags.contains(&'c'),
        );
        let mut out = Vec::new();
        for (name, body) in &sources {
            let prefix = match name {
                Some(n) if multi => format!("{}:", sgr("35", n)),
                _ => String::new(),
            };
            let hits: Vec<(usize, &str)> = lines_of(body)
                .into_iter()
                .enumerate()
                .filter(|(_, l)| re.is_match(&visible(l)) != invert)
                .collect();
            if count {
                out.push(format!("{prefix}{}", hits.len()));
                continue;
            }
            for (i, l) in hits {
                let num = if number {
                    format!("{}:", sgr("32", &(i + 1).to_string()))
                } else {
                    String::new()
                };
                let body = if invert {
                    l.to_string()
                } else {
                    re.replace_all(l, |c: &regex::Captures| sgr("1;31", &c[0]))
                        .into_owned()
                };
                out.push(format!("{prefix}{num}{body}"));
            }
        }
        Ok(Out::Text(out.join("\n")))
    }

    fn ls(&self, fs: &Vfs, args: &[String]) -> String {
        let (flags, _) = split_flags(args);
        let is_flag = |a: &str| {
            a.len() > 1 && a.starts_with('-') && a[1..].chars().all(|c| c.is_ascii_alphabetic())
        };
        let mut paths: Vec<String> = args
            .iter()
            .filter(|a| !is_flag(a))
            .flat_map(|a| self.glob(fs, a))
            .collect();
        if paths.is_empty() {
            paths.push(".".into());
        }
        let long = flags.contains(&'l');
        let mut errors = Vec::new();
        let mut files: Vec<(String, &Node)> = Vec::new();
        let mut dirs: Vec<(String, Vec<(String, &Node)>)> = Vec::new();
        for p in &paths {
            let abs = self.abs(p);
            let Some(node) = fs.get(&abs, false) else {
                errors.push(format!(
                    "ls: cannot access '{p}': No such file or directory"
                ));
                continue;
            };
            let resolved = if matches!(node.kind, Kind::Link(_)) && !long {
                fs.get(&abs, true)
            } else {
                Some(node)
            };
            match resolved {
                Some(
                    r @ Node {
                        kind: Kind::Dir(children),
                        ..
                    },
                ) if !flags.contains(&'d') => {
                    let mut kids: Vec<(String, &Node)> = children
                        .iter()
                        .filter(|(n, _)| flags.contains(&'a') || !n.starts_with('.'))
                        .map(|(n, c)| (n.clone(), c))
                        .collect();
                    if flags.contains(&'a') {
                        kids.push((".".into(), r));
                        kids.push(("..".into(), r));
                    }
                    kids.sort_by_key(|(n, _)| n.to_lowercase());
                    dirs.push((p.clone(), kids));
                }
                _ => {
                    let name = split(&abs).1;
                    files.push((if name.is_empty() { p.clone() } else { name }, node));
                }
            }
        }
        let render = |items: &[(String, &Node)]| {
            if long {
                self.long_list(fs, items, flags.contains(&'h'))
            } else {
                self.columns(items)
            }
        };
        let mut blocks = Vec::new();
        if !files.is_empty() {
            blocks.push(render(&files));
        }
        for (p, kids) in &dirs {
            let mut b = String::new();
            if paths.len() > 1 {
                b.push_str(&format!("{p}:\n"));
            }
            if long {
                b.push_str(&format!("total {}\n", kids.len() * 4));
            }
            b.push_str(&render(kids));
            blocks.push(b);
        }
        let body = blocks
            .into_iter()
            .filter(|b| !b.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n");
        errors
            .into_iter()
            .chain(Some(body).filter(|b| !b.is_empty()))
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn color_name(name: &str, node: &Node) -> String {
        match &node.kind {
            Kind::Dir(_) => sgr("1;34", name),
            Kind::Link(_) => sgr("1;36", name),
            _ if [".tar", ".gz", ".tgz", ".zip", ".bz2", ".xz"]
                .iter()
                .any(|e| name.ends_with(e)) =>
            {
                sgr("1;31", name)
            }
            _ if node.mode & 0o111 != 0 => sgr("1;32", name),
            _ => name.to_string(),
        }
    }

    fn columns(&self, items: &[(String, &Node)]) -> String {
        if items.is_empty() {
            return String::new();
        }
        let width = items
            .iter()
            .map(|(n, _)| n.chars().count())
            .max()
            .unwrap_or(0)
            + 2;
        let cols = (self.cols / width).max(1);
        let rows = items.len().div_ceil(cols);
        let mut lines = Vec::new();
        for r in 0..rows {
            let mut line = String::new();
            for c in 0..cols {
                if let Some((n, node)) = items.get(c * rows + r) {
                    line.push_str(&Self::color_name(n, node));
                    line.push_str(&" ".repeat(width - n.chars().count()));
                }
            }
            lines.push(line.trim_end().to_string());
        }
        lines.join("\n")
    }

    fn long_list(&self, fs: &Vfs, items: &[(String, &Node)], human_sizes: bool) -> String {
        let sizes: Vec<String> = items
            .iter()
            .map(|(_, n)| {
                if human_sizes {
                    human(fs.size(n))
                } else {
                    fs.size(n).to_string()
                }
            })
            .collect();
        let sw = sizes.iter().map(String::len).max().unwrap_or(1);
        let now = (self.clock)();
        items
            .iter()
            .zip(&sizes)
            .map(|((name, node), size)| {
                let mode = facterm_core::files::mode_string(
                    node.mode,
                    node.is_dir(),
                    matches!(node.kind, Kind::Link(_)),
                );
                let d = civil(node.mtime);
                let when = if now - node.mtime < 180 * DAY_MS {
                    format!("{} {:>2} {:02}:{:02}", d.month_name(), d.day, d.hour, d.min)
                } else {
                    format!("{} {:>2}  {}", d.month_name(), d.day, d.year)
                };
                let nlink = match &node.kind {
                    Kind::Dir(c) => 2 + c.values().filter(|x| x.is_dir()).count(),
                    _ => 1,
                };
                let link = match &node.kind {
                    Kind::Link(t) => format!(" -> {t}"),
                    _ => String::new(),
                };
                format!(
                    "{mode} {nlink:>2} {:<6} {:<6} {size:>sw$} {when} {}{link}",
                    node.owner,
                    node.owner,
                    Self::color_name(name, node)
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn ps(&self, all: bool) -> String {
        let u = self.user.as_str();
        let sshd = format!("sshd: {u}@pts/0");
        let mut rows: Vec<(&str, u32, f64, f64, &str, &str)> = vec![
            ("root", 1, 0.0, 0.3, "S", "/sbin/init splash"),
            ("root", 455, 0.0, 0.2, "Ss", "/lib/systemd/systemd-resolved"),
            (
                "root",
                812,
                0.0,
                0.1,
                "Ss",
                "sshd: /usr/sbin/sshd -D [listener]",
            ),
            ("root", 910, 0.0, 0.0, "Ss", "/usr/sbin/cron -f"),
        ];
        if self.role == Role::Web {
            rows.push((
                "root",
                701,
                0.0,
                0.1,
                "Ss",
                "nginx: master process /usr/sbin/nginx",
            ));
            rows.push(("www-data", 702, 0.2, 0.4, "S", "nginx: worker process"));
        }
        if self.role == Role::Db {
            rows.push((
                "postgres",
                941,
                0.4,
                2.1,
                "Ss",
                "/usr/lib/postgresql/16/bin/postgres -D /var/lib/postgresql/16/main",
            ));
            rows.push(("postgres", 977, 0.1, 0.6, "Ss", "postgres: checkpointer"));
        }
        rows.push((u, 2201, 0.0, 0.1, "Ss", &sshd));
        rows.push((u, 2210, 0.0, 0.1, "Ss", "-bash"));
        rows.push((u, 2999, 0.0, 0.0, "R+", "ps aux"));
        let mut out = vec![
            "USER         PID %CPU %MEM    VSZ   RSS TTY      STAT START   TIME COMMAND"
                .to_string(),
        ];
        for (user, pid, cpu, mem, stat, command) in rows {
            if !all && user != u {
                continue;
            }
            out.push(format!(
                "{user:<10} {pid:>5} {cpu:>4.1} {mem:>4.1} {:>6} {:>5} ?        {stat:<4} Oct12   0:0{} {command}",
                12_000 + pid * 7,
                3200 + pid * 3,
                pid % 9
            ));
        }
        out.join("\n")
    }

    fn top(&self) -> String {
        let now = (self.clock)();
        let l = f64::from(hash(&self.host) % 40) / 100.0;
        [
            format!(
                "top - {} up {} days,  2 users,  load average: {l:.2}, {:.2}, {:.2}",
                civil(now).time(),
                (now - self.boot_ms) / DAY_MS,
                l + 0.04,
                l + 0.09
            ),
            "Tasks: 112 total,   1 running, 111 sleeping,   0 stopped,   0 zombie".into(),
            "%Cpu(s):  2.3 us,  0.7 sy,  0.0 ni, 96.8 id,  0.1 wa,  0.0 hi,  0.1 si,  0.0 st".into(),
            "MiB Mem :   7936.0 total,   3105.2 free,   2310.4 used,   2520.4 buff/cache".into(),
            "MiB Swap:   2048.0 total,   2047.0 free,      0.0 used.   5391.2 avail Mem".into(),
            String::new(),
            sgr("7", "    PID USER      PR  NI    VIRT    RES    SHR S  %CPU  %MEM     TIME+ COMMAND            "),
            if self.role == Role::Db {
                "    941 postgres  20   0  214312  58120  52044 S   0.7   0.7   2:31.08 postgres".into()
            } else {
                "    702 www-data  20   0   55212   6120   4420 S   0.3   0.1   0:12.40 nginx".into()
            },
            "    812 root      20   0   15440   9020   7520 S   0.0   0.1   0:01.12 sshd".into(),
            "      1 root      20   0  167340  12900   8420 S   0.0   0.2   0:08.77 systemd".into(),
        ]
        .join("\n")
    }

    fn net_prefix(&self) -> &str {
        &self.ip[..self.ip.rfind('.').unwrap_or(self.ip.len())]
    }

    fn ip_cmd(&self, args: &[String]) -> String {
        let sub = args.first().map(String::as_str).unwrap_or("a");
        let net = self.net_prefix();
        if sub.starts_with('r') {
            return format!(
                "default via {net}.1 dev eth0 proto static\n{net}.0/24 dev eth0 proto kernel scope link src {}",
                self.ip
            );
        }
        let h = format!("{:06x}", hash(&self.host) % 0xff_ffff);
        let mac = format!("52:54:00:{}:{}:{}", &h[0..2], &h[2..4], &h[4..6]);
        [
            format!("1: {}: <LOOPBACK,UP,LOWER_UP> mtu 65536 qdisc noqueue state UNKNOWN group default qlen 1000", sgr("1", "lo")),
            "    link/loopback 00:00:00:00:00:00 brd 00:00:00:00:00:00".into(),
            "    inet 127.0.0.1/8 scope host lo".into(),
            format!(
                "2: {}: <BROADCAST,MULTICAST,UP,LOWER_UP> mtu 1500 qdisc fq_codel state UP group default qlen 1000",
                sgr("1", "eth0")
            ),
            format!("    link/ether {mac} brd ff:ff:ff:ff:ff:ff"),
            format!("    inet {}/24 brd {net}.255 scope global eth0", self.ip),
        ]
        .join("\n")
    }

    fn ss(&self) -> String {
        let mut ports = vec![("sshd", 22u32)];
        if self.role == Role::Web {
            ports.extend([("nginx", 80), ("nginx", 443)]);
        }
        if self.role == Role::Db {
            ports.push(("postgres", 5432));
        }
        let mut out = vec![
            "Netid State  Recv-Q Send-Q Local Address:Port  Peer Address:Port Process".to_string(),
        ];
        for (p, port) in ports {
            out.push(format!(
                "tcp   LISTEN 0      128          0.0.0.0:{port:<5}      0.0.0.0:*     users:((\"{p}\",pid={},fd=3))",
                700 + port % 300
            ));
        }
        out.push(format!(
            "tcp   ESTAB  0      0        {}:22     10.20.0.50:51522 users:((\"sshd\",pid=2201,fd=4))",
            self.ip
        ));
        out.join("\n")
    }

    fn services(&self) -> Vec<&'static str> {
        let mut v = vec!["ssh", "cron", "systemd-resolved"];
        match self.role {
            Role::Web => v.push("nginx"),
            Role::Db => v.push("postgresql"),
            Role::Generic => {}
        }
        v
    }

    fn systemctl(&self, args: &[String]) -> Result<String, String> {
        let verb = args.first().map(String::as_str);
        let unit = args
            .get(1)
            .map(|u| u.trim_end_matches(".service"))
            .unwrap_or("");
        if verb.is_none() || verb == Some("list-units") {
            let mut out =
                vec!["UNIT                     LOAD   ACTIVE SUB     DESCRIPTION".to_string()];
            for s in self.services() {
                out.push(format!(
                    "{:<24} loaded active running {s}",
                    format!("{s}.service")
                ));
            }
            return Ok(out.join("\n"));
        }
        if unit.is_empty() {
            return Err("systemctl: missing unit name".into());
        }
        if !self.services().contains(&unit) {
            return Err(format!("Unit {unit}.service could not be found."));
        }
        if verb == Some("status") {
            let pid = 600 + hash(unit) % 400;
            let now = (self.clock)();
            return Ok([
                format!("{} {unit}.service - {unit} service", sgr("1;32", "●")),
                format!("     Loaded: loaded (/lib/systemd/system/{unit}.service; enabled; preset: enabled)"),
                format!(
                    "     Active: {} since {}; {} days ago",
                    sgr("1;32", "active (running)"),
                    civil(self.boot_ms + 60_000).rfc(),
                    (now - self.boot_ms) / DAY_MS
                ),
                format!("   Main PID: {pid} ({unit})"),
                "      Tasks: 3 (limit: 4557)".into(),
                "     Memory: 8.2M".into(),
                format!("     CGroup: /system.slice/{unit}.service"),
                format!("             └─{pid} {unit}"),
            ]
            .join("\n"));
        }
        Ok(String::new())
    }

    // ---- ping / traceroute / tail -f ------------------------------------

    fn resolve_host(fs: &Vfs, target: &str) -> Option<String> {
        if is_ipv4(target) {
            return Some(target.into());
        }
        if target == "localhost" {
            return Some("127.0.0.1".into());
        }
        let hosts = fs
            .read("/etc/hosts")
            .map(|d| String::from_utf8_lossy(d).into_owned())
            .unwrap_or_default();
        hosts.lines().find_map(|l| {
            let mut parts = l.split_whitespace();
            let addr = parts.next()?;
            parts.any(|n| n == target).then(|| addr.to_string())
        })
    }

    /// (count, target) from ping arguments.
    fn ping_args(args: &[String]) -> (Option<u32>, Option<String>) {
        let c = args.iter().position(|a| a == "-c");
        let count = c.and_then(|i| args.get(i + 1)).and_then(|v| v.parse().ok());
        let target = args
            .iter()
            .enumerate()
            .filter(|(i, a)| !a.starts_with('-') && c.is_none_or(|ci| *i != ci + 1))
            .map(|(_, a)| a.clone())
            .next_back();
        (count, target)
    }

    fn ping_job(&self, fs: &Vfs, args: &[String]) -> Result<(String, PingJob), String> {
        let (count, target) = Self::ping_args(args);
        let target = target.ok_or("ping: usage error: Destination address required")?;
        let addr = Self::resolve_host(fs, &target)
            .ok_or_else(|| format!("ping: {target}: Name or service not known"))?;
        let local = addr.starts_with("10.20.") || addr.starts_with("127.");
        let job = PingJob {
            label: if target == addr {
                addr.clone()
            } else {
                format!("{target} ({addr})")
            },
            header: format!("PING {target} ({addr}) 56(84) bytes of data.\n"),
            base: if local {
                0.35
            } else {
                f64::from(14 + hash(&addr) % 20)
            },
            ttl: if local { 64 } else { 57 },
            target,
            count,
            times: Vec::new(),
            rng: u64::from(hash(&addr)) | 1,
        };
        Ok((job.header.clone(), job))
    }

    /// Ping to completion (pipes and redirects): `-c` or 4 packets.
    fn ping_once(&self, fs: &Vfs, args: &[String]) -> Result<String, String> {
        let (_, mut job) = self.ping_job(fs, args)?;
        job.count = Some(job.count.unwrap_or(4).clamp(1, 100));
        let mut out = job.header.clone();
        loop {
            match job.tick() {
                Tick::More(s) => out.push_str(&s),
                Tick::Done(s) => {
                    out.push_str(&s);
                    return Ok(out);
                }
            }
        }
    }

    fn trace_hops(&self, fs: &Vfs, args: &[String]) -> Result<(String, Vec<String>), String> {
        let target = args.iter().find(|a| !a.starts_with('-'));
        let addr = target.and_then(|t| Self::resolve_host(fs, t));
        let (Some(target), Some(addr)) = (target, addr) else {
            return Err(format!(
                "traceroute: unknown host {}",
                target.map(String::as_str).unwrap_or("")
            ));
        };
        let hops = vec![
            format!("{}.1", self.net_prefix()),
            "10.20.255.1".into(),
            "198.51.100.1".into(),
            "203.0.113.17".into(),
            addr.clone(),
        ];
        Ok((
            format!("traceroute to {target} ({addr}), 30 hops max, 60 byte packets\n"),
            hops,
        ))
    }

    fn traceroute_once(&self, fs: &Vfs, args: &[String]) -> Result<Out, String> {
        let (header, hops) = self.trace_hops(fs, args)?;
        let mut job = TraceJob { hops, n: 0, rng: 7 };
        let mut out = header;
        loop {
            match job.tick() {
                Tick::More(s) => out.push_str(&s),
                Tick::Done(s) => {
                    out.push_str(&s);
                    return Ok(Out::Text(out));
                }
            }
        }
    }

    fn stream(&self, argv: &[String]) -> (String, Option<Box<dyn Job>>) {
        let args = &argv[1..];
        let vfs = Arc::clone(&self.vfs);
        let fs = vfs.lock();
        match argv[0].as_str() {
            "ping" => match self.ping_job(&fs, args) {
                Err(e) => (format!("{e}\n"), None),
                Ok((header, mut job)) => {
                    let first = match job.tick() {
                        Tick::More(s) => s,
                        Tick::Done(s) => return (format!("{header}{s}"), None),
                    };
                    (format!("{header}{first}"), Some(Box::new(job)))
                }
            },
            "traceroute" => match self.trace_hops(&fs, args) {
                Err(e) => (format!("{e}\n"), None),
                Ok((header, hops)) => (header, Some(Box::new(TraceJob { hops, n: 0, rng: 7 }))),
            },
            cmd => {
                // tail -f FILE, journalctl [-f]
                let file = args
                    .iter()
                    .find(|a| !a.starts_with('-'))
                    .cloned()
                    .unwrap_or("/var/log/syslog".into());
                let path = if cmd == "tail" {
                    self.abs(&file)
                } else {
                    "/var/log/syslog".into()
                };
                let Ok(data) = fs.read(&path) else {
                    return (
                        format!(
                            "tail: cannot open '{file}' for reading: No such file or directory\n"
                        ),
                        None,
                    );
                };
                let text = String::from_utf8_lossy(data).into_owned();
                let lines: Vec<&str> = text.split('\n').filter(|l| !l.is_empty()).collect();
                let out = format!("{}\n", lines[lines.len().saturating_sub(10)..].join("\n"));
                (
                    out,
                    Some(Box::new(FollowJob {
                        host: self.host.clone(),
                        n: 0,
                        clock: self.clock,
                    })),
                )
            }
        }
    }
}

enum Out {
    Text(String),
    Exit,
}

struct PingJob {
    header: String,
    label: String,
    target: String,
    base: f64,
    ttl: u32,
    count: Option<u32>,
    times: Vec<f64>,
    rng: u64,
}

impl PingJob {
    fn rand(&mut self) -> f64 {
        self.rng = self
            .rng
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.rng >> 11) as f64 / (1u64 << 53) as f64
    }

    fn summary(&self) -> String {
        let n = self.times.len();
        let mut s = format!(
            "\n--- {} ping statistics ---\n{n} packets transmitted, {n} received, 0% packet loss, time {}ms\n",
            self.target,
            n.saturating_sub(1) * 1000
        );
        if n > 0 {
            let min = self.times.iter().copied().fold(f64::INFINITY, f64::min);
            let max = self.times.iter().copied().fold(0.0, f64::max);
            let avg = self.times.iter().sum::<f64>() / n as f64;
            s.push_str(&format!(
                "rtt min/avg/max/mdev = {min:.3}/{avg:.3}/{max:.3}/{:.3} ms\n",
                max - min
            ));
        }
        s
    }
}

impl Job for PingJob {
    fn interval(&self) -> Duration {
        Duration::from_secs(1)
    }

    fn tick(&mut self) -> Tick {
        let t = self.base * (0.9 + self.rand() * 0.25);
        self.times.push(t);
        let n = self.times.len();
        let line = format!(
            "64 bytes from {}: icmp_seq={n} ttl={} time={t:.3} ms\n",
            self.label, self.ttl
        );
        if self.count.is_some_and(|c| n as u32 >= c) {
            Tick::Done(line + &self.summary())
        } else {
            Tick::More(line)
        }
    }

    fn interrupt(&mut self) -> String {
        self.summary()
    }
}

struct TraceJob {
    hops: Vec<String>,
    n: usize,
    rng: u64,
}

impl Job for TraceJob {
    fn interval(&self) -> Duration {
        Duration::from_millis(450)
    }

    fn tick(&mut self) -> Tick {
        self.n += 1;
        let n = self.n;
        let mut t = || {
            self.rng = self
                .rng
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            format!(
                "{:.3}",
                n as f64 * 2.1 + (self.rng >> 40) as f64 / (1u64 << 24) as f64 * 1.5
            )
        };
        let line = format!(
            "{n:>2}  {}  {} ms  {} ms  {} ms\n",
            self.hops[n - 1],
            t(),
            t(),
            t()
        );
        if n >= self.hops.len() {
            Tick::Done(line)
        } else {
            Tick::More(line)
        }
    }

    fn interrupt(&mut self) -> String {
        String::new()
    }
}

struct FollowJob {
    host: String,
    n: usize,
    clock: fn() -> i64,
}

impl Job for FollowJob {
    fn interval(&self) -> Duration {
        Duration::from_millis(1100)
    }

    fn tick(&mut self) -> Tick {
        const LIVE: [&str; 5] = [
            "sshd[2300]: Connection closed by 10.20.0.50 port 51530 [preauth]",
            "kernel: [UFW BLOCK] IN=eth0 SRC=203.0.113.9 DPT=23 PROTO=TCP",
            "CRON[2410]: (root) CMD (run-parts /etc/cron.hourly)",
            "systemd[1]: Starting Daily apt download activities...",
            "sshd[2311]: Failed password for invalid user test from 198.51.100.23 port 40122 ssh2",
        ];
        self.n += 1;
        let d = civil((self.clock)());
        Tick::More(format!(
            "{} {:02} {} {} {}\n",
            d.month_name(),
            d.day,
            d.time(),
            self.host,
            LIVE[self.n % LIVE.len()]
        ))
    }

    fn interrupt(&mut self) -> String {
        String::new()
    }
}

impl Interpreter for LinuxShell {
    fn banner(&self) -> String {
        format!(
            "{}{}\n{}\n{}\n\nLast login: {} from 10.20.0.50\n",
            sgr("1;33", &format!("SIMULATED SESSION: {}", self.host)),
            sgr("2", " (no real network connection is made)"),
            sgr(
                "2",
                "Welcome to Ubuntu 24.04.1 LTS (GNU/Linux 6.8.0-45-generic x86_64)"
            ),
            sgr(
                "2",
                "Type 'help' for the commands this simulator understands."
            ),
            civil((self.clock)() - 5 * 3_600_000).rfc()
        )
    }

    fn prompt(&self) -> String {
        format!(
            "{}:{}{} ",
            sgr("1;32", &format!("{}@{}", self.user, self.host)),
            sgr("1;34", &self.display_cwd()),
            if self.user == "root" { "#" } else { "$" }
        )
    }

    fn run(&mut self, line: &str) -> Run {
        self.history.push(line.to_string());
        let all = tokenize(line, &self.env);
        let mut segs = vec![Segment {
            tokens: vec![],
            and_then: false,
        }];
        for t in &all {
            match t {
                Tok::Semi | Tok::And => segs.push(Segment {
                    tokens: vec![],
                    and_then: *t == Tok::And,
                }),
                t => segs.last_mut().unwrap().tokens.push(t.clone()),
            }
        }
        if segs[0].tokens.is_empty() && !all.is_empty() {
            return Run {
                output: format!(
                    "bash: syntax error near unexpected token `{}'\n",
                    op_text(&all[0])
                ),
                ..Run::default()
            };
        }
        self.pending = segs.into();
        self.drive(true)
    }

    fn resume(&mut self) -> Run {
        self.drive(true)
    }

    fn interrupt(&mut self) {
        self.pending.clear();
    }

    fn complete(&self, line: &str) -> (usize, Vec<String>) {
        let chars: Vec<char> = line.chars().collect();
        let start = chars.iter().rposition(|c| *c == ' ').map_or(0, |i| i + 1);
        let word: String = chars[start..].iter().collect();
        if start == 0 {
            return (
                start,
                COMMAND_NAMES
                    .iter()
                    .filter(|n| n.starts_with(&word))
                    .map(|s| s.to_string())
                    .collect(),
            );
        }
        let (dir_part, base) = match word.rfind('/') {
            Some(i) => (&word[..=i], &word[i + 1..]),
            None => ("", word.as_str()),
        };
        let fs = self.vfs.lock();
        let Some(names) = fs.names(&self.abs(if dir_part.is_empty() { "." } else { dir_part }))
        else {
            return (start, vec![]);
        };
        let mut options: Vec<String> = names
            .into_iter()
            .filter(|(n, _)| n.starts_with(base) && (base.starts_with('.') || !n.starts_with('.')))
            .map(|(n, dir)| format!("{dir_part}{n}{}", if dir { "/" } else { "" }))
            .collect();
        options.sort();
        (start, options)
    }

    fn set_size(&mut self, cols: usize) {
        if cols > 0 {
            self.cols = cols;
        }
    }

    fn vfs(&self) -> Option<SharedVfs> {
        Some(Arc::clone(&self.vfs))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 2026-11-28 12:34:56 UTC
    fn clock() -> i64 {
        1_795_869_296_000
    }

    fn shell(name: &str) -> LinuxShell {
        let vfs = Arc::new(parking_lot::Mutex::new(LinuxShell::seed(
            name,
            "10.20.0.11",
            "admin",
        )));
        LinuxShell::with_clock(name, "10.20.0.11", "admin", vfs, clock)
    }

    fn run(sh: &mut LinuxShell, line: &str) -> String {
        let r = sh.run(line);
        assert!(r.job.is_none(), "{line} started a job");
        visible(&r.output)
    }

    #[test]
    fn prompt_banner_and_identity() {
        let sh = shell("web-01");
        assert_eq!(visible(&sh.prompt()), "admin@web-01:~$ ");
        assert!(visible(&sh.banner()).contains("SIMULATED SESSION: web-01"));
        assert!(
            sh.banner()
                .contains("Last login: Sat, 28 Nov 2026 07:34:56")
        );
    }

    #[test]
    fn filesystem_commands() {
        let mut sh = shell("web-01");
        assert_eq!(run(&mut sh, "pwd"), "/home/admin\n");
        let ls = run(&mut sh, "ls");
        assert!(
            ls.contains("backups") && ls.contains("notes.txt") && !ls.contains(".bashrc"),
            "{ls}"
        );
        assert!(run(&mut sh, "ls -a").contains(".bashrc"));
        let long = run(&mut sh, "ls -l /opt/app");
        assert!(long.contains("current -> /opt/app/releases"), "{long}");
        assert!(long.starts_with("total 8\n"), "{long}");
        run(&mut sh, "mkdir -p a/b && cd a/b");
        assert_eq!(visible(&sh.prompt()), "admin@web-01:~/a/b$ ");
        run(&mut sh, "cd -");
        assert_eq!(run(&mut sh, "pwd"), "/home/admin\n");
        run(&mut sh, "echo hello > f.txt; echo more >> f.txt");
        assert_eq!(run(&mut sh, "cat f.txt"), "hello\nmore\n");
        run(&mut sh, "cp f.txt g.txt && touch h && rm f.txt");
        assert!(run(&mut sh, "cat f.txt").contains("No such file"));
        assert_eq!(run(&mut sh, "cat g.txt"), "hello\nmore\n");
        assert!(run(&mut sh, "rm a").contains("rm: cannot remove 'a': Is a directory"));
        run(&mut sh, "rm -r a");
        assert!(run(&mut sh, "ls a").contains("cannot access 'a'"));
        assert_eq!(
            run(&mut sh, "ls *.txt"),
            "g.txt      notes.txt\n",
            "columns padded to the widest name"
        );
        assert!(run(&mut sh, "cd /etc/hostname").contains("Not a directory"));
        assert!(run(&mut sh, "cat ~/backups").contains("Is a directory"));
        assert_eq!(run(&mut sh, "cd /var/log && pwd"), "/var/log\n");
    }

    #[test]
    fn text_commands_and_pipes() {
        let mut sh = shell("web-01");
        assert_eq!(
            run(&mut sh, "cat /etc/hosts | grep web"),
            "10.20.0.11\tweb-01\n"
        );
        assert_eq!(
            run(&mut sh, "head -n 2 /etc/hosts"),
            "127.0.0.1\tlocalhost\n10.20.0.11\tweb-01\n"
        );
        assert_eq!(
            run(&mut sh, "tail -1 /etc/hosts"),
            "10.20.0.1\tedge-rtr-01\n"
        );
        assert_eq!(
            run(&mut sh, "cat /etc/hosts | wc -l"),
            "5\n",
            "own host listed once"
        );
        assert_eq!(
            run(&mut sh, "wc /etc/hostname"),
            "      1       1       7\n"
        );
        assert_eq!(run(&mut sh, "echo b a c | sort"), "b a c\n");
        run(&mut sh, "echo b > s; echo a >> s; echo a >> s");
        assert_eq!(run(&mut sh, "sort s"), "a\na\nb\n");
        assert_eq!(run(&mut sh, "sort -r s | uniq"), "b\na\n");
        assert_eq!(run(&mut sh, "grep -c sshd /var/log/syslog"), "15\n");
        assert_eq!(run(&mut sh, "grep -iv LOCALHOST /etc/hosts | wc -l"), "4\n");
        assert!(run(&mut sh, "grep '(' /etc/hosts").contains("invalid regular expression"));
    }

    #[test]
    fn system_info_commands() {
        let mut sh = shell("db-01");
        assert_eq!(run(&mut sh, "whoami"), "admin\n");
        assert_eq!(run(&mut sh, "hostname"), "db-01\n");
        assert!(run(&mut sh, "uname -a").starts_with("Linux db-01 6.8.0-45-generic"));
        assert_eq!(run(&mut sh, "date"), "Sat, 28 Nov 2026 12:34:56 UTC\n");
        assert!(run(&mut sh, "uptime").starts_with(" 12:34:56 up "));
        assert!(run(&mut sh, "ps aux").contains("postgres: checkpointer"));
        assert!(!run(&mut sh, "ps").contains("root"));
        assert!(run(&mut sh, "df -h").contains("/var/lib/postgresql"));
        assert!(run(&mut sh, "free -m").starts_with("               total"));
        assert!(run(&mut sh, "ip a").contains("inet 10.20.0.11/24 brd 10.20.0.255"));
        assert!(run(&mut sh, "ip r").starts_with("default via 10.20.0.1 dev eth0"));
        assert!(run(&mut sh, "ss -tlnp").contains(":5432"));
        assert!(run(&mut sh, "systemctl status postgresql").contains("active (running)"));
        assert!(
            run(&mut sh, "systemctl status nginx")
                .contains("Unit nginx.service could not be found.")
        );
        assert!(run(&mut sh, "top").contains("Tasks: 112 total"));
        assert!(run(&mut sh, "id").starts_with("uid=1000(admin)"));
        assert!(run(&mut sh, "env").contains("HOME=/home/admin\n"));
        assert_eq!(run(&mut sh, "which ls nope"), "/usr/bin/ls\n");
        assert!(run(&mut sh, "history").ends_with("   19  history\n"));
        assert!(run(&mut sh, "sudo whoami").starts_with("admin"));
        assert!(run(&mut sh, "help").contains("Simulated Linux shell"));
        assert!(run(&mut sh, "vim x").contains("full-screen programs"));
        assert!(run(&mut sh, "curl x").contains("networking tools are disabled"));
    }

    #[test]
    fn sequencing_status_and_errors() {
        let mut sh = shell("web-01");
        assert_eq!(run(&mut sh, "nope"), "nope: command not found\n");
        assert_eq!(run(&mut sh, "echo $?"), "1\n");
        assert_eq!(run(&mut sh, "echo $?"), "0\n");
        assert_eq!(
            run(&mut sh, "nope && echo no; echo yes"),
            "nope: command not found\nyes\n"
        );
        assert_eq!(
            run(&mut sh, "echo \"$USER at $HOSTNAME\" 'and $USER'"),
            "admin at web-01 and $USER\n"
        );
        assert_eq!(
            run(&mut sh, "; ls"),
            "bash: syntax error near unexpected token `;'\n"
        );
        assert_eq!(
            run(&mut sh, "ls |"),
            "bash: syntax error near unexpected token `|'\n"
        );
        assert_eq!(
            run(&mut sh, "ls >"),
            "bash: syntax error near unexpected token `newline'\n"
        );
        assert!(run(&mut sh, "echo x > /etc").starts_with("bash: "));
        assert_eq!(sh.run("clear").output, format!("{CLEAR}\n"));
        let r = sh.run("echo bye; exit; echo never");
        assert!(r.exit);
        assert_eq!(r.output, "bye\n");
    }

    #[test]
    fn ping_streams_and_interrupt_prints_statistics() {
        let mut sh = shell("web-01");
        let r = sh.run("ping db-01");
        assert!(r.output.starts_with("PING db-01 (10.20.0.21) 56(84) bytes of data.\n64 bytes from db-01 (10.20.0.21): icmp_seq=1 ttl=64"));
        let mut job = r.job.expect("job");
        assert_eq!(job.interval(), Duration::from_secs(1));
        assert!(matches!(job.tick(), Tick::More(s) if s.contains("icmp_seq=2")));
        let stats = job.interrupt();
        assert!(
            stats.contains("--- db-01 ping statistics ---\n2 packets transmitted, 2 received"),
            "{stats}"
        );
        let r = sh.run("ping -c 2 10.20.0.1 && echo after");
        let mut job = r.job.expect("job");
        assert!(matches!(job.tick(), Tick::Done(s) if s.contains("rtt min/avg/max/mdev")));
        assert_eq!(sh.resume().output, "after\n");
        assert_eq!(
            run(&mut sh, "ping nowhere"),
            "ping: nowhere: Name or service not known\n"
        );
    }

    #[test]
    fn traceroute_and_tail_follow_are_jobs() {
        let mut sh = shell("web-01");
        let r = sh.run("traceroute edge-rtr-01");
        assert!(
            r.output
                .starts_with("traceroute to edge-rtr-01 (10.20.0.1)")
        );
        let mut job = r.job.unwrap();
        let mut n = 0;
        while let Tick::More(_) = job.tick() {
            n += 1;
        }
        assert_eq!(n, 4, "five hops");
        let r = sh.run("tail -f /var/log/syslog");
        assert_eq!(r.output.lines().count(), 10);
        assert!(matches!(r.job.unwrap().tick(), Tick::More(s) if s.contains("web-01")));
        assert!(run(&mut sh, "tail -f /nope").contains("cannot open '/nope'"));
    }

    #[test]
    fn completion_commands_and_paths() {
        let sh = shell("web-01");
        assert_eq!(
            sh.complete("h"),
            (
                0,
                vec![
                    "head".into(),
                    "help".into(),
                    "history".into(),
                    "hostname".into()
                ]
            )
        );
        assert_eq!(
            sh.complete("cat /etc/ho"),
            (4, vec!["/etc/hostname".into(), "/etc/hosts".into()])
        );
        assert_eq!(sh.complete("cd ba"), (3, vec!["backups/".into()]));
        assert_eq!(
            sh.complete("cd /opt/app/cu"),
            (3, vec!["/opt/app/current/".into()])
        );
        assert_eq!(sh.complete("cat .ba"), (4, vec![".bashrc".into()]));
    }

    #[test]
    fn ls_columns_follow_width() {
        let mut sh = shell("web-01");
        sh.set_size(20);
        let out = run(&mut sh, "ls /");
        assert!(out.lines().count() > 3, "{out}");
        assert!(out.lines().all(|l| l.chars().count() <= 20));
    }

    #[test]
    fn glob_with_many_stars_is_fast() {
        let t = std::time::Instant::now();
        let pat: Vec<char> = format!("{}b", "*".repeat(30)).chars().collect();
        let name: Vec<char> = "a".repeat(60).chars().collect();
        assert!(!wild(&pat, &name));
        assert!(wild(
            &"*a?c*".chars().collect::<Vec<_>>(),
            &"xxabcyy".chars().collect::<Vec<_>>()
        ));
        assert!(!wild(
            &"a?".chars().collect::<Vec<_>>(),
            &"a".chars().collect::<Vec<_>>()
        ));
        assert!(wild(&"*".chars().collect::<Vec<_>>(), &[]));
        assert!(t.elapsed() < std::time::Duration::from_millis(500));
    }

    // §10.13 fixes

    #[test]
    fn rmdir_refuses_files() {
        let mut sh = shell("web-01");
        assert_eq!(
            run(&mut sh, "rmdir notes.txt"),
            "rmdir: failed to remove 'notes.txt': Not a directory\n"
        );
        assert!(run(&mut sh, "cat notes.txt").contains("runbook"));
        assert_eq!(
            run(&mut sh, "rmdir backups"),
            "rmdir: failed to remove 'backups': Directory not empty\n"
        );
        run(&mut sh, "mkdir e && rmdir e");
        assert!(run(&mut sh, "ls e").contains("cannot access"));
    }

    #[test]
    fn mv_overwrites() {
        let mut sh = shell("web-01");
        run(&mut sh, "echo new > a; echo old > b; mv a b");
        assert_eq!(run(&mut sh, "cat b"), "new\n");
        assert!(run(&mut sh, "cat a").contains("No such file"));
        run(&mut sh, "mv b backups");
        assert_eq!(run(&mut sh, "cat backups/b"), "new\n");
    }

    #[test]
    fn grep_n_numbers_original_lines() {
        let mut sh = shell("web-01");
        assert_eq!(
            run(&mut sh, "grep -n db /etc/hosts"),
            "3:10.20.0.21\tdb-01\n"
        );
        assert_eq!(
            run(&mut sh, "cat /etc/hosts | grep -n edge"),
            "5:10.20.0.1\tedge-rtr-01\n"
        );
    }

    #[test]
    fn grep_takes_several_files() {
        let mut sh = shell("web-01");
        assert_eq!(
            run(&mut sh, "grep web-01 /etc/hostname /etc/hosts"),
            "/etc/hostname:web-01\n/etc/hosts:10.20.0.11\tweb-01\n"
        );
        assert_eq!(
            run(&mut sh, "grep -c web /etc/hostname /etc/hosts"),
            "/etc/hostname:1\n/etc/hosts:1\n"
        );
    }

    #[test]
    fn ping_and_traceroute_in_pipes_and_redirects() {
        let mut sh = shell("web-01");
        let out = run(&mut sh, "ping -c 3 db-01 | grep -c icmp_seq");
        assert_eq!(out, "3\n");
        assert_eq!(
            run(&mut sh, "ping db-01 | grep -c icmp_seq"),
            "4\n",
            "no -c in a pipe: 4 packets"
        );
        assert_eq!(run(&mut sh, "ping -c 1 db-01 > p.txt"), "");
        assert!(run(&mut sh, "cat p.txt").contains("1 packets transmitted"));
        assert_eq!(run(&mut sh, "traceroute db-01 | wc -l"), "6\n");
    }

    #[test]
    fn cat_refuses_binary() {
        let mut sh = shell("web-01");
        sh.vfs
            .lock()
            .write("/home/admin/bin.dat", b"ab\0cd", "admin", 0o644, false)
            .unwrap();
        assert_eq!(run(&mut sh, "cat bin.dat"), "cat: bin.dat: binary file\n");
    }

    #[test]
    fn cd_accepts_double_dash() {
        let mut sh = shell("web-01");
        let line = facterm_core::files::cd_command("/var/log", facterm_core::files::CdStyle::Posix);
        assert_eq!(run(&mut sh, line.trim_end_matches('\r')), "");
        assert_eq!(run(&mut sh, "pwd"), "/var/log\n");
        run(&mut sh, "mkdir '/tmp/with space'");
        run(&mut sh, "cd -- '/tmp/with space'");
        assert_eq!(run(&mut sh, "pwd"), "/tmp/with space\n");
    }
}
