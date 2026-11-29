use facterm_core::files::{FileBackend, FileEntry, FsInfo, Reader, Writer};
use facterm_transports::localfs::LocalFs;
use facterm_transports::transfers::{Direction, TransferEngine, TransferEvent, TransferState};
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::io::{AsyncRead, ReadBuf};
use tokio::sync::broadcast;

fn local() -> Arc<dyn FileBackend> {
    Arc::new(LocalFs::new())
}

fn s(p: &std::path::Path) -> String {
    p.to_string_lossy().into_owned()
}

/// Wait for the job's final event, collecting all of its events.
async fn finish(rx: &mut broadcast::Receiver<TransferEvent>, id: u64) -> Vec<TransferEvent> {
    let mut seen = Vec::new();
    loop {
        let e = tokio::time::timeout(Duration::from_secs(20), rx.recv())
            .await
            .expect("transfer timed out")
            .expect("channel open");
        if e.id != id {
            continue;
        }
        let end = matches!(
            e.state,
            TransferState::Done | TransferState::Error(_) | TransferState::Cancelled
        );
        seen.push(e);
        if end {
            return seen;
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn copies_tree_and_reports_done() {
    let src = tempfile::tempdir().unwrap();
    let dst = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(src.path().join("conf/sub")).unwrap();
    std::fs::write(src.path().join("conf/a.cfg"), vec![1u8; 1000]).unwrap();
    std::fs::write(src.path().join("conf/sub/b.cfg"), vec![2u8; 500]).unwrap();
    let eng = TransferEngine::new(2, tokio::runtime::Handle::current());
    let mut rx = eng.subscribe();
    let id = eng.start(
        Direction::Down,
        local(),
        s(&src.path().join("conf")),
        local(),
        s(dst.path()),
    );
    let ev = finish(&mut rx, id).await;
    let last = ev.last().unwrap();
    assert_eq!(last.state, TransferState::Done);
    assert_eq!((last.transferred, last.total), (1500, 1500));
    assert_eq!(last.name, "conf");
    assert_eq!(last.direction, Direction::Down);
    assert_eq!(
        std::fs::read(dst.path().join("conf/a.cfg")).unwrap(),
        vec![1u8; 1000]
    );
    assert_eq!(
        std::fs::read(dst.path().join("conf/sub/b.cfg")).unwrap(),
        vec![2u8; 500]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn upload_into_existing_folder_merges() {
    let src = tempfile::tempdir().unwrap();
    let dst = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(src.path().join("d")).unwrap();
    std::fs::write(src.path().join("d/new"), b"n").unwrap();
    std::fs::create_dir_all(dst.path().join("d")).unwrap();
    std::fs::write(dst.path().join("d/old"), b"o").unwrap();
    let eng = TransferEngine::new(2, tokio::runtime::Handle::current());
    let mut rx = eng.subscribe();
    let id = eng.start(
        Direction::Up,
        local(),
        s(&src.path().join("d")),
        local(),
        s(dst.path()),
    );
    assert_eq!(
        finish(&mut rx, id).await.last().unwrap().state,
        TransferState::Done
    );
    assert!(dst.path().join("d/old").exists() && dst.path().join("d/new").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn progress_is_monotonic_and_ends_at_total() {
    let src = tempfile::tempdir().unwrap();
    let dst = tempfile::tempdir().unwrap();
    std::fs::write(src.path().join("big"), vec![7u8; 3 * 1024 * 1024]).unwrap();
    let eng = TransferEngine::new(2, tokio::runtime::Handle::current());
    let mut rx = eng.subscribe();
    let id = eng.start(
        Direction::Down,
        local(),
        s(&src.path().join("big")),
        local(),
        s(dst.path()),
    );
    let ev = finish(&mut rx, id).await;
    assert_eq!(ev.first().unwrap().state, TransferState::Queued);
    let mut last = 0;
    for e in &ev {
        assert!(e.transferred >= last, "went backwards: {ev:?}");
        last = e.transferred;
    }
    assert_eq!(last, 3 * 1024 * 1024);
}

/// LocalFs whose readers trickle 4 KiB every 5 ms.
struct SlowFs(LocalFs);

struct Slow {
    inner: Reader,
    sleep: Option<Pin<Box<tokio::time::Sleep>>>,
}

impl AsyncRead for Slow {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        let sleep = self
            .sleep
            .get_or_insert_with(|| Box::pin(tokio::time::sleep(Duration::from_millis(5))));
        if sleep.as_mut().poll(cx).is_pending() {
            return Poll::Pending;
        }
        self.sleep = None;
        let mut small = [0u8; 4096];
        let mut rb = ReadBuf::new(&mut small[..buf.remaining().min(4096)]);
        match Pin::new(&mut self.inner).poll_read(cx, &mut rb) {
            Poll::Ready(Ok(())) => {
                buf.put_slice(rb.filled());
                Poll::Ready(Ok(()))
            }
            other => other,
        }
    }
}

use std::future::Future;

#[async_trait::async_trait]
impl FileBackend for SlowFs {
    async fn info(&self) -> Result<FsInfo, String> {
        self.0.info().await
    }
    async fn list(&self, p: &str) -> Result<Vec<FileEntry>, String> {
        self.0.list(p).await
    }
    async fn stat(&self, p: &str) -> Result<Option<FileEntry>, String> {
        self.0.stat(p).await
    }
    async fn mkdir(&self, p: &str) -> Result<(), String> {
        self.0.mkdir(p).await
    }
    async fn rename(&self, a: &str, b: &str) -> Result<(), String> {
        self.0.rename(a, b).await
    }
    async fn remove(&self, p: &str) -> Result<(), String> {
        self.0.remove(p).await
    }
    async fn reader(&self, p: &str) -> Result<Reader, String> {
        Ok(Box::new(Slow {
            inner: self.0.reader(p).await?,
            sleep: None,
        }))
    }
    async fn writer(&self, p: &str) -> Result<Writer, String> {
        self.0.writer(p).await
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn cancel_removes_partial_file() {
    let src = tempfile::tempdir().unwrap();
    let dst = tempfile::tempdir().unwrap();
    std::fs::write(src.path().join("f"), vec![0u8; 4 * 1024 * 1024]).unwrap();
    let eng = TransferEngine::new(2, tokio::runtime::Handle::current());
    let mut rx = eng.subscribe();
    let id = eng.start(
        Direction::Down,
        Arc::new(SlowFs(LocalFs::new())),
        s(&src.path().join("f")),
        local(),
        s(dst.path()),
    );
    // Wait until some bytes moved, then cancel.
    loop {
        let e = rx.recv().await.unwrap();
        if e.id == id && e.transferred > 0 {
            break;
        }
    }
    eng.cancel(id);
    let ev = finish(&mut rx, id).await;
    assert_eq!(ev.last().unwrap().state, TransferState::Cancelled);
    assert!(!dst.path().join("f").exists(), "partial file removed");
}

#[tokio::test(flavor = "multi_thread")]
async fn queue_limits_concurrency() {
    let src = tempfile::tempdir().unwrap();
    let dst = tempfile::tempdir().unwrap();
    for i in 0..4 {
        std::fs::write(src.path().join(format!("f{i}")), vec![0u8; 64 * 1024]).unwrap();
    }
    let eng = TransferEngine::new(2, tokio::runtime::Handle::current());
    let mut rx = eng.subscribe();
    let slow: Arc<dyn FileBackend> = Arc::new(SlowFs(LocalFs::new()));
    let ids: Vec<u64> = (0..4)
        .map(|i| {
            eng.start(
                Direction::Down,
                slow.clone(),
                s(&src.path().join(format!("f{i}"))),
                local(),
                s(dst.path()),
            )
        })
        .collect();
    let mut active = std::collections::HashSet::new();
    let mut done = 0;
    let mut max = 0;
    while done < 4 {
        let e = tokio::time::timeout(Duration::from_secs(30), rx.recv())
            .await
            .unwrap()
            .unwrap();
        match e.state {
            TransferState::Active => {
                active.insert(e.id);
            }
            TransferState::Done => {
                active.remove(&e.id);
                done += 1;
            }
            TransferState::Error(m) => panic!("{m}"),
            _ => {}
        }
        max = max.max(active.len());
    }
    assert!(max <= 2, "at most 2 at once, saw {max}");
    assert!(ids.iter().all(|id| *id > 0));
}

#[tokio::test(flavor = "multi_thread")]
async fn missing_source_reports_error() {
    let dst = tempfile::tempdir().unwrap();
    let eng = TransferEngine::new(2, tokio::runtime::Handle::current());
    let mut rx = eng.subscribe();
    let id = eng.start(
        Direction::Up,
        local(),
        "/no/such/file".into(),
        local(),
        s(dst.path()),
    );
    let last = finish(&mut rx, id).await.pop().unwrap();
    match last.state {
        TransferState::Error(m) => assert!(m.contains("/no/such/file"), "{m}"),
        other => panic!("{other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn existing_names_lists_conflicts() {
    let dst = tempfile::tempdir().unwrap();
    std::fs::write(dst.path().join("a"), b"").unwrap();
    std::fs::create_dir(dst.path().join("c")).unwrap();
    let got = TransferEngine::existing_names(
        local().as_ref(),
        &s(dst.path()),
        &["a".into(), "b".into(), "c".into()],
    )
    .await;
    assert_eq!(got, vec!["a", "c"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn download_can_be_saved_under_another_name() {
    let src = tempfile::tempdir().unwrap();
    let dst = tempfile::tempdir().unwrap();
    std::fs::write(src.path().join("running.cfg"), b"cfg").unwrap();
    std::fs::create_dir_all(src.path().join("dir/sub")).unwrap();
    std::fs::write(src.path().join("dir/sub/x"), b"x").unwrap();
    let eng = TransferEngine::new(2, tokio::runtime::Handle::current());
    let mut rx = eng.subscribe();
    let id = eng.start_as(
        Direction::Down,
        local(),
        s(&src.path().join("running.cfg")),
        local(),
        s(dst.path()),
        Some("rtr1-backup.cfg".into()),
    );
    assert_eq!(
        finish(&mut rx, id).await.last().unwrap().state,
        TransferState::Done
    );
    assert_eq!(
        std::fs::read(dst.path().join("rtr1-backup.cfg")).unwrap(),
        b"cfg"
    );
    let id = eng.start_as(
        Direction::Down,
        local(),
        s(&src.path().join("dir")),
        local(),
        s(dst.path()),
        Some("copy".into()),
    );
    assert_eq!(
        finish(&mut rx, id).await.last().unwrap().state,
        TransferState::Done
    );
    assert_eq!(std::fs::read(dst.path().join("copy/sub/x")).unwrap(), b"x");
}
