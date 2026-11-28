use facterm_core::files::{FileBackend, FsLabel};
use facterm_transports::localfs::LocalFs;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

fn p(dir: &tempfile::TempDir, name: &str) -> String {
    dir.path().join(name).to_string_lossy().into_owned()
}

#[tokio::test]
async fn info_is_local_with_platform_separator() {
    let i = LocalFs::new().info().await.unwrap();
    assert_eq!(i.label, FsLabel::Local);
    assert_eq!(i.sep, std::path::MAIN_SEPARATOR);
    assert!(!i.home.is_empty());
}

#[tokio::test]
async fn list_sorts_dirs_first_numeric() {
    let d = tempfile::tempdir().unwrap();
    for f in ["f10", "f2", "F1"] {
        std::fs::write(d.path().join(f), b"x").unwrap();
    }
    std::fs::create_dir(d.path().join("zdir")).unwrap();
    let names: Vec<String> = LocalFs::new()
        .list(&d.path().to_string_lossy())
        .await
        .unwrap()
        .into_iter()
        .map(|e| e.name)
        .collect();
    assert_eq!(names, vec!["zdir", "F1", "f2", "f10"]);
}

#[tokio::test]
async fn entries_carry_size_mode_and_time() {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("a.txt"), b"hello").unwrap();
    let e = LocalFs::new().stat(&p(&d, "a.txt")).await.unwrap().unwrap();
    assert_eq!((e.size, e.is_dir, e.is_link), (5, false, false));
    assert!(e.mode.starts_with('-'));
    assert!(e.mtime_ms > 1_600_000_000_000);
    assert!(LocalFs::new().stat(&p(&d, "nope")).await.unwrap().is_none());
}

#[tokio::test]
async fn remove_is_recursive() {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(d.path().join("a/b/c")).unwrap();
    std::fs::write(d.path().join("a/b/c/f"), b"x").unwrap();
    LocalFs::new().remove(&p(&d, "a")).await.unwrap();
    assert!(!d.path().join("a").exists());
}

#[cfg(unix)]
#[tokio::test]
async fn remove_does_not_follow_symlinks() {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir(d.path().join("keep")).unwrap();
    std::fs::write(d.path().join("keep/precious"), b"x").unwrap();
    std::os::unix::fs::symlink(d.path().join("keep"), d.path().join("link")).unwrap();
    let fs = LocalFs::new();
    let link = fs.stat(&p(&d, "link")).await.unwrap().unwrap();
    assert!(link.is_link && link.is_dir);
    fs.remove(&p(&d, "link")).await.unwrap();
    assert!(d.path().join("keep/precious").exists());
}

#[tokio::test]
async fn rename_mkdir_and_streams() {
    let d = tempfile::tempdir().unwrap();
    let fs = LocalFs::new();
    fs.mkdir(&p(&d, "sub")).await.unwrap();
    let mut w = fs.writer(&p(&d, "sub/a")).await.unwrap();
    w.write_all(b"payload").await.unwrap();
    w.shutdown().await.unwrap();
    drop(w);
    fs.rename(&p(&d, "sub/a"), &p(&d, "sub/b")).await.unwrap();
    let mut s = String::new();
    fs.reader(&p(&d, "sub/b"))
        .await
        .unwrap()
        .read_to_string(&mut s)
        .await
        .unwrap();
    assert_eq!(s, "payload");
}

#[tokio::test]
async fn unicode_and_space_names() {
    let d = tempfile::tempdir().unwrap();
    let name = "café menu 'v2'.txt";
    std::fs::write(d.path().join(name), b"x").unwrap();
    let fs = LocalFs::new();
    let list = fs.list(&d.path().to_string_lossy()).await.unwrap();
    assert_eq!(list[0].name, name);
    fs.rename(&p(&d, name), &p(&d, "été.txt")).await.unwrap();
    assert!(d.path().join("été.txt").exists());
}

#[tokio::test]
async fn errors_are_readable() {
    let err = LocalFs::new()
        .list("/definitely/not/here")
        .await
        .unwrap_err();
    assert!(err.contains("/definitely/not/here"), "{err}");
}
