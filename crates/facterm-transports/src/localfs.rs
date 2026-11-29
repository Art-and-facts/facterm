//! The local filesystem as a [`FileBackend`].

use facterm_core::files::{
    FileBackend, FileEntry, FsInfo, FsLabel, Reader, Writer, mode_string, sort_entries,
};
use std::path::Path;

#[derive(Default)]
pub struct LocalFs;

impl LocalFs {
    pub fn new() -> LocalFs {
        LocalFs
    }
}

fn err(path: &str, e: std::io::Error) -> String {
    format!("{path}: {e}")
}

/// Build an entry from the link's own metadata and (if a link) its target's.
fn entry(name: String, path: &Path) -> std::io::Result<FileEntry> {
    let lmeta = std::fs::symlink_metadata(path)?;
    let is_link = lmeta.file_type().is_symlink();
    // A broken link falls back to its own metadata.
    let meta = if is_link {
        std::fs::metadata(path).unwrap_or_else(|_| lmeta.clone())
    } else {
        lmeta
    };
    let mtime_ms = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let is_dir = meta.is_dir();
    #[cfg(unix)]
    let (mode, owner) = {
        use std::os::unix::fs::MetadataExt;
        (meta.mode(), meta.uid().to_string())
    };
    #[cfg(not(unix))]
    let (mode, owner) = {
        let m = if meta.permissions().readonly() {
            0o444
        } else {
            0o666
        };
        (if is_dir { m | 0o111 } else { m }, String::new())
    };
    Ok(FileEntry {
        name,
        is_dir,
        is_link,
        size: if is_dir { 0 } else { meta.len() },
        mtime_ms,
        mode: mode_string(mode, is_dir, is_link),
        owner,
    })
}

#[async_trait::async_trait]
impl FileBackend for LocalFs {
    async fn info(&self) -> Result<FsInfo, String> {
        let home = directories::BaseDirs::new()
            .map(|b| b.home_dir().to_string_lossy().into_owned())
            .unwrap_or_else(|| std::path::MAIN_SEPARATOR.to_string());
        Ok(FsInfo {
            label: FsLabel::Local,
            sep: std::path::MAIN_SEPARATOR,
            home,
        })
    }

    async fn list(&self, path: &str) -> Result<Vec<FileEntry>, String> {
        let p = path.to_string();
        tokio::task::spawn_blocking(move || {
            let mut out = Vec::new();
            for e in std::fs::read_dir(&p).map_err(|e| err(&p, e))? {
                let Ok(e) = e else { continue };
                let name = e.file_name().to_string_lossy().into_owned();
                if let Ok(en) = entry(name, &e.path()) {
                    out.push(en);
                }
            }
            sort_entries(&mut out);
            Ok(out)
        })
        .await
        .map_err(|e| e.to_string())?
    }

    async fn stat(&self, path: &str) -> Result<Option<FileEntry>, String> {
        let p = path.to_string();
        tokio::task::spawn_blocking(move || {
            let pp = Path::new(&p);
            let name = pp
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| p.clone());
            match entry(name, pp) {
                Ok(e) => Ok(Some(e)),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(err(&p, e)),
            }
        })
        .await
        .map_err(|e| e.to_string())?
    }

    async fn mkdir(&self, path: &str) -> Result<(), String> {
        tokio::fs::create_dir(path).await.map_err(|e| err(path, e))
    }

    async fn rename(&self, from: &str, to: &str) -> Result<(), String> {
        tokio::fs::rename(from, to).await.map_err(|e| err(from, e))
    }

    async fn remove(&self, path: &str) -> Result<(), String> {
        let meta = tokio::fs::symlink_metadata(path)
            .await
            .map_err(|e| err(path, e))?;
        let r = if meta.is_dir() {
            tokio::fs::remove_dir_all(path).await
        } else if meta.file_type().is_symlink() {
            // Windows directory symlinks need remove_dir.
            match tokio::fs::remove_file(path).await {
                Ok(()) => Ok(()),
                Err(_) => tokio::fs::remove_dir(path).await,
            }
        } else {
            tokio::fs::remove_file(path).await
        };
        r.map_err(|e| err(path, e))
    }

    async fn reader(&self, path: &str) -> Result<Reader, String> {
        let f = tokio::fs::File::open(path)
            .await
            .map_err(|e| err(path, e))?;
        Ok(Box::new(f))
    }

    async fn writer(&self, path: &str) -> Result<Writer, String> {
        let f = tokio::fs::File::create(path)
            .await
            .map_err(|e| err(path, e))?;
        Ok(Box::new(f))
    }
}
