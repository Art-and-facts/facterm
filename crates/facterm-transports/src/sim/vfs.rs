//! In-memory POSIX-style filesystem for simulated sessions. It backs both
//! the simulated shell and the file explorer, so the two always agree.

use facterm_core::files::{FileEntry, mode_string, sort_entries};
use std::collections::BTreeMap;

#[derive(Debug, Clone)]
pub enum Kind {
    Dir(BTreeMap<String, Node>),
    File(Vec<u8>),
    Link(String),
}

#[derive(Debug, Clone)]
pub struct Node {
    pub kind: Kind,
    pub mode: u32,
    pub owner: String,
    /// Milliseconds since the epoch.
    pub mtime: i64,
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

impl Node {
    fn dir(owner: &str, mode: u32) -> Node {
        Node {
            kind: Kind::Dir(BTreeMap::new()),
            mode,
            owner: owner.into(),
            mtime: now_ms(),
        }
    }

    pub fn is_dir(&self) -> bool {
        matches!(self.kind, Kind::Dir(_))
    }
}

/// `cwd` + `path` as a clean absolute path (`.` and `..` resolved).
pub fn normalize(cwd: &str, path: &str) -> String {
    let joined = if path.starts_with('/') {
        path.to_string()
    } else {
        format!("{cwd}/{path}")
    };
    let mut out: Vec<&str> = Vec::new();
    for part in joined.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                out.pop();
            }
            p => out.push(p),
        }
    }
    format!("/{}", out.join("/"))
}

/// `/a/b/c` → (`/a/b`, `c`).
pub fn split(path: &str) -> (String, String) {
    match path.rfind('/') {
        Some(0) | None => ("/".into(), path.trim_start_matches('/').into()),
        Some(i) => (path[..i].into(), path[i + 1..].into()),
    }
}

#[derive(Debug, Clone)]
pub struct Vfs {
    pub root: Node,
}

impl Default for Vfs {
    fn default() -> Self {
        Vfs {
            root: Node::dir("root", 0o755),
        }
    }
}

impl Vfs {
    /// `cwd` + `path` as a clean absolute path.
    pub fn resolve(cwd: &str, path: &str) -> String {
        normalize(cwd, path)
    }

    /// The node at `path`, following symlinks.
    pub fn stat(&self, path: &str) -> Option<&Node> {
        self.get(path, true)
    }

    /// Resolve `path` (absolute), following symlinks in the middle and, if
    /// `follow`, at the end.
    pub fn get(&self, path: &str, follow: bool) -> Option<&Node> {
        self.get_depth(path, follow, 0)
    }

    fn get_depth(&self, path: &str, follow: bool, depth: u32) -> Option<&Node> {
        if depth > 16 {
            return None; // symlink loop
        }
        let mut node = &self.root;
        let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
        for part in parts {
            if let Kind::Link(t) = &node.kind {
                node = self.get_depth(t, true, depth + 1)?;
            }
            let Kind::Dir(children) = &node.kind else {
                return None;
            };
            node = children.get(part)?;
        }
        if follow && let Kind::Link(t) = &node.kind {
            return self.get_depth(t, true, depth + 1);
        }
        Some(node)
    }

    /// Mutable node at `path`, following symlinks.
    pub fn get_mut(&mut self, path: &str) -> Option<&mut Node> {
        let real = self.real_path(path)?;
        let mut node = &mut self.root;
        for part in real.split('/').filter(|p| !p.is_empty()) {
            let Kind::Dir(children) = &mut node.kind else {
                return None;
            };
            node = children.get_mut(part)?;
        }
        Some(node)
    }

    /// Mutable access to a directory's children (`path` must be a real dir).
    fn dir_mut(&mut self, path: &str) -> Option<&mut BTreeMap<String, Node>> {
        // Resolve symlinks first to a real path.
        let real = self.real_path(path)?;
        let mut node = &mut self.root;
        for part in real.split('/').filter(|p| !p.is_empty()) {
            let Kind::Dir(children) = &mut node.kind else {
                return None;
            };
            node = children.get_mut(part)?;
        }
        node.mtime = now_ms();
        match &mut node.kind {
            Kind::Dir(c) => Some(c),
            _ => None,
        }
    }

