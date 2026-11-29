mod support;

use facterm_core::known_hosts::fingerprint;
use facterm_core::profile::SshAuth;
use facterm_core::transport::Control;
use std::sync::Arc;
use std::time::Duration;
use support::*;

fn keys() -> Arc<MemHostKeys> {
    Arc::new(MemHostKeys::default())
}

#[tokio::test(flavor = "multi_thread")]
async fn password_login_and_echo() {
    let srv = TestServer::start(ServerOpts::password("pw")).await;
    let mut t = target(srv.addr, "admin");
    t.password = Some("pw".into());
    let mut r = start(config(t), keys());
    r.found("Connecting to admin@127.0.0.1").await;
    r.found("pty:xterm-256color:80x24").await;
    r.found("ready$ ").await;
    assert!(r.connected);
    r.send("hello\r");
    r.found("got:hello").await;
    r.ctl.send(Control::Close).unwrap();
    assert_eq!(r.exit_error(10).await, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn wrong_password_reports_error() {
    let srv = TestServer::start(ServerOpts::password("pw")).await;
    let mut t = target(srv.addr, "admin");
    t.password = Some("nope".into());
    let mut r = start(config(t), keys());
    // A wrong stored password falls back to asking in the terminal.
    r.found("admin@127.0.0.1's password: ").await;
    // Three tries, like OpenSSH, each answered once its prompt is shown.
    r.send("bad1\r");
    r.found_times("password: ", 2).await;
    r.send("bad2\r");
    r.found_times("password: ", 3).await;
    r.send("bad3\r");
    let err = r.exit_error(15).await.expect("an error");
    assert!(err.contains("Authentication failed"), "{err}");
    assert!(r.text().contains("\x1b[31m"), "error printed in red");
}

#[tokio::test(flavor = "multi_thread")]
async fn password_prompted_in_terminal_when_not_stored() {
    let srv = TestServer::start(ServerOpts::password("secret")).await;
    let mut r = start(config(target(srv.addr, "admin")), keys());
    r.found("admin@127.0.0.1's password: ").await;
    r.send("sec");
    r.send("x\x7f"); // typo, then backspace
    r.send("ret\r");
    r.found("ready$ ").await;
    assert!(!r.text().contains("secret"), "password must not be echoed");
}

#[tokio::test(flavor = "multi_thread")]
async fn enter_pressed_while_connecting_is_not_an_empty_password() {
    let srv = TestServer::start(ServerOpts::password("secret")).await;
    let mut r = start(config(target(srv.addr, "admin")), keys());
    // Impatient Enter presses before the prompt exists.
    r.send("\r");
    r.send("\r");
    r.found("admin@127.0.0.1's password: ").await;
    r.send("secret\r");
    r.found("ready$ ").await;
    assert!(!r.text().contains("Permission denied"), "{}", r.text());
}

#[tokio::test(flavor = "multi_thread")]
async fn ctrl_c_cancels_a_prompt() {
    let srv = TestServer::start(ServerOpts::password("secret")).await;
    let mut r = start(config(target(srv.addr, "admin")), keys());
    r.found("password: ").await;
    r.send("\x03");
    let err = r.exit_error(10).await.expect("an error");
    assert!(err.contains("cancelled"), "{err}");
}

#[tokio::test(flavor = "multi_thread")]
async fn keyboard_interactive_two_questions() {
    let mut opts = ServerOpts::password("unused");
    opts.password = None;
    opts.kbd = vec![
        ("Password: ".into(), false, "pw".into()),
        ("Token: ".into(), true, "123456".into()),
    ];
    let srv = TestServer::start(opts).await;
    let mut t = target(srv.addr, "admin");
    t.password = Some("pw".into()); // answers the first, password-like prompt
    let mut r = start(config(t), keys());
    r.found("Answer the questions.").await;
    r.found("Token: ").await;
    assert!(
        !r.text().contains("Password: "),
        "stored password auto-answers"
    );
    r.send("123456\r");
    r.found("ready$ ").await;
    assert!(r.text().contains("123456"), "echo=true prompts are echoed");
}

fn write_key(dir: &std::path::Path, pass: Option<&str>) -> russh::keys::PublicKey {
    let key = random_key();
    let public = key.public_key().clone();
    let key = match pass {
        Some(p) => key.encrypt(&mut rand::rng(), p).unwrap(),
        None => key,
    };
    let ssh = dir.join(".ssh");
    std::fs::create_dir_all(&ssh).unwrap();
    std::fs::write(
        ssh.join("id_test"),
        key.to_openssh(russh::keys::ssh_key::LineEnding::LF)
            .unwrap()
            .as_bytes(),
    )
    .unwrap();
    public
}

#[tokio::test(flavor = "multi_thread")]
async fn key_auth_with_tilde_path() {
    let home = tempfile::tempdir().unwrap();
    let public = write_key(home.path(), None);
    let mut opts = ServerOpts::password("x");
    opts.password = None;
    opts.client_key = Some(public);
    let srv = TestServer::start(opts).await;
    let mut t = target(srv.addr, "admin");
    t.auth = SshAuth::Key;
    t.key_path = Some("~/.ssh/id_test".into());
    let mut cfg = config(t);
    cfg.home = Some(home.path().to_path_buf());
    let mut r = start(cfg, keys());
    r.found("ready$ ").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn missing_key_file_is_a_clear_error() {
    let srv = TestServer::start(ServerOpts::password("x")).await;
    let mut t = target(srv.addr, "admin");
    t.auth = SshAuth::Key;
    t.key_path = Some("/nonexistent/id_nope".into());
    let mut r = start(config(t), keys());
    // Falls back to the password prompt after reporting the key problem.
    r.found("/nonexistent/id_nope").await;
    r.found("password: ").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn encrypted_key_prompts_passphrase() {
    let home = tempfile::tempdir().unwrap();
    let public = write_key(home.path(), Some("open sesame"));
    let mut opts = ServerOpts::password("x");
    opts.password = None;
    opts.client_key = Some(public);
    let srv = TestServer::start(opts).await;
    let mut t = target(srv.addr, "admin");
    t.auth = SshAuth::Key;
    t.key_path = Some("~/.ssh/id_test".into());
    let mut cfg = config(t);
    cfg.home = Some(home.path().to_path_buf());
    let mut r = start(cfg, keys());
    r.found("Passphrase for ~/.ssh/id_test: ").await;
    r.send("open sesame\r");
    r.found("ready$ ").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn stored_passphrase_is_used() {
    let home = tempfile::tempdir().unwrap();
    let public = write_key(home.path(), Some("pp"));
    let mut opts = ServerOpts::password("x");
    opts.password = None;
    opts.client_key = Some(public);
    let srv = TestServer::start(opts).await;
    let mut t = target(srv.addr, "admin");
    t.auth = SshAuth::Key;
    t.key_path = Some("~/.ssh/id_test".into());
    t.passphrase = Some("pp".into());
    let mut cfg = config(t);
    cfg.home = Some(home.path().to_path_buf());
    let mut r = start(cfg, keys());
    r.found("ready$ ").await;
    assert!(!r.text().contains("Passphrase"));
}

#[tokio::test(flavor = "multi_thread")]
async fn unknown_host_is_trusted_only_after_auth() {
    let srv = TestServer::start(ServerOpts::password("pw")).await;
    let k = keys();
    let mut t = target(srv.addr, "admin");
    t.password = Some("bad".into());
    let mut r = start(config(t), k.clone());
    r.found("password: ").await;
    r.ctl.send(Control::Close).unwrap();
    r.exit_error(10).await;
    assert!(k.trust_calls.lock().is_empty(), "no trust before auth");

    let mut t = target(srv.addr, "admin");
    t.password = Some("pw".into());
    let mut r = start(config(t), k.clone());
    r.found("New host key trusted on first use: SHA256:").await;
    r.found("ready$ ").await;
    assert_eq!(k.trust_calls.lock().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn changed_host_key_is_refused() {
    let opts = ServerOpts::password("pw");
    let srv = TestServer::start(opts.clone()).await;
    let k = keys();
    k.inner.lock().trust(
        "127.0.0.1",
        srv.addr.port(),
        "ssh-ed25519",
        "SHA256:someoldkey",
    );
    let mut t = target(srv.addr, "admin");
    t.password = Some("pw".into());
    let mut r = start(config(t), k);
    let err = r.exit_error(10).await.expect("refused");
    assert!(err.contains("HOST KEY CHANGED"), "{err}");
    assert!(err.contains("SHA256:someoldkey"), "{err}");
    let real = fingerprint(&opts.host_key.public_key().to_bytes().unwrap());
    assert!(err.contains(&real), "{err}");
}

#[tokio::test(flavor = "multi_thread")]
async fn trusted_host_key_is_silent() {
    let opts = ServerOpts::password("pw");
    let srv = TestServer::start(opts.clone()).await;
    let k = keys();
    let fp = fingerprint(&opts.host_key.public_key().to_bytes().unwrap());
    k.inner
        .lock()
        .trust("127.0.0.1", srv.addr.port(), "ssh-ed25519", &fp);
    let mut t = target(srv.addr, "admin");
    t.password = Some("pw".into());
    let mut r = start(config(t), k.clone());
    r.found("ready$ ").await;
    assert!(!r.text().contains("trusted on first use"));
    assert!(k.trust_calls.lock().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn unreachable_host_errors_within_timeout() {
    // Bind then drop a listener so the port is closed.
    let port = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let addr = format!("127.0.0.1:{port}").parse().unwrap();
    let mut cfg = config(target(addr, "admin"));
    cfg.connect_timeout = Duration::from_secs(2);
    let started = std::time::Instant::now();
    let mut r = start(cfg, keys());
    let err = r.exit_error(10).await.expect("error");
    assert!(started.elapsed() < Duration::from_secs(5));
    assert!(err.contains("127.0.0.1"), "{err}");
}

#[tokio::test(flavor = "multi_thread")]
async fn silent_server_times_out() {
    // Accepts TCP but never speaks SSH.
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    let _hold = tokio::spawn(async move {
        let _conn = l.accept().await;
        tokio::time::sleep(Duration::from_secs(30)).await;
    });
    let mut cfg = config(target(addr, "admin"));
    cfg.connect_timeout = Duration::from_secs(2);
    let mut r = start(cfg, keys());
    let err = r.exit_error(10).await.expect("error");
    assert!(err.to_lowercase().contains("timed out"), "{err}");
}

#[tokio::test(flavor = "multi_thread")]
async fn server_closing_during_auth_errors() {
    let mut opts = ServerOpts::password("pw");
    opts.drop_on_auth = true;
    let srv = TestServer::start(opts).await;
    let mut t = target(srv.addr, "admin");
    t.password = Some("pw".into());
    let mut r = start(config(t), keys());
    assert!(r.exit_error(15).await.is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn server_stalling_during_auth_errors_even_without_keepalive() {
    let mut opts = ServerOpts::password("pw");
    opts.stall_on_auth = true;
    let srv = TestServer::start(opts).await;
    let mut t = target(srv.addr, "admin");
    t.password = Some("pw".into());
    let mut cfg = config(t);
    cfg.keepalive = Duration::ZERO;
    cfg.auth_timeout = Duration::from_secs(2);
    let mut r = start(cfg, keys());
    let err = r.exit_error(10).await.expect("an error, not a hang");
    assert!(err.contains("stopped answering"), "{err}");
}

#[tokio::test(flavor = "multi_thread")]
async fn output_bytes_pass_through_unchanged() {
    let srv = TestServer::start(ServerOpts::password("pw")).await;
    let mut t = target(srv.addr, "admin");
    t.password = Some("pw".into());
    let mut r = start(config(t), keys());
    r.found("ready$ ").await;
    r.send("utf8split\r");
    r.found("é").await;
    assert!(r.seen.windows(2).any(|w| w == [0xC3, 0xA9]));
}

#[tokio::test(flavor = "multi_thread")]
async fn resize_reaches_server() {
    let srv = TestServer::start(ServerOpts::password("pw")).await;
    let mut t = target(srv.addr, "admin");
    t.password = Some("pw".into());
    let mut r = start(config(t), keys());
    r.found("ready$ ").await;
    r.ctl
        .send(Control::Resize(facterm_core::transport::TermSize::new(
            120, 40,
        )))
        .unwrap();
    r.found("size:120x40").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn remote_exit_ends_session() {
    let srv = TestServer::start(ServerOpts::password("pw")).await;
    let mut t = target(srv.addr, "admin");
    t.password = Some("pw".into());
    let mut r = start(config(t), keys());
    r.found("ready$ ").await;
    r.send("exit\r");
    assert_eq!(r.exit_error(10).await, None);
    tokio::time::timeout(Duration::from_secs(5), r.task)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn close_ends_session() {
    let srv = TestServer::start(ServerOpts::password("pw")).await;
    let mut t = target(srv.addr, "admin");
    t.password = Some("pw".into());
    let mut r = start(config(t), keys());
    r.found("ready$ ").await;
    drop(r.ctl);
    let mut ev = r.ev;
    let done = tokio::time::timeout(Duration::from_secs(10), async {
        while ev.recv().await.is_some() {}
    })
    .await;
    assert!(done.is_ok());
}

#[tokio::test(flavor = "multi_thread")]
async fn agent_without_agent_is_clear_error() {
    let srv = TestServer::start(ServerOpts::password("pw")).await;
    let mut t = target(srv.addr, "admin");
    t.auth = SshAuth::Agent;
    let mut cfg = config(t);
    cfg.agent_override = Some(facterm_transports::ssh::AgentSource::None);
    let mut r = start(cfg, keys());
    r.found("No SSH agent").await;
    // Then falls back to asking for the password.
    r.found("password: ").await;
}

// ------------------------------------------------------------- jump hosts

fn jump(srv: &TestServer, name: &str, pw: &str) -> facterm_transports::ssh::SshTarget {
    let mut j = target(srv.addr, "ops");
    j.name = name.into();
    j.password = Some(pw.into());
    j
}

#[tokio::test(flavor = "multi_thread")]
async fn one_jump_host_reaches_target() {
    let bastion = TestServer::start(ServerOpts::password("jpw")).await;
    let dest = TestServer::start(ServerOpts::password("pw")).await;
    let mut t = target(dest.addr, "admin");
    t.password = Some("pw".into());
    let mut cfg = config(t);
    cfg.jumps = vec![jump(&bastion, "bastion", "jpw")];
    let k = keys();
    let mut r = start(cfg, k.clone());
    r.found(&format!("via 127.0.0.1:{}", bastion.addr.port()))
        .await;
    r.found("ready$ ").await;
    r.send("through\r");
    r.found("got:through").await;
    // Both hops' keys were trusted (bastion first).
    let calls = k.trust_calls.lock().clone();
    assert_eq!(
        calls,
        vec![
            ("127.0.0.1".to_string(), bastion.addr.port()),
            ("127.0.0.1".to_string(), dest.addr.port())
        ]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn two_jump_hosts() {
    let a = TestServer::start(ServerOpts::password("a")).await;
    let b = TestServer::start(ServerOpts::password("b")).await;
    let dest = TestServer::start(ServerOpts::password("pw")).await;
    let mut t = target(dest.addr, "admin");
    t.password = Some("pw".into());
    let mut cfg = config(t);
    cfg.jumps = vec![jump(&a, "a", "a"), jump(&b, "b", "b")];
    let mut r = start(cfg, keys());
    r.found("ready$ ").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn jump_auth_failure_names_the_hop() {
    let bastion = TestServer::start(ServerOpts::password("right")).await;
    let dest = TestServer::start(ServerOpts::password("pw")).await;
    let mut t = target(dest.addr, "admin");
    t.password = Some("pw".into());
    let mut cfg = config(t);
    cfg.jumps = vec![jump(&bastion, "bastion", "wrong")];
    let mut r = start(cfg, keys());
    let prompt = format!("[jump host bastion (127.0.0.1:{})] ", bastion.addr.port());
    r.found(&prompt).await;
    r.send("x\r");
    r.found_times(&prompt, 2).await;
    r.send("y\r");
    r.found_times(&prompt, 3).await;
    r.send("z\r");
    let err = r.exit_error(15).await.expect("error");
    assert!(
        err.starts_with(&format!(
            "jump host bastion (127.0.0.1:{}): ",
            bastion.addr.port()
        )),
        "{err}"
    );
    assert!(err.contains("Authentication failed"), "{err}");
}

#[tokio::test(flavor = "multi_thread")]
async fn jump_host_key_change_is_refused() {
    let bastion = TestServer::start(ServerOpts::password("jpw")).await;
    let dest = TestServer::start(ServerOpts::password("pw")).await;
    let k = keys();
    k.inner.lock().trust(
        "127.0.0.1",
        bastion.addr.port(),
        "ssh-ed25519",
        "SHA256:old",
    );
    let mut t = target(dest.addr, "admin");
    t.password = Some("pw".into());
    let mut cfg = config(t);
    cfg.jumps = vec![jump(&bastion, "bastion", "jpw")];
    let mut r = start(cfg, k);
    let err = r.exit_error(10).await.expect("refused");
    assert!(err.starts_with("jump host bastion"), "{err}");
    assert!(err.contains("HOST KEY CHANGED"), "{err}");
}

#[tokio::test(flavor = "multi_thread")]
async fn unreachable_target_behind_jump_names_target() {
    let bastion = TestServer::start(ServerOpts::password("jpw")).await;
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let mut cfg = config(target(
        format!("127.0.0.1:{port}").parse().unwrap(),
        "admin",
    ));
    cfg.jumps = vec![jump(&bastion, "bastion", "jpw")];
    let mut r = start(cfg, keys());
    let err = r.exit_error(15).await.expect("error");
    assert!(err.contains(&format!("127.0.0.1:{port}")), "{err}");
    assert!(!err.starts_with("jump host"), "{err}");
}

// ---------------------------------------------------------------- proxies

fn socks(a: std::net::SocketAddr) -> facterm_transports::proxy::ProxyTarget {
    facterm_transports::proxy::ProxyTarget {
        kind: facterm_core::profile::ProxyKind::Socks5,
        host: a.ip().to_string(),
        port: a.port(),
        ..Default::default()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ssh_through_socks5_proxy() {
    let srv = TestServer::start(ServerOpts::password("pw")).await;
    let p = socks5_proxy().await;
    let mut t = target(srv.addr, "admin");
    t.password = Some("pw".into());
    let mut cfg = config(t);
    cfg.proxy = Some(socks(p));
    let mut r = start(cfg, keys());
    r.found("ready$ ").await;
    r.send("via-proxy\r");
    r.found("got:via-proxy").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn ssh_proxy_failure_names_proxy() {
    let srv = TestServer::start(ServerOpts::password("pw")).await;
    let closed = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let mut cfg = config(target(srv.addr, "admin"));
    cfg.proxy = Some(socks(closed));
    let mut r = start(cfg, keys());
    let err = r.exit_error(10).await.expect("error");
    assert!(
        err.contains(&format!("proxy 127.0.0.1:{}", closed.port())),
        "{err}"
    );
}
