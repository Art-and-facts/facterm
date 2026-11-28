//! Against a real, unprivileged OpenSSH `sshd` on a random port (Unix only).
//! Skipped (with a notice) when `sshd` is not installed.
#![cfg(unix)]

mod support;

use facterm_core::profile::SshAuth;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::Duration;
use support::*;

const SSHD_PATHS: &[&str] = &[
    "/usr/sbin/sshd",
    "/usr/local/sbin/sshd",
    "/opt/homebrew/sbin/sshd",
];

struct Sshd {
    child: Child,
    port: u16,
    _dir: tempfile::TempDir,
    home: PathBuf,
}

impl Drop for Sshd {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn keygen(path: &Path, kind: &str) {
    let ok = Command::new("ssh-keygen")
        .args(["-q", "-t", kind, "-N", "", "-f"])
        .arg(path)
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    assert!(ok, "ssh-keygen failed");
}

fn start_sshd(extra: &str) -> Option<Sshd> {
    let sshd = SSHD_PATHS.iter().find(|p| Path::new(p).exists())?;
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    keygen(&d.join("host_ed25519"), "ed25519");
    let home = d.join("home");
    std::fs::create_dir_all(home.join(".ssh")).unwrap();
    keygen(&home.join(".ssh/id_ed25519"), "ed25519");
    std::fs::copy(home.join(".ssh/id_ed25519.pub"), d.join("authorized_keys")).unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let cfg = d.join("sshd_config");
    std::fs::write(
        &cfg,
        format!(
            "Port {port}\nListenAddress 127.0.0.1\nHostKey {hk}\nPidFile {pid}\n\
             AuthorizedKeysFile {ak}\nPasswordAuthentication no\nKbdInteractiveAuthentication no\n\
             UsePAM no\nStrictModes no\nLogLevel ERROR\n{extra}\n",
            hk = d.join("host_ed25519").display(),
            pid = d.join("sshd.pid").display(),
            ak = d.join("authorized_keys").display(),
        ),
    )
    .unwrap();
    let child = Command::new(sshd)
        .args(["-D", "-e", "-f"])
        .arg(&cfg)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    // Wait until sshd answers with its "SSH-" greeting (an open port alone
    // is not enough on Linux CI: early connections can be reset).
    for _ in 0..50 {
        if greets(port) {
            return Some(Sshd {
                child,
                port,
                _dir: dir,
                home,
            });
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    None
}

fn greets(port: u16) -> bool {
    use std::io::Read;
    let Ok(mut c) = std::net::TcpStream::connect(("127.0.0.1", port)) else {
        return false;
    };
    let _ = c.set_read_timeout(Some(Duration::from_millis(500)));
    let mut buf = [0u8; 4];
    c.read_exact(&mut buf).is_ok() && &buf == b"SSH-"
}

fn me() -> String {
    std::env::var("USER")
        .or_else(|_| std::env::var("LOGNAME"))
        .unwrap_or_else(|_| "root".into())
}

async fn key_login(sshd: &Sshd, legacy: bool) -> Running {
    let addr = format!("127.0.0.1:{}", sshd.port).parse().unwrap();
    let mut t = target(addr, &me());
    t.auth = SshAuth::Key;
    t.key_path = Some("~/.ssh/id_ed25519".into());
    t.legacy = legacy;
    let mut cfg = config(t);
    cfg.home = Some(sshd.home.clone());
    start(cfg, Arc::new(MemHostKeys::default()))
}

#[tokio::test(flavor = "multi_thread")]
async fn real_openssh_key_login_and_command() {
    let Some(sshd) = start_sshd("") else {
        eprintln!("NOTICE: sshd not available, real OpenSSH test skipped");
        return;
    };
    let mut r = key_login(&sshd, false).await;
    r.found("trusted on first use").await;
    r.send("echo facterm-$((40+2))\r");
    r.found("facterm-42").await;
    r.send("exit\r");
    assert_eq!(r.exit_error(10).await, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn real_openssh_legacy_only_server_needs_the_checkbox() {
    // A server restricted to SHA-1 key exchange and CBC ciphers.
    let extra = "KexAlgorithms diffie-hellman-group14-sha1\nCiphers aes128-cbc\nMACs hmac-sha1";
    let Some(sshd) = start_sshd(extra) else {
        eprintln!("NOTICE: sshd not available, real OpenSSH test skipped");
        return;
    };
    let mut r = key_login(&sshd, false).await;
    let err = r.exit_error(10).await.expect("modern set must refuse");
    assert!(err.contains("Allow legacy algorithms"), "{err}");

    let mut r = key_login(&sshd, true).await;
    r.send("echo legacy-ok\r");
    r.found("legacy-ok").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn real_openssh_as_jump_host() {
    let Some(sshd) = start_sshd("") else {
        eprintln!("NOTICE: sshd not available, real OpenSSH test skipped");
        return;
    };
    let addr: std::net::SocketAddr = format!("127.0.0.1:{}", sshd.port).parse().unwrap();
    let mut hop = target(addr, &me());
    hop.name = "bastion".into();
    hop.auth = SshAuth::Key;
    hop.key_path = Some("~/.ssh/id_ed25519".into());
    // Target = the same sshd, reached through itself.
    let mut cfg = config(hop.clone());
    cfg.jumps = vec![hop];
    cfg.home = Some(sshd.home.clone());
    let mut r = start(cfg, Arc::new(MemHostKeys::default()));
    r.send("echo via-jump-$((6*7))\r");
    r.found("via-jump-42").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn real_openssh_sftp() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let Some(sshd) = start_sshd("Subsystem sftp internal-sftp") else {
        eprintln!("NOTICE: sshd not available, real OpenSSH test skipped");
        return;
    };
    let mut r = key_login(&sshd, false).await;
    r.send("echo shell-up\r");
    r.found("shell-up").await;
    let fs = r.files.clone().expect("files backend").0;
    let info = fs.info().await.unwrap();
    assert!(info.home.starts_with('/'), "{info:?}");
    let dir = sshd.home.join("sftp-test");
    std::fs::create_dir_all(&dir).unwrap();
    let base = dir.to_string_lossy().into_owned();
    let file = format!("{base}/hello world.txt");
    let mut w = fs.writer(&file).await.unwrap();
    w.write_all(b"from facterm").await.unwrap();
    w.shutdown().await.unwrap();
    drop(w);
    let names: Vec<String> = fs
        .list(&base)
        .await
        .unwrap()
        .into_iter()
        .map(|e| e.name)
        .collect();
    assert_eq!(names, vec!["hello world.txt"]);
    let mut s = String::new();
    fs.reader(&file)
        .await
        .unwrap()
        .read_to_string(&mut s)
        .await
        .unwrap();
    assert_eq!(s, "from facterm");
    fs.remove(&base).await.unwrap();
    assert!(!dir.exists());
}
