//! The sim as a [`Transport`] (line editor + interpreter + timed jobs) and
//! its VFS as a [`FileBackend`].

use super::editor::{Editor, EditorEvent, to_tty};
use super::vfs::split;
use super::{Interpreter, Job, Run, SharedVfs, Tick};
use facterm_core::files::{FileBackend, FileEntry, Files, FsInfo, FsLabel, Reader, Writer};
use facterm_core::transport::{ConnState, Control, Event, TermSize, Transport};
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::Instant;

/// Delay before the banner, so the "connecting" state is visible.
pub const BOOT_DELAY: Duration = Duration::from_millis(350);

pub struct SimTransport {
    interp: Box<dyn Interpreter>,
    user: String,
}

impl SimTransport {
    pub fn new(interp: Box<dyn Interpreter>, user: &str) -> SimTransport {
        SimTransport {
            interp,
            user: if user.is_empty() {
                "admin".into()
            } else {
                user.into()
            },
        }
    }
}

struct Session {
    interp: Box<dyn Interpreter>,
    editor: Editor,
    job: Option<(Box<dyn Job>, Instant)>,
    ev: mpsc::Sender<Event>,
}

enum Flow {
    Go,
    Exit,
}

impl Session {
    async fn out(&mut self, bytes: Vec<u8>) -> bool {
        bytes.is_empty() || self.ev.send(Event::Output(bytes)).await.is_ok()
    }

    async fn text(&mut self, s: &str) -> bool {
        self.out(to_tty(s)).await
    }

    /// Show a line's result; start its job or print the next prompt.
    async fn handle(&mut self, r: Run) -> Flow {
        if !self.text(&r.output).await {
            return Flow::Exit;
        }
        if r.exit {
            let _ = self.text("logout\n").await;
            return Flow::Exit;
        }
        if let Some(job) = r.job {
            let at = Instant::now() + job.interval();
            self.job = Some((job, at));
            return Flow::Go;
        }
        self.editor.set_prompt(self.interp.prompt());
        let p = self.editor.ready();
        if self.out(p).await {
            Flow::Go
        } else {
            Flow::Exit
        }
    }

    async fn tick(&mut self) -> Flow {
        let Some((mut job, _)) = self.job.take() else {
            return Flow::Go;
        };
        match job.tick() {
            Tick::More(s) => {
                let at = Instant::now() + job.interval();
                self.job = Some((job, at));
                if self.text(&s).await {
                    Flow::Go
                } else {
                    Flow::Exit
                }
            }
            Tick::Done(s) => {
                if !self.text(&s).await {
                    return Flow::Exit;
                }
                let r = self.interp.resume();
                if let Flow::Exit = self.handle(r).await {
                    return Flow::Exit;
                }
                if self.job.is_some() {
                    return Flow::Go;
                }
                // Keys typed while the job ran.
                Box::pin(self.input(&[])).await
            }
        }
    }

    async fn input(&mut self, bytes: &[u8]) -> Flow {
        let mut events = self.editor.feed(bytes);
        while !events.is_empty() {
            let mut again = false;
            for e in std::mem::take(&mut events) {
                match e {
                    EditorEvent::Output(b) => {
                        if !self.out(b).await {
                            return Flow::Exit;
                        }
                    }
                    EditorEvent::Line(l) => {
                        let r = self.interp.run(&l);
                        if let Flow::Exit = self.handle(r).await {
                            return Flow::Exit;
                        }
                        // Done at once: go on with the type-ahead.
                        again |= self.job.is_none();
                    }
                    EditorEvent::Interrupt => {
                        if let Some((mut job, _)) = self.job.take() {
                            let s = job.interrupt();
                            if !self.text(&s).await {
                                return Flow::Exit;
                            }
                        }
                        self.interp.interrupt();
                        self.editor.set_prompt(self.interp.prompt());
                    }
                    EditorEvent::Eof => {
                        let _ = self.text("logout\n").await;
                        return Flow::Exit;
                    }
                    EditorEvent::Complete(upto) => {
                        let (start, opts) = self.interp.complete(&upto);
                        let b = self.editor.complete(start, &opts);
                        if !self.out(b).await {
                            return Flow::Exit;
                        }
                        again = true;
                    }
                }
            }
            if again {
                events = self.editor.feed(&[]);
            }
        }
        Flow::Go
    }
}

