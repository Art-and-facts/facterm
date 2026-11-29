//! Minimal SFTP server over a folder (test-only, synchronous std::fs).

use russh_sftp::protocol::{
    Attrs, Data, File, FileAttributes, Handle, Name, OpenFlags, SftpHandle, SftpString, Status,
    StatusCode, Version,
};
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};

pub async fn serve<S>(stream: S, root: PathBuf)
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    russh_sftp::server::run(
        stream,
        Fs {
            root,
            next: 0,
            handles: HashMap::new(),
        },
    )
    .await;
}

enum H {
    File(std::fs::File),
    Dir(Option<Vec<File>>),
}

struct Fs {
    root: PathBuf,
    next: u64,
    handles: HashMap<Vec<u8>, H>,
}

fn code(e: std::io::Error) -> StatusCode {
    match e.kind() {
        std::io::ErrorKind::NotFound => StatusCode::NoSuchFile,
        std::io::ErrorKind::PermissionDenied => StatusCode::PermissionDenied,
        _ => StatusCode::Failure,
    }
}

fn ok(id: u32) -> Status {
    Status {
        id,
        status_code: StatusCode::Ok,
        error_message: "Ok".into(),
        language_tag: "en-US".into(),
    }
}

/// Normalise a client path ("/a/../b", "rel") to an absolute "/…" form.
fn normal(p: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for c in p.split('/') {
        match c {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            c => parts.push(c),
        }
    }
    format!("/{}", parts.join("/"))
}

fn attrs(meta: &std::fs::Metadata) -> FileAttributes {
    let mut a = FileAttributes::empty();
    a.size = Some(meta.len());
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        a.permissions = Some(meta.mode());
        a.uid = Some(meta.uid());
        a.gid = Some(meta.gid());
    }
    #[cfg(not(unix))]
    {
        let ty = if meta.file_type().is_symlink() {
            0o120000
        } else if meta.is_dir() {
            0o040000
        } else {
            0o100000
        };
        a.permissions = Some(ty | if meta.is_dir() { 0o755 } else { 0o644 });
        a.uid = Some(1000);
        a.gid = Some(1000);
    }
    a.mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as u32);
    a.atime = a.mtime;
    a
}

impl Fs {
    fn path(&self, p: &SftpString) -> PathBuf {
        let n = normal(p);
        let mut out = self.root.clone();
        for c in Path::new(n.trim_start_matches('/')).components() {
            if let Component::Normal(c) = c {
                out.push(c);
            }
        }
        out
    }

    fn handle(&mut self, h: H) -> SftpHandle {
        self.next += 1;
        let key = format!("h{}", self.next).into_bytes();
        self.handles.insert(key.clone(), h);
        SftpHandle::from(key)
    }
}

impl russh_sftp::server::Handler for Fs {
    type Error = StatusCode;

    fn unimplemented(&self) -> Self::Error {
        StatusCode::OpUnsupported
    }

    async fn init(
        &mut self,
        _version: u32,
        _ext: HashMap<String, String>,
    ) -> Result<Version, Self::Error> {
        Ok(Version::new())
    }

    async fn realpath(&mut self, id: u32, path: SftpString) -> Result<Name, Self::Error> {
        Ok(Name {
            id,
            files: vec![File::dummy(normal(&path))],
        })
    }

    async fn open(
        &mut self,
        id: u32,
        filename: SftpString,
        flags: OpenFlags,
        _attrs: FileAttributes,
    ) -> Result<Handle, Self::Error> {
        let mut o = std::fs::OpenOptions::new();
        o.read(flags.contains(OpenFlags::READ))
            .write(flags.contains(OpenFlags::WRITE) || flags.contains(OpenFlags::APPEND))
            .append(flags.contains(OpenFlags::APPEND))
            .truncate(flags.contains(OpenFlags::TRUNCATE));
        if flags.contains(OpenFlags::EXCLUDE) {
            o.create_new(true);
        } else if flags.contains(OpenFlags::CREATE) {
            o.create(true);
        }
        let f = o.open(self.path(&filename)).map_err(code)?;
        Ok(Handle {
            id,
            handle: self.handle(H::File(f)),
        })
    }

    async fn close(&mut self, id: u32, handle: SftpHandle) -> Result<Status, Self::Error> {
        self.handles.remove(handle.as_bytes());
        Ok(ok(id))
    }

