//! SFTP over an existing SSH connection, opened on first use.

use facterm_core::files::{
    FileBackend, FileEntry, FsInfo, FsLabel, Reader, Writer, join, mode_string, sort_entries,
};
use russh_sftp::client::SftpSession;
use russh_sftp::client::error::Error as SftpError;
use russh_sftp::protocol::{FileAttributes, StatusCode};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

pub(crate) type Stream = russh::ChannelStream<russh::client::Msg>;
type OpenFut = Pin<Box<dyn Future<Output = Result<Stream, String>> + Send>>;
/// Opens a fresh `sftp` subsystem channel on the session.
pub(crate) type Opener = Box<dyn Fn() -> OpenFut + Send + Sync>;

pub struct SftpBackend {
    open: Opener,
    session: tokio::sync::Mutex<Option<Arc<SftpSession>>>,
    home: tokio::sync::OnceCell<String>,
}

impl SftpBackend {
    pub(crate) fn new(open: Opener) -> SftpBackend {
        SftpBackend {
            open,
            session: tokio::sync::Mutex::new(None),
            home: tokio::sync::OnceCell::new(),
        }
    }

    /// The SFTP session, opened lazily; a failed open is retried next time.
    async fn sess(&self) -> Result<Arc<SftpSession>, String> {
        let mut slot = self.session.lock().await;
        if let Some(s) = slot.as_ref() {
            return Ok(s.clone());
        }
        let stream = (self.open)().await?;
        let s = Arc::new(
            SftpSession::new(stream)
                .await
                .map_err(|e| format!("The server refused the file view (SFTP): {e}"))?,
        );
        *slot = Some(s.clone());
        Ok(s)
    }

    /// Drop the cached session after a transport-level failure.
    async fn forget_if_dead(&self, e: &SftpError) {
        if !matches!(e, SftpError::Status(_)) {
            *self.session.lock().await = None;
        }
    }
}

fn not_found(e: &SftpError) -> bool {
    matches!(e, SftpError::Status(s) if s.status_code == StatusCode::NoSuchFile)
}

fn msg(path: &str, e: &SftpError) -> String {
    match e {
        SftpError::Status(s) => match s.status_code {
            StatusCode::NoSuchFile => format!("{path}: No such file or directory"),
            StatusCode::PermissionDenied => format!("{path}: Permission denied"),
            _ if !s.error_message.is_empty() => format!("{path}: {}", s.error_message),
            c => format!("{path}: {c}"),
        },
        other => format!("{path}: {other}"),
    }
}

fn to_entry(name: String, own: &FileAttributes, target: Option<&FileAttributes>) -> FileEntry {
    let is_link = own.is_symlink();
    let a = target.unwrap_or(own);
    let is_dir = a.is_dir();
    FileEntry {
        name,
        is_dir,
        is_link,
        size: if is_dir { 0 } else { a.size.unwrap_or(0) },
        mtime_ms: i64::from(a.mtime.unwrap_or(0)) * 1000,
        mode: mode_string(a.permissions.unwrap_or(0), is_dir, is_link),
        owner: own
            .user
            .clone()
            .or_else(|| own.uid.map(|u| u.to_string()))
            .unwrap_or_default(),
    }
}

impl SftpBackend {
    async fn call<T, F, Fut>(&self, path: &str, f: F) -> Result<T, String>
    where
        F: FnOnce(Arc<SftpSession>) -> Fut,
        Fut: Future<Output = Result<T, SftpError>>,
    {
        let s = self.sess().await?;
        match f(s).await {
            Ok(v) => Ok(v),
            Err(e) => {
                self.forget_if_dead(&e).await;
                Err(msg(path, &e))
            }
        }
    }

    async fn remove_tree(&self, s: &SftpSession, path: &str) -> Result<(), String> {
        let meta = s.symlink_metadata(path).await.map_err(|e| msg(path, &e))?;
        if meta.is_dir() && !meta.is_symlink() {
            let children: Vec<String> = s
                .read_dir(path)
                .await
                .map_err(|e| msg(path, &e))?
                .map(|e| e.file_name())
                .collect();
            for c in children {
                Box::pin(self.remove_tree(s, &join('/', path, &c))).await?;
            }
            s.remove_dir(path).await.map_err(|e| msg(path, &e))
        } else {
            s.remove_file(path).await.map_err(|e| msg(path, &e))
        }
    }
}

#[async_trait::async_trait]
impl FileBackend for SftpBackend {
    async fn info(&self) -> Result<FsInfo, String> {
        let home = self
            .home
            .get_or_try_init(|| async {
                let s = self.sess().await?;
                Ok::<_, String>(
                    s.canonicalize(".")
                        .await
                        .unwrap_or_else(|_| "/".to_string()),
                )
            })
            .await?
            .clone();
        Ok(FsInfo {
            label: FsLabel::Sftp,
            sep: '/',
            home,
        })
    }

    async fn list(&self, path: &str) -> Result<Vec<FileEntry>, String> {
        let s = self.sess().await?;
        let dir = match s.read_dir(path).await {
            Ok(d) => d,
            Err(e) => {
                self.forget_if_dead(&e).await;
                return Err(msg(path, &e));
            }
        };
        let mut out = Vec::new();
        for e in dir {
            let name = e.file_name();
            let own = e.metadata();
            let target = if own.is_symlink() {
                s.metadata(join('/', path, &name)).await.ok()
            } else {
                None
            };
            out.push(to_entry(name, &own, target.as_ref()));
        }
        sort_entries(&mut out);
        Ok(out)
    }

    async fn stat(&self, path: &str) -> Result<Option<FileEntry>, String> {
        let s = self.sess().await?;
        let own = match s.symlink_metadata(path).await {
            Ok(m) => m,
            Err(e) if not_found(&e) => return Ok(None),
            Err(e) => {
                self.forget_if_dead(&e).await;
                return Err(msg(path, &e));
            }
        };
        let target = if own.is_symlink() {
            s.metadata(path).await.ok()
        } else {
            None
        };
        let name = path.rsplit('/').next().unwrap_or(path).to_string();
        Ok(Some(to_entry(name, &own, target.as_ref())))
    }

    async fn mkdir(&self, path: &str) -> Result<(), String> {
        self.call(path, |s| async move { s.create_dir(path).await })
            .await
    }

    async fn rename(&self, from: &str, to: &str) -> Result<(), String> {
        self.call(from, |s| async move { s.rename(from, to).await })
            .await
    }

    async fn remove(&self, path: &str) -> Result<(), String> {
        let s = self.sess().await?;
        self.remove_tree(&s, path).await
    }

    async fn reader(&self, path: &str) -> Result<Reader, String> {
        let f = self
            .call(path, |s| async move { s.open(path).await })
            .await?;
        Ok(Box::new(f))
    }

    async fn writer(&self, path: &str) -> Result<Writer, String> {
        let f = self
            .call(path, |s| async move { s.create(path).await })
            .await?;
        Ok(Box::new(f))
    }
}