#[async_trait::async_trait]
impl Transport for SimTransport {
    async fn run(
        self: Box<Self>,
        size: TermSize,
        mut ctl: mpsc::UnboundedReceiver<Control>,
        ev: mpsc::Sender<Event>,
    ) {
        let SimTransport { mut interp, user } = *self;
        interp.set_size(usize::from(size.clamped().cols));
        let _ = ev.send(Event::State(ConnState::Connecting)).await;
        // Boot delay; a Close during it ends the session.
        let boot = tokio::time::sleep(BOOT_DELAY);
        tokio::pin!(boot);
        let mut early: Vec<Control> = Vec::new();
        loop {
            tokio::select! {
                _ = &mut boot => break,
                c = ctl.recv() => match c {
                    Some(Control::Close) | None => {
                        let _ = ev.send(Event::Exited { error: None }).await;
                        return;
                    }
                    Some(c) => early.push(c),
                }
            }
        }
        let _ = ev.send(Event::State(ConnState::Connected)).await;
        if let Some(vfs) = interp.vfs() {
            let fs = SimFs::new(vfs, &user);
            let _ = ev.send(Event::Files(Files(Arc::new(fs)))).await;
        }
        let banner = interp.banner();
        let prompt = interp.prompt();
        let mut s = Session {
            editor: Editor::new(prompt.clone()),
            interp,
            job: None,
            ev,
        };
        if !s.text(&banner).await || !s.out(prompt.into_bytes()).await {
            return;
        }
        let mut pending = early.into_iter();
        loop {
            let c = match pending.next() {
                Some(c) => Some(c),
                None => {
                    let deadline = s.job.as_ref().map(|(_, at)| *at);
                    tokio::select! {
                        c = ctl.recv() => c,
                        _ = async { tokio::time::sleep_until(deadline.unwrap_or_else(Instant::now)).await }, if deadline.is_some() => {
                            if let Flow::Exit = s.tick().await {
                                break;
                            }
                            continue;
                        }
                    }
                }
            };
            match c {
                Some(Control::Input(b)) => {
                    if let Flow::Exit = s.input(&b).await {
                        break;
                    }
                }
                Some(Control::Resize(sz)) => s.interp.set_size(usize::from(sz.clamped().cols)),
                Some(Control::Break) => {}
                Some(Control::Close) | None => break,
            }
        }
        let _ = s.ev.send(Event::Exited { error: None }).await;
    }
}

/// Largest file the simulated filesystem accepts from the explorer.
pub const MAX_SIM_FILE: usize = 64 * 1024 * 1024;

pub struct SimFs {
    vfs: SharedVfs,
    user: String,
}

impl SimFs {
    pub fn new(vfs: SharedVfs, user: &str) -> SimFs {
        SimFs {
            vfs,
            user: if user.is_empty() {
                "admin".into()
            } else {
                user.into()
            },
        }
    }
}

#[async_trait::async_trait]
impl FileBackend for SimFs {
    async fn info(&self) -> Result<FsInfo, String> {
        Ok(FsInfo {
            label: FsLabel::Sim,
            sep: '/',
            home: format!("/home/{}", self.user),
        })
    }

    async fn list(&self, path: &str) -> Result<Vec<FileEntry>, String> {
        self.vfs.lock().list(path)
    }

    async fn stat(&self, path: &str) -> Result<Option<FileEntry>, String> {
        let fs = self.vfs.lock();
        Ok(fs.get(path, false).map(|n| fs.entry(&split(path).1, n)))
    }

    async fn mkdir(&self, path: &str) -> Result<(), String> {
        self.vfs.lock().mkdir(path, &self.user, 0o755)
    }

    async fn rename(&self, from: &str, to: &str) -> Result<(), String> {
        self.vfs.lock().rename(from, to)
    }

    async fn remove(&self, path: &str) -> Result<(), String> {
        self.vfs.lock().remove(path, true)
    }

