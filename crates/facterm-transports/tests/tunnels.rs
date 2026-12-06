//! Headless SSH connections: exec, prompts, and port forwarding (local,
//! remote, dynamic SOCKS) against the in-process test server.

mod support;

use facterm_core::profile::{ForwardKind, PortForward};
use facterm_core::tunnel::TunnelState;
use facterm_transports::ssh::conn::SshConnection;
use std::sync::Arc;
use std::time::Duration;
use support::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// A TCP server that answers every line with `echo:<line>`.
async fn echo_server() -> std::net::SocketAddr {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = l.accept().await {
            tokio::spawn(async move {
                let mut buf = [0u8; 256];
                while let Ok(n) = s.read(&mut buf).await {
                    if n == 0 {
                        break;
                    }
                    let mut out = b"echo:".to_vec();
                    out.extend_from_slice(&buf[..n]);
                    if s.write_all(&out).await.is_err() {
                        break;
                    }
                }
            });
        }
    });
    addr
}

async fn connect(srv: &TestServer, pw: Option<&str>) -> Result<SshConnection, String> {
    let mut t = target(srv.addr, "alice");
    t.password = pw.map(str::to_string);
    let mut cfg = config(t);
    cfg.connect_timeout = Duration::from_secs(5);
    SshConnection::connect(cfg, Arc::new(MemHostKeys::default()), None).await
}

async fn wait_listening(c: &SshConnection, id: u64) -> String {
    for _ in 0..100 {
        let rows = c.tunnels().0.rows();
        let r = rows.iter().find(|r| r.id == id).unwrap();
        match &r.state {
            TunnelState::Listening(a) => return a.clone(),
            TunnelState::Failed(e) => panic!("forward failed: {e}"),
            _ => tokio::time::sleep(Duration::from_millis(20)).await,
        }
    }
    panic!("forward never listened")
}

async fn round_trip(addr: &str, msg: &[u8]) -> Vec<u8> {
    let mut s = TcpStream::connect(addr).await.unwrap();
    s.write_all(msg).await.unwrap();
    let mut buf = vec![0u8; 5 + msg.len()];
    tokio::time::timeout(Duration::from_secs(5), s.read_exact(&mut buf))
        .await
        .expect("timed out")
        .unwrap();
    buf
}