    /// The path with every symlink component resolved.
    pub fn real_path(&self, path: &str) -> Option<String> {
        let mut out = String::new();
        let mut node = &self.root;
        for part in path.split('/').filter(|p| !p.is_empty()) {
            let Kind::Dir(children) = &node.kind else {
                return None;
            };
            let next = children.get(part)?;
            match &next.kind {
                Kind::Link(t) => {
                    out = self.real_path(t)?;
                    node = self.get(&out, true)?;
                }
                _ => {
                    out.push('/');
                    out.push_str(part);
                    node = next;
                }
            }
        }
        Some(if out.is_empty() { "/".into() } else { out })
    }

    pub fn mkdir(&mut self, path: &str, owner: &str, mode: u32) -> Result<(), String> {
        let (dir, name) = split(path);
        let children = self.dir_mut(&dir).ok_or_else(|| {
            format!("cannot create directory '{path}': No such file or directory")
        })?;
        if children.contains_key(&name) {
            return Err(format!("cannot create directory '{path}': File exists"));
        }
        children.insert(name, Node::dir(owner, mode));
        Ok(())
    }

    pub fn mkdir_p(&mut self, path: &str, owner: &str) -> Result<(), String> {
        let mut acc = String::new();
        for part in path.split('/').filter(|p| !p.is_empty()) {
            acc.push('/');
            acc.push_str(part);
            match self.get(&acc, true) {
                Some(n) if n.is_dir() => {}
                Some(_) => return Err(format!("cannot create directory '{acc}': Not a directory")),
                None => self.mkdir(&acc, owner, 0o755)?,
            }
        }
        Ok(())
    }

    pub fn write(
        &mut self,
        path: &str,
        data: &[u8],
        owner: &str,
        mode: u32,
        append: bool,
    ) -> Result<(), String> {
        let (dir, name) = split(path);
        let children = self
            .dir_mut(&dir)
            .ok_or_else(|| format!("{path}: No such file or directory"))?;
        let (mut keep_mode, mut keep_owner, mut content) = (mode, owner.to_string(), Vec::new());
        if let Some(existing) = children.get(&name) {
            match &existing.kind {
                Kind::Dir(_) => return Err(format!("{path}: Is a directory")),
                Kind::File(d) => {
                    keep_mode = existing.mode;
                    keep_owner = existing.owner.clone();
                    if append {
                        content = d.clone();
                    }
                }
                Kind::Link(_) => {}
            }
        }
        content.extend_from_slice(data);
        children.insert(
            name,
            Node {
                kind: Kind::File(content),
                mode: keep_mode,
                owner: keep_owner,
                mtime: now_ms(),
            },
        );
        Ok(())
    }

    pub fn read(&self, path: &str) -> Result<&[u8], String> {
        match self.get(path, true) {
            Some(Node {
                kind: Kind::File(d),
                ..
            }) => Ok(d),
            Some(_) => Err(format!("{path}: Is a directory")),
            None => Err(format!("{path}: No such file or directory")),
        }
    }

    pub fn symlink(&mut self, path: &str, target: &str, owner: &str) {
        let (dir, name) = split(path);
        if let Some(children) = self.dir_mut(&dir) {
            children.insert(
                name,
                Node {
                    kind: Kind::Link(target.into()),
                    mode: 0o777,
                    owner: owner.into(),
                    mtime: now_ms(),
                },
            );
        }
    }

    pub fn remove(&mut self, path: &str, recursive: bool) -> Result<(), String> {
        let (dir, name) = split(path);
        let children = self
            .dir_mut(&dir)
            .ok_or_else(|| format!("cannot remove '{path}': No such file or directory"))?;
        match children.get(&name) {
            None => Err(format!("cannot remove '{path}': No such file or directory")),
            Some(Node {
                kind: Kind::Dir(c), ..
            }) if !c.is_empty() && !recursive => {
                Err(format!("cannot remove '{path}': Directory not empty"))
            }
            Some(_) => {
                children.remove(&name);
                Ok(())
            }
        }
    }