    async fn reader(&self, path: &str) -> Result<Reader, String> {
        let data = self.vfs.lock().read(path)?.to_vec();
        Ok(Box::new(std::io::Cursor::new(data)))
    }

    async fn writer(&self, path: &str) -> Result<Writer, String> {
        // Create (or truncate) now so a bad path fails before any data.
        self.vfs.lock().write(path, b"", &self.user, 0o644, false)?;
        Ok(Box::new(SimWriter {
            vfs: Arc::clone(&self.vfs),
            path: path.into(),
            user: self.user.clone(),
            buf: Vec::new(),
        }))
    }
}

/// Buffers a file and stores it in the VFS on shutdown.
struct SimWriter {
    vfs: SharedVfs,
    path: String,
    user: String,
    buf: Vec<u8>,
}

impl tokio::io::AsyncWrite for SimWriter {
    fn poll_write(
        self: Pin<&mut Self>,
        _: &mut Context<'_>,
        data: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        let me = self.get_mut();
        if me.buf.len() + data.len() > MAX_SIM_FILE {
            return Poll::Ready(Err(std::io::Error::other(
                "file too large for the simulated filesystem (64 MB)",
            )));
        }
        me.buf.extend_from_slice(data);
        Poll::Ready(Ok(data.len()))
    }

    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        let me = self.get_mut();
        let r = me
            .vfs
            .lock()
            .write(&me.path, &me.buf, &me.user, 0o644, false);
        Poll::Ready(r.map_err(std::io::Error::other))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim::cisco::CiscoCli;
    use crate::sim::linux::LinuxShell;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    fn linux() -> (Box<dyn Interpreter>, SharedVfs) {
        let vfs: SharedVfs = Arc::new(parking_lot::Mutex::new(LinuxShell::seed(
            "web-01",
            "10.20.0.11",
            "admin",
        )));
        (
            Box::new(LinuxShell::new(
                "web-01",
                "10.20.0.11",
                "admin",
                Arc::clone(&vfs),
            )),
            vfs,
        )
    }

    struct Harness {
        ctl: mpsc::UnboundedSender<Control>,
        ev: mpsc::Receiver<Event>,
        seen: String,
    }

    impl Harness {
        fn start(interp: Box<dyn Interpreter>) -> Harness {
            let (ctl, crx) = mpsc::unbounded_channel();
            let (etx, ev) = mpsc::channel(256);
            tokio::spawn(Box::new(SimTransport::new(interp, "admin")).run(
                TermSize::new(80, 24),
                crx,
                etx,
            ));
            Harness {
                ctl,
                ev,
                seen: String::new(),
            }
        }

        /// Read events until the visible output contains `needle`.
        async fn until(&mut self, needle: &str) -> Vec<Event> {
            let mut events = Vec::new();
            while !self.seen.contains(needle) {
                let e = tokio::time::timeout(Duration::from_secs(5), self.ev.recv())
                    .await
                    .unwrap_or_else(|_| {
                        panic!("timed out waiting for {needle:?}; saw {:?}", self.seen)
                    })
                    .expect("transport ended");
                if let Event::Output(b) = &e {
                    self.seen
                        .push_str(&crate::sim::editor::visible(&String::from_utf8_lossy(b)));
                }
                events.push(e);
            }
            events
        }

        fn send(&self, s: &str) {
            self.ctl
                .send(Control::Input(s.as_bytes().to_vec()))
                .unwrap();
        }

        async fn exited(&mut self) -> bool {
            loop {
                match tokio::time::timeout(Duration::from_secs(5), self.ev.recv()).await {
                    Ok(Some(Event::Exited { error: None })) => return true,
                    Ok(Some(Event::Output(b))) => self.seen.push_str(&String::from_utf8_lossy(&b)),
                    Ok(Some(_)) => {}
                    _ => return false,
                }
            }
        }
    }

