//! Uploads and downloads between two file backends: queued, with progress and
//! cancel. One job per top-level item; directories are copied recursively.

use facterm_core::files::{FileBackend, join};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{Semaphore, broadcast};

pub type TransferId = u64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Up,
    Down,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransferState {
    Queued,
    Active,
    Done,
    Error(String),
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransferEvent {
    pub id: TransferId,
    pub name: String,
    pub direction: Direction,
    pub transferred: u64,
    pub total: u64,
    pub state: TransferState,
}

const CHUNK: usize = 256 * 1024;
const PROGRESS_EVERY: Duration = Duration::from_millis(100);

struct Inner {
    rt: tokio::runtime::Handle,
    next: AtomicU64,
    slots: Arc<Semaphore>,
    tx: broadcast::Sender<TransferEvent>,
    cancels: Mutex<HashMap<TransferId, Arc<AtomicBool>>>,
}

#[derive(Clone)]
pub struct TransferEngine {
    inner: Arc<Inner>,
}

enum Item {
    Dir(Vec<String>),
    File(Vec<String>, u64),
}

impl TransferEngine {
    /// `max_concurrent` jobs run at once; the rest wait in order.
    pub fn new(max_concurrent: usize, rt: tokio::runtime::Handle) -> TransferEngine {
        let (tx, _) = broadcast::channel(1024);
        TransferEngine {
            inner: Arc::new(Inner {
                rt,
                next: AtomicU64::new(1),
                slots: Arc::new(Semaphore::new(max_concurrent.max(1))),
                tx,
                cancels: Mutex::new(HashMap::new()),
            }),
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<TransferEvent> {
        self.inner.tx.subscribe()
    }

    pub fn cancel(&self, id: TransferId) {
        if let Some(flag) = self.inner.cancels.lock().get(&id) {
            flag.store(true, Ordering::SeqCst);
        }
    }

    /// Of `names`, those that already exist in `dir` (for the overwrite confirm).
    pub async fn existing_names(dst: &dyn FileBackend, dir: &str, names: &[String]) -> Vec<String> {
        let sep = dst.info().await.map(|i| i.sep).unwrap_or('/');
        let mut out = Vec::new();
        for n in names {
            if let Ok(Some(_)) = dst.stat(&join(sep, dir, n)).await {
                out.push(n.clone());
            }
        }
        out
    }

    /// Queue copying `src_path` (file or folder) into the folder `dst_dir`.
    pub fn start(
        &self,
        direction: Direction,
        src: Arc<dyn FileBackend>,
        src_path: String,
        dst: Arc<dyn FileBackend>,
        dst_dir: String,
    ) -> TransferId {
        self.start_as(direction, src, src_path, dst, dst_dir, None)
    }

    /// Like [`TransferEngine::start`], naming the copy `name` instead of the
    /// source's own name (a Save dialog's choice).
    pub fn start_as(
        &self,
        direction: Direction,
        src: Arc<dyn FileBackend>,
        src_path: String,
        dst: Arc<dyn FileBackend>,
        dst_dir: String,
        name: Option<String>,
    ) -> TransferId {
        let id = self.inner.next.fetch_add(1, Ordering::SeqCst);
        let cancel = Arc::new(AtomicBool::new(false));
        self.inner.cancels.lock().insert(id, cancel.clone());
        let inner = self.inner.clone();
        let name = name
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| basename(&src_path));
        let mut job = Job {
            ev: TransferEvent {
                id,
                name,
                direction,
                transferred: 0,
                total: 0,
                state: TransferState::Queued,
            },
            tx: inner.tx.clone(),
            cancel,
            last_progress: Instant::now(),
        };
        job.emit();
        self.inner.rt.spawn(async move {
            let Ok(_permit) = inner.slots.clone().acquire_owned().await else {
                return;
            };
            let state = match job.run(&*src, &src_path, &*dst, &dst_dir).await {
                Ok(()) => TransferState::Done,
                Err(None) => TransferState::Cancelled,
                Err(Some(m)) => TransferState::Error(m),
            };
            job.ev.state = state;
            job.emit();
            inner.cancels.lock().remove(&id);
        });
        id
    }
}

fn basename(path: &str) -> String {
    path.trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(path)
        .to_string()
}

struct Job {
    ev: TransferEvent,
    tx: broadcast::Sender<TransferEvent>,
    cancel: Arc<AtomicBool>,
    last_progress: Instant,
}

/// `Err(None)` = cancelled; `Err(Some(msg))` = failed.
type JobResult = Result<(), Option<String>>;

impl Job {
    fn emit(&mut self) {
        let _ = self.tx.send(self.ev.clone());
    }

    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }

    async fn run(
        &mut self,
        src: &dyn FileBackend,
        src_path: &str,
        dst: &dyn FileBackend,
        dst_dir: &str,
    ) -> JobResult {
        let ssep = src.info().await.map_err(Some)?.sep;
        let dsep = dst.info().await.map_err(Some)?.sep;
        let top = src
            .stat(src_path)
            .await
            .map_err(Some)?
            .ok_or_else(|| Some(format!("{src_path}: No such file or directory")))?;

        // Plan the whole tree first so the total is known.
        let mut items = Vec::new();
        if top.is_dir {
            items.push(Item::Dir(vec![self.ev.name.clone()]));
            let mut stack = vec![(src_path.to_string(), vec![self.ev.name.clone()])];
            while let Some((dir, rel)) = stack.pop() {
                if self.cancelled() {
                    return Err(None);
                }
                for e in src.list(&dir).await.map_err(Some)? {
                    let mut r = rel.clone();
                    r.push(e.name.clone());
                    let path = join(ssep, &dir, &e.name);
                    if e.is_dir && !e.is_link {
                        items.push(Item::Dir(r.clone()));
                        stack.push((path, r));
                    } else if !e.is_dir {
                        items.push(Item::File(r, e.size));
                    }
                    // Links to folders are skipped (no loops).
                }
            }
        } else {
            items.push(Item::File(vec![self.ev.name.clone()], top.size));
        }
        self.ev.total = items
            .iter()
            .map(|i| match i {
                Item::File(_, s) => *s,
                Item::Dir(_) => 0,
            })
            .sum();
        self.ev.state = TransferState::Active;
        self.emit();

        let src_parent = facterm_core::files::parent(ssep, src_path);
        let src_top = basename(src_path);
        let path_of = |base: &str, sep: char, rel: &[String]| {
            rel.iter()
                .fold(base.to_string(), |acc, part| join(sep, &acc, part))
        };
        for item in items {
            if self.cancelled() {
                return Err(None);
            }
            match item {
                Item::Dir(rel) => {
                    let to = path_of(dst_dir, dsep, &rel);
                    if let Err(e) = dst.mkdir(&to).await {
                        // An existing folder is merged into.
                        match dst.stat(&to).await {
                            Ok(Some(st)) if st.is_dir => {}
                            _ => return Err(Some(e)),
                        }
                    }
                }
                Item::File(rel, _) => {
                    let from = if top.is_dir {
                        // rel[0] is the copy's name; the source keeps its own.
                        let mut src_rel = rel.clone();
                        src_rel[0] = src_top.clone();
                        path_of(&src_parent, ssep, &src_rel)
                    } else {
                        src_path.to_string()
                    };
                    let to = path_of(dst_dir, dsep, &rel);
                    self.copy(src, &from, dst, &to).await?;
                }
            }
        }
        self.ev.transferred = self.ev.total;
        Ok(())
    }

    async fn copy(
        &mut self,
        src: &dyn FileBackend,
        from: &str,
        dst: &dyn FileBackend,
        to: &str,
    ) -> JobResult {
        let mut r = src.reader(from).await.map_err(Some)?;
        let mut w = dst.writer(to).await.map_err(Some)?;
        let mut buf = vec![0u8; CHUNK];
        let outcome: JobResult = loop {
            if self.cancelled() {
                break Err(None);
            }
            let n = match r.read(&mut buf).await {
                Ok(0) => break Ok(()),
                Ok(n) => n,
                Err(e) => break Err(Some(format!("{from}: {e}"))),
            };
            if let Err(e) = w.write_all(&buf[..n]).await {
                break Err(Some(format!("{to}: {e}")));
            }
            self.ev.transferred += n as u64;
            if self.last_progress.elapsed() >= PROGRESS_EVERY {
                self.last_progress = Instant::now();
                self.emit();
            }
        };
        let flushed = w.shutdown().await;
        drop(w);
        match outcome {
            Ok(()) => flushed.map_err(|e| Some(format!("{to}: {e}"))),
            Err(e) => {
                // Never leave a half-written file behind.
                let _ = dst.remove(to).await;
                Err(e)
            }
        }
    }
}