    /// Move `from` to `to`, replacing a file (or empty dir) at `to` (§10.13).
    pub fn rename(&mut self, from: &str, to: &str) -> Result<(), String> {
        let (fd, fname) = split(from);
        let (td, tname) = split(to);
        if self.get(from, false).is_none() {
            return Err(format!("cannot stat '{from}': No such file or directory"));
        }
        // Compare real paths, so a symlink cannot hide a move into itself.
        let real_fd = self
            .real_path(&fd)
            .ok_or_else(|| format!("cannot stat '{from}': No such file or directory"))?;
        let real_from = normalize(&real_fd, &fname);
        let real_td = match self.real_path(&td) {
            Some(p) if self.get(&p, true).is_some_and(Node::is_dir) => p,
            _ => return Err(format!("cannot move to '{to}': No such directory")),
        };
        let real_to = normalize(&real_td, &tname);
        if real_to == real_from
            || real_td == real_from
            || real_td.starts_with(&format!("{real_from}/"))
        {
            return Err(format!("cannot move '{from}' to a subdirectory of itself"));
        }
        if let Some(Node {
            kind: Kind::Dir(c), ..
        }) = self.get(&real_to, false)
            && !c.is_empty()
        {
            return Err(format!("cannot move to '{to}': Directory not empty"));
        }
        let node = self
            .dir_mut(&real_fd)
            .and_then(|c| c.remove(&fname))
            .ok_or_else(|| format!("cannot stat '{from}': No such file or directory"))?;
        match self.dir_mut(&real_td) {
            Some(dest) => {
                dest.insert(tname, node);
                Ok(())
            }
            None => {
                // Cannot happen after the checks above; never lose the node.
                if let Some(c) = self.dir_mut(&real_fd) {
                    c.insert(fname, node);
                }
                Err(format!("cannot move to '{to}': No such directory"))
            }
        }
    }

    pub fn size(&self, node: &Node) -> u64 {
        match &node.kind {
            Kind::Dir(_) => 4096,
            Kind::Link(t) => t.len() as u64,
            Kind::File(d) => d.len() as u64,
        }
    }

    pub fn entry(&self, name: &str, node: &Node) -> FileEntry {
        let resolved = match &node.kind {
            Kind::Link(t) => self.get(t, true).unwrap_or(node),
            _ => node,
        };
        let is_dir = resolved.is_dir();
        let is_link = matches!(node.kind, Kind::Link(_));
        FileEntry {
            name: name.into(),
            is_dir,
            is_link,
            size: if is_dir { 0 } else { self.size(resolved) },
            mtime_ms: node.mtime,
            mode: mode_string(node.mode, is_dir, is_link),
            owner: node.owner.clone(),
        }
    }

    pub fn list(&self, path: &str) -> Result<Vec<FileEntry>, String> {
        match self.get(path, true) {
            Some(Node {
                kind: Kind::Dir(c), ..
            }) => {
                let mut v: Vec<FileEntry> = c.iter().map(|(n, node)| self.entry(n, node)).collect();
                sort_entries(&mut v);
                Ok(v)
            }
            _ => Err(format!("{path}: No such directory")),
        }
    }

    /// Children names of a directory (for completion), `None` if not a dir.
    pub fn names(&self, path: &str) -> Option<Vec<(String, bool)>> {
        match self.get(path, true) {
            Some(Node {
                kind: Kind::Dir(c), ..
            }) => Some(
                c.iter()
                    .map(|(n, node)| {
                        let dir = match &node.kind {
                            Kind::Link(t) => self.get(t, true).is_some_and(Node::is_dir),
                            k => matches!(k, Kind::Dir(_)),
                        };
                        (n.clone(), dir)
                    })
                    .collect(),
            ),
            _ => None,
        }
    }
}