    async fn read(
        &mut self,
        id: u32,
        handle: SftpHandle,
        offset: u64,
        len: u32,
    ) -> Result<Data, Self::Error> {
        let Some(H::File(f)) = self.handles.get_mut(handle.as_bytes()) else {
            return Err(StatusCode::Failure);
        };
        f.seek(SeekFrom::Start(offset)).map_err(code)?;
        let mut buf = vec![0u8; len as usize];
        let n = f.read(&mut buf).map_err(code)?;
        if n == 0 {
            return Err(StatusCode::Eof);
        }
        buf.truncate(n);
        Ok(Data { id, data: buf })
    }

    async fn write(
        &mut self,
        id: u32,
        handle: SftpHandle,
        offset: u64,
        data: Vec<u8>,
    ) -> Result<Status, Self::Error> {
        let Some(H::File(f)) = self.handles.get_mut(handle.as_bytes()) else {
            return Err(StatusCode::Failure);
        };
        f.seek(SeekFrom::Start(offset)).map_err(code)?;
        f.write_all(&data).map_err(code)?;
        Ok(ok(id))
    }

    async fn lstat(&mut self, id: u32, path: SftpString) -> Result<Attrs, Self::Error> {
        let m = std::fs::symlink_metadata(self.path(&path)).map_err(code)?;
        Ok(Attrs {
            id,
            attrs: attrs(&m),
        })
    }

    async fn stat(&mut self, id: u32, path: SftpString) -> Result<Attrs, Self::Error> {
        let m = std::fs::metadata(self.path(&path)).map_err(code)?;
        Ok(Attrs {
            id,
            attrs: attrs(&m),
        })
    }

    async fn fstat(&mut self, id: u32, handle: SftpHandle) -> Result<Attrs, Self::Error> {
        let Some(H::File(f)) = self.handles.get(handle.as_bytes()) else {
            return Err(StatusCode::Failure);
        };
        let m = f.metadata().map_err(code)?;
        Ok(Attrs {
            id,
            attrs: attrs(&m),
        })
    }

    async fn opendir(&mut self, id: u32, path: SftpString) -> Result<Handle, Self::Error> {
        let dir = self.path(&path);
        let mut files = Vec::new();
        for e in std::fs::read_dir(&dir).map_err(code)? {
            let e = e.map_err(code)?;
            let m = std::fs::symlink_metadata(e.path()).map_err(code)?;
            files.push(File::new(
                e.file_name().to_string_lossy().into_owned(),
                attrs(&m),
            ));
        }
        Ok(Handle {
            id,
            handle: self.handle(H::Dir(Some(files))),
        })
    }

    async fn readdir(&mut self, id: u32, handle: SftpHandle) -> Result<Name, Self::Error> {
        match self.handles.get_mut(handle.as_bytes()) {
            // Batches of 100, like OpenSSH, so packets stay small.
            Some(H::Dir(files)) => match files {
                Some(list) if !list.is_empty() => {
                    let n = list.len().min(100);
                    Ok(Name {
                        id,
                        files: list.drain(..n).collect(),
                    })
                }
                _ => {
                    *files = None;
                    Err(StatusCode::Eof)
                }
            },
            _ => Err(StatusCode::Failure),
        }
    }

    async fn remove(&mut self, id: u32, filename: SftpString) -> Result<Status, Self::Error> {
        std::fs::remove_file(self.path(&filename)).map_err(code)?;
        Ok(ok(id))
    }

    async fn mkdir(
        &mut self,
        id: u32,
        path: SftpString,
        _attrs: FileAttributes,
    ) -> Result<Status, Self::Error> {
        std::fs::create_dir(self.path(&path)).map_err(code)?;
        Ok(ok(id))
    }

    async fn rmdir(&mut self, id: u32, path: SftpString) -> Result<Status, Self::Error> {
        std::fs::remove_dir(self.path(&path)).map_err(code)?;
        Ok(ok(id))
    }

    async fn rename(
        &mut self,
        id: u32,
        from: SftpString,
        to: SftpString,
    ) -> Result<Status, Self::Error> {
        std::fs::rename(self.path(&from), self.path(&to)).map_err(code)?;
        Ok(ok(id))
    }

    async fn readlink(&mut self, id: u32, path: SftpString) -> Result<Name, Self::Error> {
        let t = std::fs::read_link(self.path(&path)).map_err(code)?;
        Ok(Name {
            id,
            files: vec![File::dummy(t.to_string_lossy().into_owned())],
        })
    }
}