#[tokio::test(flavor = "multi_thread")]
async fn exec_returns_output_and_status() {
    let srv = TestServer::start(ServerOpts::password("pw")).await;
    let c = connect(&srv, Some("pw")).await.unwrap();
    let o = c.exec("uname -a", Duration::from_secs(5)).await.unwrap();
    assert_eq!(o.stdout_text(), "exec:uname -a\n");
    assert_eq!(o.exit, Some(0));
    let o = c.exec("fail", Duration::from_secs(5)).await.unwrap();
    assert_eq!((o.exit, o.stderr_text().as_str()), (Some(3), "boom\n"));
    assert!(!o.success());
    let o = c.exec("big 200000", Duration::from_secs(5)).await.unwrap();
    assert_eq!(o.stdout.len(), 200_000);
    assert!(
        c.notices()
            .iter()
            .any(|n| n.contains("trusted on first use"))
    );
    c.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn headless_without_password_fails_clearly() {
    let srv = TestServer::start(ServerOpts::password("pw")).await;
    let e = connect(&srv, None).await.err().expect("must fail");
    assert!(e.contains("Save the password"), "{e}");
}

#[tokio::test(flavor = "multi_thread")]
async fn prompter_answers_the_password() {
    let srv = TestServer::start(ServerOpts::password("pw")).await;
    let (tx, mut rx) =
        tokio::sync::mpsc::unbounded_channel::<facterm_transports::ssh::PromptRequest>();
    tokio::spawn(async move {
        while let Some(q) = rx.recv().await {
            assert!(!q.echo);
            let _ = q.reply.send(Some("pw".into()));
        }
    });
    let cfg = config(target(srv.addr, "alice"));
    let c = SshConnection::connect(cfg, Arc::new(MemHostKeys::default()), Some(tx))
        .await
        .unwrap();
    assert!(
        c.exec("id", Duration::from_secs(5))
            .await
            .unwrap()
            .success()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn local_forward_carries_traffic_and_counts_bytes() {
    let srv = TestServer::start(ServerOpts::password("pw")).await;
    let echo = echo_server().await;
    let c = connect(&srv, Some("pw")).await.unwrap();
    let t = c.tunnels().0;
    let id = t.start(PortForward {
        kind: ForwardKind::Local,
        bind_port: 0,
        dest_host: "127.0.0.1".into(),
        dest_port: echo.port(),
        ..PortForward::default()
    });
    // Port 0 is "missing" for validation: a real port is required.
    assert!(matches!(t.rows()[0].state, TunnelState::Failed(_)));
    t.forget(id);
    let free = TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let id = t.start(PortForward {
        kind: ForwardKind::Local,
        bind_port: free,
        dest_host: "127.0.0.1".into(),
        dest_port: echo.port(),
        ..PortForward::default()
    });
    let addr = wait_listening(&c, id).await;
    assert_eq!(round_trip(&addr, b"hello").await, b"echo:hello");
    tokio::time::sleep(Duration::from_millis(100)).await;
    let row = t.rows().into_iter().find(|r| r.id == id).unwrap();
    assert!(row.total >= 1);
    t.stop(id);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(t.rows()[0].state, TunnelState::Stopped);
    assert!(TcpStream::connect(&addr).await.is_err(), "listener closed");
    t.restart(id);
    let addr = wait_listening(&c, id).await;
    assert_eq!(round_trip(&addr, b"again").await, b"echo:again");
}

#[tokio::test(flavor = "multi_thread")]
async fn local_forward_to_closed_port_reports_error() {
    let srv = TestServer::start(ServerOpts::password("pw")).await;
    let c = connect(&srv, Some("pw")).await.unwrap();
    let closed = TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let free = TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let t = c.tunnels().0;
    let id = t.start(PortForward {
        kind: ForwardKind::Local,
        bind_port: free,
        dest_host: "127.0.0.1".into(),
        dest_port: closed,
        ..PortForward::default()
    });
    let addr = wait_listening(&c, id).await;
    let mut s = TcpStream::connect(&addr).await.unwrap();
    let mut buf = [0u8; 8];
    let n = tokio::time::timeout(Duration::from_secs(5), s.read(&mut buf))
        .await
        .unwrap()
        .unwrap_or(0);
    assert_eq!(n, 0, "closed without data");
    tokio::time::sleep(Duration::from_millis(100)).await;
    let row = t.rows().into_iter().find(|r| r.id == id).unwrap();
    assert!(row.last_error.unwrap().contains("could not open"));
}

#[tokio::test(flavor = "multi_thread")]
async fn dynamic_forward_is_a_socks5_proxy() {
    let srv = TestServer::start(ServerOpts::password("pw")).await;
    let echo = echo_server().await;
    let c = connect(&srv, Some("pw")).await.unwrap();
    let free = TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let id = c.tunnels().0.start(PortForward {
        kind: ForwardKind::Dynamic,
        bind_port: free,
        ..PortForward::default()
    });
    let addr = wait_listening(&c, id).await;
    let mut s = TcpStream::connect(&addr).await.unwrap();
    s.write_all(&[5, 1, 0]).await.unwrap();
    let mut g = [0u8; 2];
    s.read_exact(&mut g).await.unwrap();
    assert_eq!(g, [5, 0]);
    let mut req = vec![5, 1, 0, 1, 127, 0, 0, 1];
    req.extend_from_slice(&echo.port().to_be_bytes());
    s.write_all(&req).await.unwrap();
    let mut rep = [0u8; 10];
    s.read_exact(&mut rep).await.unwrap();
    assert_eq!(rep[1], 0, "granted");
    s.write_all(b"socks").await.unwrap();
    let mut out = [0u8; 10];
    s.read_exact(&mut out).await.unwrap();
    assert_eq!(&out, b"echo:socks");
}

#[tokio::test(flavor = "multi_thread")]
async fn socks4a_through_dynamic_forward() {
    let srv = TestServer::start(ServerOpts::password("pw")).await;
    let echo = echo_server().await;
    let c = connect(&srv, Some("pw")).await.unwrap();
    let free = TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let id = c.tunnels().0.start(PortForward {
        kind: ForwardKind::Dynamic,
        bind_port: free,
        ..PortForward::default()
    });
    let addr = wait_listening(&c, id).await;
    let mut s = TcpStream::connect(&addr).await.unwrap();
    let mut req = vec![4, 1];
    req.extend_from_slice(&echo.port().to_be_bytes());
    req.extend_from_slice(&[0, 0, 0, 1, 0]);
    req.extend_from_slice(b"localhost\0");
    s.write_all(&req).await.unwrap();
    let mut rep = [0u8; 8];
    s.read_exact(&mut rep).await.unwrap();
    assert_eq!(rep[1], 0x5a, "granted");
    s.write_all(b"v4").await.unwrap();
    let mut out = [0u8; 7];
    s.read_exact(&mut out).await.unwrap();
    assert_eq!(&out, b"echo:v4");
}

#[tokio::test(flavor = "multi_thread")]
async fn remote_forward_reaches_a_local_service() {
    let srv = TestServer::start(ServerOpts::password("pw")).await;
    let echo = echo_server().await;
    let c = connect(&srv, Some("pw")).await.unwrap();
    let free = TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let id = c.tunnels().0.start(PortForward {
        kind: ForwardKind::Remote,
        bind_address: "127.0.0.1".into(),
        bind_port: free,
        dest_host: "127.0.0.1".into(),
        dest_port: echo.port(),
        ..PortForward::default()
    });
    let label = wait_listening(&c, id).await;
    assert!(label.contains(&free.to_string()), "{label}");
    // The test server listens on that port "on the server side".
    assert_eq!(
        round_trip(&format!("127.0.0.1:{free}"), b"rev").await,
        b"echo:rev"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn auto_start_forwards_come_up_with_the_connection() {
    let srv = TestServer::start(ServerOpts::password("pw")).await;
    let echo = echo_server().await;
    let free = TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let mut t = target(srv.addr, "alice");
    t.password = Some("pw".into());
    let mut cfg = config(t);
    cfg.forwards = vec![
        PortForward {
            kind: ForwardKind::Local,
            bind_port: free,
            dest_host: "127.0.0.1".into(),
            dest_port: echo.port(),
            ..PortForward::default()
        },
        PortForward {
            auto_start: false,
            kind: ForwardKind::Dynamic,
            bind_port: 1,
            ..PortForward::default()
        },
    ];
    let c = SshConnection::connect(cfg, Arc::new(MemHostKeys::default()), None)
        .await
        .unwrap();
    let rows = c.tunnels().0.rows();
    assert_eq!(rows.len(), 1, "only auto-start forwards start");
    let addr = wait_listening(&c, rows[0].id).await;
    assert_eq!(round_trip(&addr, b"auto").await, b"echo:auto");
}

#[tokio::test(flavor = "multi_thread")]
async fn interactive_session_publishes_its_tunnels() {
    let srv = TestServer::start(ServerOpts::password("pw")).await;
    let echo = echo_server().await;
    let free = TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let mut t = target(srv.addr, "alice");
    t.password = Some("pw".into());
    let mut cfg = config(t);
    cfg.forwards = vec![PortForward {
        kind: ForwardKind::Local,
        bind_port: free,
        dest_host: "127.0.0.1".into(),
        dest_port: echo.port(),
        ..PortForward::default()
    }];
    let mut r = start(cfg, Arc::new(MemHostKeys::default()));
    r.found("ready$").await;
    let tunnels = r.tunnels.clone().expect("tunnels event");
    let rows = tunnels.0.rows();
    assert_eq!(rows.len(), 1);
    let mut addr = None;
    for _ in 0..100 {
        if let TunnelState::Listening(a) = &tunnels.0.rows()[0].state {
            addr = Some(a.clone());
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(round_trip(&addr.unwrap(), b"pane").await, b"echo:pane");
}

async fn with_policy(
    srv: &TestServer,
    policy: facterm_core::known_hosts::HostKeyPolicy,
    answer: Option<&'static str>,
    keys: Arc<MemHostKeys>,
) -> Result<SshConnection, String> {
    let mut t = target(srv.addr, "alice");
    t.password = Some("pw".into());
    let mut cfg = config(t);
    cfg.host_key_policy = policy;
    let (tx, mut rx) =
        tokio::sync::mpsc::unbounded_channel::<facterm_transports::ssh::PromptRequest>();
    tokio::spawn(async move {
        while let Some(q) = rx.recv().await {
            assert!(q.text.contains("SHA256:"), "{}", q.text);
            let _ = q.reply.send(answer.map(str::to_string));
        }
    });
    SshConnection::connect(cfg, keys, Some(tx)).await
}

#[tokio::test(flavor = "multi_thread")]
async fn host_key_ask_yes_trusts_and_connects() {
    use facterm_core::known_hosts::HostKeyPolicy;
    let srv = TestServer::start(ServerOpts::password("pw")).await;
    let keys = Arc::new(MemHostKeys::default());
    let c = with_policy(&srv, HostKeyPolicy::Ask, Some("yes"), keys.clone())
        .await
        .unwrap();
    assert!(c.exec("x", Duration::from_secs(5)).await.unwrap().success());
    assert_eq!(keys.inner.lock().entries.len(), 1, "key stored");
    // Known now: no question asked even with an answer of "no".
    with_policy(&srv, HostKeyPolicy::Ask, Some("no"), keys)
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn host_key_ask_no_and_strict_refuse() {
    use facterm_core::known_hosts::HostKeyPolicy;
    let srv = TestServer::start(ServerOpts::password("pw")).await;
    let keys = Arc::new(MemHostKeys::default());
    let e = with_policy(&srv, HostKeyPolicy::Ask, Some("no"), keys.clone())
        .await
        .err()
        .unwrap();
    assert!(e.contains("nothing was sent"), "{e}");
    let e = with_policy(&srv, HostKeyPolicy::Strict, None, keys.clone())
        .await
        .err()
        .unwrap();
    assert!(e.contains("strict checking"), "{e}");
    assert!(keys.inner.lock().entries.is_empty());
}