const DAY: i64 = 86_400_000;

/// A believable Linux box (baseline §4.3); content is deterministic per host.
pub fn seed_linux(host: &str, user: &str, ip: &str) -> Vfs {
    let mut fs = Vfs::default();
    for d in [
        "bin", "boot", "dev", "etc", "home", "opt", "proc", "root", "srv", "sys", "tmp", "usr",
        "var",
    ] {
        let _ = fs.mkdir(&format!("/{d}"), "root", 0o755);
    }
    for d in [
        "/etc/nginx/conf.d",
        "/etc/ssh",
        "/var/log/nginx",
        "/var/www/html",
        "/opt/app/releases",
        "/usr/local/bin",
    ] {
        let _ = fs.mkdir_p(d, "root");
    }
    let _ = fs.mkdir_p(&format!("/home/{user}/backups"), user);
    let _ = fs.mkdir_p(&format!("/home/{user}/.ssh"), user);
    let is_db = host.starts_with("db");
    let w = |fs: &mut Vfs, p: &str, s: &str| {
        let _ = fs.write(p, s.as_bytes(), "root", 0o644, false);
    };
    w(&mut fs, "/etc/hostname", &format!("{host}\n"));
    w(&mut fs, "/etc/hosts", &{
        let mut h = format!("127.0.0.1\tlocalhost\n{ip}\t{host}\n");
        for (a, n) in [
            ("10.20.0.11", "web-01"),
            ("10.20.0.21", "db-01"),
            ("10.20.0.2", "core-sw-01"),
            ("10.20.0.1", "edge-rtr-01"),
        ] {
            if n != host {
                h.push_str(&format!("{a}\t{n}\n"));
            }
        }
        h
    });
    w(
        &mut fs,
        "/etc/os-release",
        "PRETTY_NAME=\"Ubuntu 24.04.1 LTS\"\nNAME=\"Ubuntu\"\nVERSION_ID=\"24.04\"\nID=ubuntu\n",
    );
    w(
        &mut fs,
        "/etc/passwd",
        &format!(
            "root:x:0:0:root:/root:/bin/bash\n{user}:x:1000:1000:{user}:/home/{user}:/bin/bash\nwww-data:x:33:33:www-data:/var/www:/usr/sbin/nologin\n"
        ),
    );
    w(
        &mut fs,
        "/etc/ssh/sshd_config",
        "# SIMULATED FILE\nPort 22\nPermitRootLogin no\nPasswordAuthentication no\nPubkeyAuthentication yes\nUsePAM yes\nX11Forwarding no\nClientAliveInterval 60\n",
    );
    w(
        &mut fs,
        "/etc/nginx/nginx.conf",
        "user www-data;\nworker_processes auto;\nevents { worker_connections 1024; }\nhttp {\n  include /etc/nginx/mime.types;\n  access_log /var/log/nginx/access.log;\n  error_log  /var/log/nginx/error.log warn;\n  server {\n    listen 80;\n    server_name _;\n    root /var/www/html;\n    location / { try_files $uri $uri/ =404; }\n  }\n}\n",
    );
    w(
        &mut fs,
        "/var/www/html/index.html",
        &format!("<!doctype html>\n<title>{host}</title>\n<h1>{host}</h1>\n"),
    );
    let msgs = [
        format!("sshd[812]: Accepted publickey for {user} from 10.20.0.50 port 51522 ssh2"),
        format!("systemd[1]: Started Session 14 of User {user}."),
        "CRON[2210]: (root) CMD (/usr/local/bin/rotate-logs)".to_string(),
        format!("kernel: [UFW BLOCK] IN=eth0 OUT= SRC=203.0.113.9 DST={ip} PROTO=TCP DPT=23"),
        "sshd[1203]: Failed password for invalid user admin from 198.51.100.23 port 40122 ssh2"
            .to_string(),
        if is_db {
            "postgres[941]: checkpoint complete: wrote 312 buffers (1.9%)".to_string()
        } else {
            "nginx[701]: worker process 702 exited with code 0".to_string()
        },
        "systemd-resolved[455]: Using DNS server 10.20.0.1.".to_string(),
        "kernel: TCP: request_sock_TCP: Possible SYN flooding on port 443. Sending cookies."
            .to_string(),
    ];
    let months = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let mut log = String::new();
    let base = now_ms() / 1000;
    for i in 0..60i64 {
        let t = base - (60 - i) * 97;
        let (days, rem) = (t.div_euclid(86_400), t.rem_euclid(86_400));
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let m = if mp < 10 { mp + 3 } else { mp - 9 };
        log.push_str(&format!(
            "{} {d:02} {:02}:{:02}:{:02} {host} {}\n",
            months[(m - 1) as usize],
            rem / 3600,
            rem % 3600 / 60,
            rem % 60,
            msgs[(i as usize) % msgs.len()]
        ));
    }
    w(&mut fs, "/var/log/syslog", &log);
    let auth: String = log
        .lines()
        .filter(|l| l.contains("sshd"))
        .map(|l| format!("{l}\n"))
        .collect();
    w(&mut fs, "/var/log/auth.log", &auth);
    let mut access = String::new();
    let paths = ["", "api/health", "static/app.js", "login"];
    let codes = [200, 200, 304, 404, 500];
    for i in 0..40 {
        access.push_str(&format!(
            "10.20.0.{} - - [13/Oct/2026:09:{:02}:00 +0000] \"GET /{} HTTP/1.1\" {} {}\n",
            50 + i % 9,
            10 + i % 40,
            paths[i % 4],
            codes[i % 5],
            300 + i * 17
        ));
    }
    w(&mut fs, "/var/log/nginx/access.log", &access);
    w(
        &mut fs,
        "/var/log/nginx/error.log",
        "2026/10/13 09:14:02 [error] 702#702: *18 open() \"/var/www/html/favicon.ico\" failed (2: No such file or directory)\n",
    );
    let uw = |fs: &mut Vfs, p: &str, s: &[u8], mode: u32| {
        let _ = fs.write(p, s, user, mode, false);
    };
    uw(
        &mut fs,
        &format!("/home/{user}/notes.txt"),
        format!("{host} runbook\n- rotate keys quarterly\n- patch window: Tuesdays 02:00 UTC\n- on-call: netops@example.invalid\n").as_bytes(),
        0o644,
    );
    uw(
        &mut fs,
        &format!("/home/{user}/deploy.sh"),
        b"#!/bin/bash\nset -euo pipefail\necho \"deploying (simulated)\"\n",
        0o755,
    );
    uw(
        &mut fs,
        &format!("/home/{user}/.bashrc"),
        b"# ~/.bashrc (simulated)\nalias ll=\"ls -alF\"\n",
        0o644,
    );
    uw(
        &mut fs,
        &format!("/home/{user}/.ssh/authorized_keys"),
        b"ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIEXAMPLEONLY ops@example.invalid\n",
        0o600,
    );
    uw(
        &mut fs,
        &format!("/home/{user}/backups/{host}-2026-10-12.tar.gz"),
        &vec![7u8; 48_213],
        0o644,
    );
    uw(
        &mut fs,
        &format!("/home/{user}/backups/{host}-2026-10-06.tar.gz"),
        &vec![7u8; 47_090],
        0o644,
    );
    w(
        &mut fs,
        "/opt/app/releases/v1.4.2.txt",
        "release notes (simulated)\n",
    );
    fs.symlink("/opt/app/current", "/opt/app/releases", user);
    let _ = fs.write(
        "/usr/local/bin/rotate-logs",
        b"#!/bin/sh\nlogrotate /etc/logrotate.conf\n",
        "root",
        0o755,
        false,
    );
    // Lived-in modification times.
    fn age(n: &mut Node, i: i64, now: i64) {
        n.mtime = now - (i % 40) * DAY - ((i * 3_700_000) % DAY);
        if let Kind::Dir(c) = &mut n.kind {
            for child in c.values_mut() {
                let m = i64::from(child.mode);
                age(child, i + 1 + m, now);
            }
        }
    }
    let now = now_ms();
    age(&mut fs.root, 3, now);
    fs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vfs_paths_and_ops() {
        assert_eq!(normalize("/home/a", "../b/./c"), "/home/b/c");
        assert_eq!(normalize("/x", "/"), "/");
        assert_eq!(split("/a/b"), ("/a".into(), "b".into()));
        assert_eq!(split("/a"), ("/".into(), "a".into()));
        let mut fs = Vfs::default();
        fs.mkdir_p("/a/b", "u").unwrap();
        fs.write("/a/b/f", b"hi", "u", 0o644, false).unwrap();
        fs.write("/a/b/f", b"!", "x", 0o600, true).unwrap();
        assert_eq!(fs.read("/a/b/f").unwrap(), b"hi!");
        assert_eq!(
            fs.get("/a/b/f", true).unwrap().owner,
            "u",
            "owner kept on rewrite"
        );
        assert!(
            fs.mkdir("/a/b", "u", 0o755)
                .unwrap_err()
                .contains("File exists")
        );
        assert!(fs.remove("/a", false).unwrap_err().contains("not empty"));
        fs.symlink("/l", "/a/b", "u");
        assert_eq!(fs.read("/l/f").unwrap(), b"hi!");
        assert_eq!(fs.list("/l").unwrap()[0].name, "f");
        fs.write("/l/g", b"via link", "u", 0o644, false).unwrap();
        assert_eq!(fs.read("/a/b/g").unwrap(), b"via link");
        fs.remove("/a", true).unwrap();
        assert!(fs.get("/a", true).is_none());
    }

    #[test]
    fn rename_overwrites() {
        let mut fs = Vfs::default();
        fs.write("/a", b"new", "u", 0o644, false).unwrap();
        fs.write("/b", b"old", "u", 0o644, false).unwrap();
        fs.rename("/a", "/b").unwrap();
        assert_eq!(fs.read("/b").unwrap(), b"new");
        assert!(fs.get("/a", true).is_none());
        fs.mkdir_p("/d/e", "u").unwrap();
        assert!(fs.rename("/d", "/d/e/x").is_err(), "no move into itself");
    }

    #[test]
    fn rename_into_itself_through_a_symlink_is_refused() {
        let mut fs = seed_linux("web-01", "admin", "10.20.0.11");
        // /opt/app/current -> /opt/app/releases
        let e = fs
            .rename("/opt/app/releases", "/opt/app/current/releases")
            .unwrap_err();
        assert!(e.contains("subdirectory of itself"), "{e}");
        assert!(
            fs.read("/opt/app/releases/v1.4.2.txt").is_ok(),
            "nothing lost"
        );
        fs.mkdir_p("/x/y", "u").unwrap();
        fs.symlink("/l", "/x", "u");
        assert!(fs.rename("/x", "/l/y/z").is_err());
        assert!(fs.get("/x/y", true).is_some());
        // A normal move through a link still works.
        fs.write("/f", b"1", "u", 0o644, false).unwrap();
        fs.rename("/f", "/l/f").unwrap();
        assert_eq!(fs.read("/x/f").unwrap(), b"1");
    }

    #[test]
    fn seed_has_the_expected_tree() {
        let fs = seed_linux("web-01", "admin", "10.20.0.11");
        assert!(
            String::from_utf8_lossy(fs.read("/etc/hosts").unwrap()).contains("10.20.0.11\tweb-01")
        );
        assert_eq!(
            fs.read("/home/admin/backups/web-01-2026-10-12.tar.gz")
                .unwrap()
                .len(),
            48_213
        );
        assert!(
            fs.list("/opt/app/current")
                .unwrap()
                .iter()
                .any(|e| e.name == "v1.4.2.txt")
        );
        assert_eq!(
            fs.read("/var/log/syslog")
                .unwrap()
                .iter()
                .filter(|b| **b == b'\n')
                .count(),
            60
        );
    }
}
