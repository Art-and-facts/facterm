use facterm_tftp::packet::{Packet, decode, encode};
use facterm_tftp::{ServerConfig, TftpState};
use std::net::SocketAddr;
use std::time::Duration;
use tokio::net::UdpSocket;

async fn server(root: &std::path::Path, allow_write: bool) -> facterm_tftp::ServerHandle {
    ServerConfig {
        root: root.to_path_buf(),
        bind: "127.0.0.1:0".parse().unwrap(),
        allow_write,
    }
    .start()
    .await
    .unwrap()
}

fn kv(k: &str, v: &str) -> (String, String) {
    (k.into(), v.into())
}

async fn recv(s: &UdpSocket) -> (Packet, SocketAddr) {
    let mut b = vec![0u8; 70000];
    let (n, from) = tokio::time::timeout(Duration::from_secs(10), s.recv_from(&mut b))
        .await
        .expect("server answered")
        .unwrap();
    (decode(&b[..n]).unwrap(), from)
}

/// Download `file`; acks every block (works with any windowsize).
async fn get(
    addr: SocketAddr,
    file: &str,
    opts: Vec<(String, String)>,
) -> Result<(Vec<u8>, Vec<(String, String)>), (u16, String)> {
    let s = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let blksize: usize = opts
        .iter()
        .find(|(k, _)| k == "blksize")
        .map(|(_, v)| v.parse().unwrap())
        .unwrap_or(512);
    s.send_to(
        &encode(&Packet::Rrq {
            file: file.into(),
            mode: "octet".into(),
            opts,
        }),
        addr,
    )
    .await
    .unwrap();
    let mut out = Vec::new();
    let mut oack = Vec::new();
    let mut expect: u16 = 1;
    loop {
        let (p, from) = recv(&s).await;
        match p {
            Packet::Oack { opts } => {
                oack = opts;
                s.send_to(&encode(&Packet::Ack { block: 0 }), from)
                    .await
                    .unwrap();
            }
            Packet::Data { block, data } => {
                if block == expect {
                    out.extend_from_slice(&data);
                    expect = expect.wrapping_add(1);
                }
                s.send_to(
                    &encode(&Packet::Ack {
                        block: expect.wrapping_sub(1),
                    }),
                    from,
                )
                .await
                .unwrap();
                if block == expect.wrapping_sub(1) && data.len() < blksize {
                    return Ok((out, oack));
                }
            }
            Packet::Error { code, msg } => return Err((code, msg)),
            other => panic!("unexpected {other:?}"),
        }
    }
}

async fn put(addr: SocketAddr, file: &str, data: &[u8]) -> Result<(), (u16, String)> {
    let s = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    s.send_to(
        &encode(&Packet::Wrq {
            file: file.into(),
            mode: "octet".into(),
            opts: vec![],
        }),
        addr,
    )
    .await
    .unwrap();
    let (p, peer) = recv(&s).await;
    match p {
        Packet::Ack { block: 0 } => {}
        Packet::Error { code, msg } => return Err((code, msg)),
        other => panic!("{other:?}"),
    }
    let mut block: u16 = 1;
    let mut chunks: Vec<&[u8]> = data.chunks(512).collect();
    if data.len().is_multiple_of(512) {
        chunks.push(&[]);
    }
    for c in chunks {
        s.send_to(
            &encode(&Packet::Data {
                block,
                data: c.to_vec(),
            }),
            peer,
        )
        .await
        .unwrap();
        match recv(&s).await.0 {
            Packet::Ack { block: b } if b == block => {}
            Packet::Error { code, msg } => return Err((code, msg)),
            other => panic!("{other:?}"),
        }
        block = block.wrapping_add(1);
    }
    Ok(())
}

fn bytes(n: usize) -> Vec<u8> {
    (0..n).map(|i| (i * 7 % 251) as u8).collect()
}

#[tokio::test]
async fn read_small_and_exact_multiple_of_blksize() {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("small.cfg"), b"hostname r1\n").unwrap();
    std::fs::write(d.path().join("exact.bin"), bytes(1024)).unwrap();
    std::fs::write(d.path().join("empty"), b"").unwrap();
    let srv = server(d.path(), false).await;
    assert_eq!(
        get(srv.local_addr(), "small.cfg", vec![]).await.unwrap().0,
        b"hostname r1\n"
    );
    assert_eq!(
        get(srv.local_addr(), "exact.bin", vec![]).await.unwrap().0,
        bytes(1024)
    );
    assert_eq!(get(srv.local_addr(), "empty", vec![]).await.unwrap().0, b"");
}

#[tokio::test]
async fn read_with_blksize_tsize_windowsize() {
    let d = tempfile::tempdir().unwrap();
    let data = bytes(300_000);
    std::fs::write(d.path().join("fw.bin"), &data).unwrap();
    let srv = server(d.path(), false).await;
    let mut ev = srv.events();
    let (got, oack) = get(
        srv.local_addr(),
        "fw.bin",
        vec![
            kv("blksize", "1428"),
            kv("tsize", "0"),
            kv("windowsize", "8"),
            kv("timeout", "2"),
        ],
    )
    .await
    .unwrap();
    assert_eq!(got, data);
    assert!(oack.contains(&kv("tsize", "300000")), "{oack:?}");
    assert!(oack.contains(&kv("blksize", "1428")));
    assert!(oack.contains(&kv("windowsize", "8")));
    // Final event: done with every byte counted.
    loop {
        let e = tokio::time::timeout(Duration::from_secs(5), ev.recv())
            .await
            .unwrap()
            .unwrap();
        if e.state != TftpState::Active {
            assert_eq!(
                (e.state, e.bytes, e.total, e.write),
                (TftpState::Done, 300_000, Some(300_000), false)
            );
            break;
        }
    }
}

