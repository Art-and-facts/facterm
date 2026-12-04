//! The saved-session library: profiles plus the folder tree (baseline §1.2).

use crate::profile::{SessionKind, SessionProfile};
use crate::store::Versioned;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Library {
    pub version: u32,
    pub profiles: Vec<SessionProfile>,
    /// Full folder paths, every ancestor included, sorted and unique.
    pub folders: Vec<String>,
}

impl Default for Library {
    fn default() -> Self {
        Self {
            version: Self::VERSION,
            profiles: Vec::new(),
            folders: Vec::new(),
        }
    }
}

impl Versioned for Library {
    const VERSION: u32 = 1;
    fn version(&self) -> u32 {
        self.version
    }
}

impl Library {
    /// Store file name (`sessions.json`).
    pub const FILE: &'static str = "sessions";

    pub fn get(&self, id: &str) -> Option<&SessionProfile> {
        self.profiles.iter().find(|p| p.id == id)
    }

    /// Insert or replace by id, then add the folder's ancestors.
    pub fn upsert(&mut self, p: SessionProfile) {
        self.add_folders(&p.folder);
        match self.profiles.iter_mut().find(|q| q.id == p.id) {
            Some(slot) => *slot = p,
            None => self.profiles.push(p),
        }
    }

    pub fn remove(&mut self, id: &str) -> Option<SessionProfile> {
        let i = self.profiles.iter().position(|p| p.id == id)?;
        Some(self.profiles.remove(i))
    }

    pub fn move_profile(&mut self, id: &str, folder: &str) {
        let folder = normalize_folder(folder);
        if let Some(p) = self.profiles.iter_mut().find(|p| p.id == id) {
            p.folder = folder.clone();
            self.add_folders(&folder);
        }
    }

    pub fn create_folder(&mut self, path: &str) {
        self.add_folders(&normalize_folder(path));
    }

    /// Exact `from` becomes `to`; a `from/` prefix becomes `to/`. Merges on collision.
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
        for p in &mut self.profiles {
            if let Some(n) = remap(&p.folder) {
                p.folder = n;
            }
        }
        let old = std::mem::take(&mut self.folders);
        for f in old {
            let f = remap(&f).unwrap_or(f);
            self.add_folders(&f);
        }
    }

    /// Removes the folder and its subfolders. Their sessions move to the
    /// deleted folder's parent; sessions are never deleted with a folder.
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
        for p in &mut self.profiles {
            if inside(&p.folder) {
                p.folder = parent.clone();
            }
        }
        self.folders.retain(|f| !inside(f));
    }

    /// Copy a profile under `new_id` with " copy" appended to its name.
    pub fn duplicate(&mut self, id: &str, new_id: String) -> Option<String> {
        let mut p = self.get(id)?.clone();
        p.id = new_id.clone();
        p.name.push_str(" copy");
        self.upsert(p);
        Some(new_id)
    }

    fn add_folders(&mut self, folder: &str) {
        for a in folder_ancestors(folder) {
            if let Err(i) = self.folders.binary_search(&a) {
                self.folders.insert(i, a);
            }
        }
    }
}

/// `"a/b/c"` → `["a", "a/b", "a/b/c"]`.
pub fn folder_ancestors(path: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut acc = String::new();
    for part in path.split('/').filter(|s| !s.is_empty()) {
        if !acc.is_empty() {
            acc.push('/');
        }
        acc.push_str(part);
        out.push(acc.clone());
    }
    out
}

/// Split on `/`, trim each part, drop empties, re-join.
pub fn normalize_folder(path: &str) -> String {
    path.split('/')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("/")
}