    #[tokio::test]
    async fn sim_session_boot_and_command() {
        let (interp, _) = linux();
        let mut h = Harness::start(interp);
        // Typed during the boot delay: kept and run after the prompt.
        h.send("hostname\r");
        let ev = h.until("admin@web-01:~$ ").await;
        assert_eq!(ev[0], Event::State(ConnState::Connecting));
        assert!(ev.contains(&Event::State(ConnState::Connected)));
        assert!(
            ev.iter().any(|e| matches!(e, Event::Files(_))),
            "linux sims offer files"
        );
        assert!(h.seen.contains("SIMULATED SESSION: web-01"));
        h.until("web-01\r\n").await;
        h.send("cd /etc && pwd\r");
        h.until("/etc\r\n").await;
        h.until("admin@web-01:/etc$ ").await;
        // A job: ping with Ctrl+C prints statistics, then the prompt.
        h.send("ping db-01\r");
        h.until("icmp_seq=1").await;
        h.send("\x03");
        h.until("ping statistics").await;
        h.until("admin@web-01:/etc$ ").await;
        // Tab completion.
        h.send("cat /etc/hostn\t\r");
        h.until("cat /etc/hostname \r\nweb-01").await;
        h.ctl.send(Control::Close).unwrap();
        assert!(h.exited().await);
    }

    #[tokio::test]
    async fn pasted_lines_run_in_order_across_jobs() {
        let mut h = Harness::start(Box::new(CiscoCli::new("core-sw-01", "10.20.0.2")));
        h.until("core-sw-01>").await;
        h.send("enable\rping 10.20.0.1\rshow clock\rterminal length 0\r");
        h.until("Success rate").await;
        h.until("core-sw-01#show clock\r\n*").await;
        h.until("core-sw-01#terminal length 0\r\ncore-sw-01#").await;
    }

    #[tokio::test]
    async fn ctrl_d_logs_out() {
        let mut h = Harness::start(Box::new(CiscoCli::new("core-sw-01", "10.20.0.2")));
        let ev = h.until("core-sw-01>").await;
        assert!(
            !ev.iter().any(|e| matches!(e, Event::Files(_))),
            "cisco has no files"
        );
        h.send("\x04");
        assert!(h.exited().await);
        assert!(h.seen.contains("logout"));
    }

    #[tokio::test]
    async fn job_then_rest_of_line() {
        let mut h = Harness::start(Box::new(CiscoCli::new("core-sw-01", "10.20.0.2")));
        h.until("core-sw-01>").await;
        h.send("ping 10.20.0.1\r");
        h.until("Success rate is 100 percent").await;
        h.until("core-sw-01>").await;
        h.send("exit\r");
        assert!(h.exited().await);
    }

    #[tokio::test]
    async fn simfs_list_read_write() {
        let (_, vfs) = linux();
        let fs = SimFs::new(Arc::clone(&vfs), "admin");
        assert_eq!(fs.info().await.unwrap().home, "/home/admin");
        let names: Vec<String> = fs
            .list("/home/admin")
            .await
            .unwrap()
            .into_iter()
            .map(|e| e.name)
            .collect();
        assert_eq!(names[..2], [".ssh", "backups"], "dirs first: {names:?}");
        let mut r = fs.reader("/etc/hostname").await.unwrap();
        let mut s = String::new();
        r.read_to_string(&mut s).await.unwrap();
        assert_eq!(s, "web-01\n");
        let mut w = fs.writer("/tmp/up.txt").await.unwrap();
        w.write_all(b"uploaded").await.unwrap();
        w.shutdown().await.unwrap();
        assert_eq!(
            vfs.lock().read("/tmp/up.txt").unwrap(),
            b"uploaded",
            "the shell sees it"
        );
        assert!(fs.writer("/nope/x").await.is_err());
        fs.mkdir("/tmp/d").await.unwrap();
        fs.rename("/tmp/up.txt", "/tmp/d/up.txt").await.unwrap();
        assert_eq!(fs.stat("/tmp/d/up.txt").await.unwrap().unwrap().size, 8);
        fs.remove("/tmp/d").await.unwrap();
        assert!(fs.stat("/tmp/d").await.unwrap().is_none());
        let link = fs.stat("/opt/app/current").await.unwrap().unwrap();
        assert!(link.is_link && link.is_dir && link.name == "current");
    }
}