#[tokio::test]
async fn large_file_wraps_block_numbers() {
    let d = tempfile::tempdir().unwrap();
    // 70 000 blocks of 8 bytes: past the 16-bit block counter.
    let data = bytes(8 * 70_000 + 3);
    std::fs::write(d.path().join("big"), &data).unwrap();
    let srv = server(d.path(), false).await;
    let (got, _) = get(
        srv.local_addr(),
        "big",
        vec![kv("blksize", "8"), kv("windowsize", "64")],
    )
    .await
    .unwrap();
    assert_eq!(got.len(), data.len());
    assert_eq!(got, data);
}

#[tokio::test]
async fn write_when_allowed() {
    let d = tempfile::tempdir().unwrap();
    let srv = server(d.path(), true).await;
    let data = bytes(5000);
    put(srv.local_addr(), "backup.cfg", &data).await.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(std::fs::read(d.path().join("backup.cfg")).unwrap(), data);
    assert!(!d.path().join("backup.cfg.part").exists());
    put(srv.local_addr(), "exact", &bytes(1024)).await.unwrap();
}

#[tokio::test]
async fn write_refused_when_disabled() {
    let d = tempfile::tempdir().unwrap();
    let srv = server(d.path(), false).await;
    let (code, msg) = put(srv.local_addr(), "x.cfg", b"x").await.unwrap_err();
    assert_eq!(code, 2);
    assert!(msg.contains("disabled"), "{msg}");
    assert!(!d.path().join("x.cfg").exists());
}

#[tokio::test]
async fn traversal_refused_over_the_wire() {
    let outer = tempfile::tempdir().unwrap();
    let root = outer.path().join("root");
    std::fs::create_dir(&root).unwrap();
    std::fs::write(outer.path().join("secret"), b"s").unwrap();
    let srv = server(&root, true).await;
    for name in ["../secret", "/etc/passwd", "a\\..\\..\\secret", "C:\\x"] {
        let (code, _) = get(srv.local_addr(), name, vec![]).await.unwrap_err();
        assert_eq!(code, 2, "{name}");
    }
    let (code, _) = put(srv.local_addr(), "../evil", b"x").await.unwrap_err();
    assert_eq!(code, 2);
    assert!(!outer.path().join("evil").exists());
}

#[tokio::test]
async fn missing_file_error_1() {
    let d = tempfile::tempdir().unwrap();
    let srv = server(d.path(), false).await;
    assert_eq!(
        get(srv.local_addr(), "nope.bin", vec![])
            .await
            .unwrap_err()
            .0,
        1
    );
}

#[tokio::test]
async fn client_vanishes_slot_freed() {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("f"), bytes(5000)).unwrap();
    let srv = server(d.path(), false).await;
    let mut ev = srv.events();
    // Ask, then never acknowledge (timeout 1 s → gives up after 5 retries).
    let s = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    s.send_to(
        &encode(&Packet::Rrq {
            file: "f".into(),
            mode: "octet".into(),
            opts: vec![kv("timeout", "1")],
        }),
        srv.local_addr(),
    )
    .await
    .unwrap();
    let end = tokio::time::Instant::now() + Duration::from_secs(15);
    loop {
        let e = tokio::time::timeout_at(end, ev.recv())
            .await
            .expect("gave up in time")
            .unwrap();
        if let TftpState::Error(m) = e.state {
            assert!(m.contains("stopped answering"), "{m}");
            break;
        }
    }
    // Still serving others.
    assert_eq!(
        get(srv.local_addr(), "f", vec![]).await.unwrap().0,
        bytes(5000)
    );
}

#[tokio::test]
async fn bind_in_use_is_error() {
    let d = tempfile::tempdir().unwrap();
    let a = server(d.path(), false).await;
    let err = ServerConfig {
        root: d.path().to_path_buf(),
        bind: a.local_addr(),
        allow_write: false,
    }
    .start()
    .await
    .err()
    .unwrap();
    assert!(err.contains("already in use"), "{err}");
}

#[tokio::test]
async fn duplicate_acks_do_not_postpone_the_resend() {
    // DATA 2 is "lost"; the client keeps re-ACKing block 1 every 300 ms
    // (shorter than the 2 s timeout). The server must still resend DATA 2.
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("f"), bytes(512 * 3)).unwrap();
    let srv = server(d.path(), false).await;
    let s = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    s.send_to(
        &encode(&Packet::Rrq {
            file: "f".into(),
            mode: "octet".into(),
            opts: vec![kv("timeout", "2")],
        }),
        srv.local_addr(),
    )
    .await
    .unwrap();
    let (p, peer) = recv(&s).await;
    assert!(matches!(p, Packet::Oack { .. }));
    s.send_to(&encode(&Packet::Ack { block: 0 }), peer)
        .await
        .unwrap();
    assert!(matches!(recv(&s).await.0, Packet::Data { block: 1, .. }));
    s.send_to(&encode(&Packet::Ack { block: 1 }), peer)
        .await
        .unwrap();
    assert!(matches!(recv(&s).await.0, Packet::Data { block: 2, .. })); // dropped by us
    let t0 = std::time::Instant::now();
    let mut buf = vec![0u8; 2048];
    loop {
        assert!(
            t0.elapsed() < Duration::from_secs(6),
            "server never resent DATA 2"
        );
        s.send_to(&encode(&Packet::Ack { block: 1 }), peer)
            .await
            .unwrap();
        if let Ok(Ok((n, _))) =
            tokio::time::timeout(Duration::from_millis(300), s.recv_from(&mut buf)).await
            && matches!(decode(&buf[..n]).unwrap(), Packet::Data { block: 2, .. })
        {
            break;
        }
    }
}
