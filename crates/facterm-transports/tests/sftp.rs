mod support;

use facterm_core::files::{FileBackend, FsLabel};
use std::sync::Arc;
use std::time::Duration;
use support::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

async fn connect(root: &std::path::Path) -> (TestServer, Running, Arc<dyn FileBackend>) {
    let mut opts = ServerOpts::password("pw");
    opts.sftp_root = Some(root.to_path_buf());
    let srv = TestServer::start(opts).await;
    let mut t = target(srv.addr, "admin");
    t.password = Some("pw".into());
    let mut r = start(config(t), Arc::new(MemHostKeys::default()));
    r.found("ready$ ").await;
    // The Files event follows the shell opening.
    for _ in 0..50 {
        if r.files.is_some() {
            break;
        }
        let _ = r.wait_for("\u{0}", 0).await;
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let fs = r.files.clone().expect("SSH session emits a file backend").0;
    (srv, r, fs)
}

#[tokio::test(flavor = "multi_thread")]
async fn ssh_session_emits_files_backend() {
    let root = tempfile::tempdir().unwrap();
    let (_srv, _r, fs) = connect(root.path()).await;
    let info = fs.info().await.unwrap();
    assert_eq!(
        (info.label, info.sep, info.home.as_str()),
        (FsLabel::Sftp, '/', "/")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn sftp_list_mkdir_rename_remove() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("b10.txt"), b"1234").unwrap();
    std::fs::write(root.path().join("b9.txt"), b"x").unwrap();
    let (_srv, _r, fs) = connect(root.path()).await;

    fs.mkdir("/dir one").await.unwrap();
    std::fs::write(root.path().join("dir one/inner"), b"x").unwrap();
    let names: Vec<String> = fs
        .list("/")
        .await
        .unwrap()
        .into_iter()
        .map(|e| e.name)
        .collect();
    assert_eq!(names, vec!["dir one", "b9.txt", "b10.txt"]);

    let e = fs.stat("/b10.txt").await.unwrap().unwrap();
    assert_eq!((e.size, e.is_dir), (4, false));
    assert!(e.mode.starts_with("-rw"), "{}", e.mode);
    assert!(fs.stat("/missing").await.unwrap().is_none());

    fs.rename("/b9.txt", "/café 'x'.txt").await.unwrap();
    assert!(root.path().join("café 'x'.txt").exists());

    fs.remove("/dir one").await.unwrap();
    assert!(!root.path().join("dir one").exists());
    assert!(fs.list("/nope").await.unwrap_err().contains("/nope"));
}

#[tokio::test(flavor = "multi_thread")]
async fn sftp_read_write_roundtrip_1mb() {
    let root = tempfile::tempdir().unwrap();
    let (_srv, _r, fs) = connect(root.path()).await;
    let data: Vec<u8> = (0..1_048_576u32).map(|i| (i % 251) as u8).collect();
    let mut w = fs.writer("/big.bin").await.unwrap();
    w.write_all(&data).await.unwrap();
    w.shutdown().await.unwrap();
    drop(w);
    assert_eq!(std::fs::read(root.path().join("big.bin")).unwrap(), data);
    let mut back = Vec::new();
    fs.reader("/big.bin")
        .await
        .unwrap()
        .read_to_end(&mut back)
        .await
        .unwrap();
    assert_eq!(back, data);
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn sftp_symlink_is_resolved() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("real")).unwrap();
    std::os::unix::fs::symlink(root.path().join("real"), root.path().join("link")).unwrap();
    let (_srv, _r, fs) = connect(root.path()).await;
    let list = fs.list("/").await.unwrap();
    let link = list.iter().find(|e| e.name == "link").unwrap();
    assert!(link.is_link && link.is_dir, "{link:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn sftp_listing_10k_entries() {
    let root = tempfile::tempdir().unwrap();
    for i in 0..10_000 {
        std::fs::write(root.path().join(format!("f{i}")), b"").unwrap();
    }
    let (_srv, _r, fs) = connect(root.path()).await;
    let started = std::time::Instant::now();
    let list = fs.list("/").await.unwrap();
    assert_eq!(list.len(), 10_000);
    assert!(started.elapsed() < Duration::from_secs(10));
    assert_eq!(list[0].name, "f0");
    assert_eq!(list[9_999].name, "f9999");
}

#[tokio::test(flavor = "multi_thread")]
async fn files_fail_cleanly_after_session_ends() {
    let root = tempfile::tempdir().unwrap();
    let (_srv, r, fs) = connect(root.path()).await;
    r.ctl.send(facterm_core::transport::Control::Close).unwrap();
    drop(r);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let err = tokio::time::timeout(Duration::from_secs(5), fs.list("/"))
        .await
        .expect("no hang")
        .unwrap_err();
    assert!(!err.is_empty());
}
