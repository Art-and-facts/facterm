//! File views (SFTP, local, simulated): one async interface plus the helpers
//! the explorer needs.

use crate::library::natural_cmp;
use std::sync::Arc;
use tokio::io::{AsyncRead, AsyncWrite};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FsLabel {
    Sftp,
    Local,
    Sim,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FsInfo {
    pub label: FsLabel,
    pub sep: char,
    pub home: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEntry {
    pub name: String,
    /// Symlinks report their target's type, size and time.
    pub is_dir: bool,
    pub is_link: bool,
    pub size: u64,
    pub mtime_ms: i64,
    /// `drwxr-xr-x` style.
    pub mode: String,
    pub owner: String,
}

pub type Reader = Box<dyn AsyncRead + Send + Unpin>;
pub type Writer = Box<dyn AsyncWrite + Send + Unpin>;

#[async_trait::async_trait]
pub trait FileBackend: Send + Sync {
    async fn info(&self) -> Result<FsInfo, String>;
    /// Directories first, then names in natural, case-insensitive order.
    async fn list(&self, path: &str) -> Result<Vec<FileEntry>, String>;
    /// `None` when nothing exists at `path`.
    async fn stat(&self, path: &str) -> Result<Option<FileEntry>, String>;
    async fn mkdir(&self, path: &str) -> Result<(), String>;
    async fn rename(&self, from: &str, to: &str) -> Result<(), String>;
    /// Recursive for directories; never follows symlinks.
    async fn remove(&self, path: &str) -> Result<(), String>;
    async fn reader(&self, path: &str) -> Result<Reader, String>;
    /// Creates or truncates.
    async fn writer(&self, path: &str) -> Result<Writer, String>;
}

/// A file backend handed from a transport to the UI.
#[derive(Clone)]
pub struct Files(pub Arc<dyn FileBackend>);

impl std::fmt::Debug for Files {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Files(..)")
    }
}

impl PartialEq for Files {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for Files {}

/// Sort in place: directories first, then natural name order.
pub fn sort_entries(v: &mut [FileEntry]) {
    v.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| natural_cmp(&a.name, &b.name))
    });
}

/// `ls -l` style mode, e.g. `drwxr-xr-x`.
pub fn mode_string(mode: u32, is_dir: bool, is_link: bool) -> String {
    let mut s = String::with_capacity(10);
    s.push(if is_link {
        'l'
    } else if is_dir {
        'd'
    } else {
        '-'
    });
    for shift in [6, 3, 0] {
        let bits = (mode >> shift) & 0o7;
        s.push(if bits & 4 != 0 { 'r' } else { '-' });
        s.push(if bits & 2 != 0 { 'w' } else { '-' });
        s.push(if bits & 1 != 0 { 'x' } else { '-' });
    }
    s
}

/// `N B` under 1 KiB, else one decimal (none once the value reaches 100).
pub fn format_size(n: u64) -> String {
    if n < 1024 {
        return format!("{n} B");
    }
    let mut v = n as f64 / 1024.0;
    let mut unit = 0;
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    while v >= 1024.0 && unit < UNITS.len() - 1 {
        v /= 1024.0;
        unit += 1;
    }
    if v >= 100.0 {
        format!("{v:.0} {}", UNITS[unit])
    } else {
        format!("{v:.1} {}", UNITS[unit])
    }
}

pub fn join(sep: char, dir: &str, name: &str) -> String {
    if dir.ends_with(sep) {
        format!("{dir}{name}")
    } else {
        format!("{dir}{sep}{name}")
    }
}

/// The containing folder; a root (`/`, `C:\`) is its own parent.
pub fn parent(sep: char, path: &str) -> String {
    let trimmed = path.trim_end_matches(sep);
    if trimmed.is_empty() {
        return sep.to_string();
    }
    if sep == '\\' && trimmed.len() == 2 && trimmed.ends_with(':') {
        return format!("{trimmed}\\");
    }
    match trimmed.rfind(sep) {
        Some(0) => sep.to_string(),
        Some(i) => {
            let p = &trimmed[..i];
            if sep == '\\' && p.len() == 2 && p.ends_with(':') {
                format!("{p}\\")
            } else {
                p.to_string()
            }
        }
        None => trimmed.to_string(),
    }
}

/// Which shell syntax "cd here" should use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CdStyle {
    Posix,
    Cmd,
    PowerShell,
}

/// The command (with Enter) that changes the shell's folder to `path`.
pub fn cd_command(path: &str, style: CdStyle) -> String {
    match style {
        CdStyle::Posix => format!("cd -- '{}'\r", path.replace('\'', "'\\''")),
        CdStyle::Cmd => format!("cd /d \"{path}\"\r"),
        CdStyle::PowerShell => {
            format!("Set-Location -LiteralPath '{}'\r", path.replace('\'', "''"))
        }
    }
}