/// Every whitespace-separated word must be a substring of
/// "name host username folder type" (lowercased).
pub fn matches_filter(p: &SessionProfile, filter: &str) -> bool {
    let hay = match &p.kind {
        SessionKind::Local { .. } => format!("{} localhost  {} local", p.name, p.folder),
        SessionKind::Ssh(s) => format!("{} {} {} {} ssh", p.name, s.host, s.username, p.folder),
        SessionKind::Telnet(t) => format!("{} {} {} telnet", p.name, t.host, p.folder),
        SessionKind::Rdp(r) => format!(
            "{} {} {} {} {} rdp remote desktop",
            p.name, r.host, r.username, r.domain, p.folder
        ),
        SessionKind::Vnc(v) => format!("{} {} {} {} vnc", p.name, v.host, v.username, p.folder),
        SessionKind::Web(w) => format!("{} {} {} web http", p.name, w.url, p.folder),
        SessionKind::Serial(s) => format!(
            "{} {} {} serial",
            p.name,
            s.port.as_deref().unwrap_or("choose"),
            p.folder
        ),
        SessionKind::Sim { host, username, .. } => {
            format!(
                "{} {} {} {} sim simulated",
                p.name, host, username, p.folder
            )
        }
        SessionKind::Unsupported {
            kind_name,
            host,
            username,
            ..
        } => {
            format!(
                "{} {} {} {} {}",
                p.name,
                host,
                username,
                p.folder,
                kind_name.to_lowercase()
            )
        }
    }
    .to_lowercase();
    let hay = format!("{hay} {}", p.notes.to_lowercase());
    filter
        .split_whitespace()
        .all(|w| hay.contains(&w.to_lowercase()))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuickTarget {
    pub user: Option<String>,
    pub host: String,
    pub port: u16,
}

/// `[user@]host[:port]`, with IPv6 as `[addr]:port` or a bare address.
pub fn parse_quick_connect(input: &str) -> Option<QuickTarget> {
    let s = input.trim();
    if s.is_empty() || s.chars().any(char::is_whitespace) {
        return None;
    }
    let (user, rest) = match s.split_once('@') {
        Some((u, r)) => {
            if u.is_empty() || r.is_empty() || r.contains('@') {
                return None;
            }
            (Some(u.to_string()), r)
        }
        None => (None, s),
    };
    let parse_port = |p: &str| -> Option<u16> {
        if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        p.parse::<u16>().ok().filter(|&n| n > 0)
    };
    let (host, port) = if let Some(inner) = rest.strip_prefix('[') {
        let (h, after) = inner.split_once(']')?;
        let port = match after {
            "" => 22,
            a => parse_port(a.strip_prefix(':')?)?,
        };
        (h.to_string(), port)
    } else if rest.matches(':').count() >= 2 {
        rest.parse::<std::net::Ipv6Addr>().ok()?;
        (rest.to_string(), 22)
    } else {
        match rest.split_once(':') {
            Some((h, p)) => (h.to_string(), parse_port(p)?),
            None => (rest.to_string(), 22),
        }
    };
    if host.is_empty() || host.contains(['[', ']', '/']) {
        return None;
    }
    Some(QuickTarget { user, host, port })
}

/// A fresh profile id.
pub fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// Case-insensitive, numeric-aware ordering ("sw2" < "sw10").
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let mut na = String::new();
                while let Some(c) = a.peek().copied().filter(char::is_ascii_digit) {
                    na.push(c);
                    a.next();
                }
                let mut nb = String::new();
                while let Some(c) = b.peek().copied().filter(char::is_ascii_digit) {
                    nb.push(c);
                    b.next();
                }
                let (ta, tb) = (na.trim_start_matches('0'), nb.trim_start_matches('0'));
                let ord = ta.len().cmp(&tb.len()).then_with(|| ta.cmp(tb));
                if ord != Ordering::Equal {
                    return ord;
                }
            }
            (Some(x), Some(y)) => {
                let ord = x.to_lowercase().cmp(y.to_lowercase());
                if ord != Ordering::Equal {
                    return ord;
                }
                a.next();
                b.next();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn natural_order() {
        let mut v = vec!["sw10", "SW2", "sw1", "alpha", "sw02x"];
        v.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(v, vec!["alpha", "sw1", "SW2", "sw02x", "sw10"]);
    }
}
