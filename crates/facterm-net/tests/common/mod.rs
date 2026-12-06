//! Shared helpers for the local (no internet) network tests.
#![allow(dead_code)]

use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::{ServerConfig, ServerConnection, StreamOwned};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::time::Duration;

pub fn fixture(path: &str) -> String {
    let p = format!("{}/tests/fixtures/{path}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{p}: {e}"))
}

pub fn ca_der() -> Vec<u8> {
    facterm_net::x509::pem_certificates(&fixture("tls/ca_cert.pem")).remove(0)
}

/// Server config for `cert` (+ optional extra chain PEM) and `key`.
pub fn server_config(cert: &str, chain: Option<&str>, key: &str) -> Arc<ServerConfig> {
    let mut certs: Vec<CertificateDer<'static>> =
        CertificateDer::pem_slice_iter(fixture(cert).as_bytes())
            .map(|c| c.unwrap())
            .collect();
    if let Some(ch) = chain {
        certs.extend(CertificateDer::pem_slice_iter(fixture(ch).as_bytes()).map(|c| c.unwrap()));
    }
    let key = PrivateKeyDer::from_pem_slice(fixture(key).as_bytes()).unwrap();
    let mut cfg =
        ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(certs, key)
            .unwrap();
    cfg.alpn_protocols = vec![b"http/1.1".to_vec()];
    Arc::new(cfg)
}

pub type TlsSock = StreamOwned<ServerConnection, TcpStream>;

/// Blocking TLS server in a thread; `handler` runs after the handshake for
/// each of up to `max_conns` connections. `pre` runs on the plain socket
/// first (for STARTTLS).
pub fn tls_server(
    cfg: Arc<ServerConfig>,
    max_conns: usize,
    pre: Option<fn(&mut TcpStream)>,
    handler: fn(&mut TlsSock),
) -> SocketAddr {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap();
    std::thread::spawn(move || {
        for _ in 0..max_conns {
            let Ok((mut sock, _)) = l.accept() else {
                return;
            };
            let cfg = cfg.clone();
            std::thread::spawn(move || {
                sock.set_read_timeout(Some(Duration::from_secs(10))).ok();
                if let Some(p) = pre {
                    p(&mut sock);
                }
                let conn = ServerConnection::new(cfg).unwrap();
                let mut s = StreamOwned::new(conn, sock);
                while s.conn.is_handshaking() {
                    if s.conn.complete_io(&mut s.sock).is_err() {
                        return;
                    }
                }
                handler(&mut s);
            });
        }
    });
    addr
}

pub fn ignore_after_handshake(s: &mut TlsSock) {
    let mut b = [0u8; 1024];
    let _ = s.read(&mut b);
}

/// Read an HTTP request head from a TLS socket.
pub fn read_head<R: Read>(r: &mut R) -> String {
    let mut buf = Vec::new();
    let mut b = [0u8; 1];
    while !buf.ends_with(b"\r\n\r\n") {
        match r.read(&mut b) {
            Ok(1) => buf.push(b[0]),
            _ => break,
        }
    }
    String::from_utf8_lossy(&buf).into_owned()
}

pub fn smtp_pre(sock: &mut TcpStream) {
    sock.write_all(b"220 mock.example ESMTP\r\n").unwrap();
    let mut r = BufReader::new(sock.try_clone().unwrap());
    let mut line = String::new();
    r.read_line(&mut line).unwrap();
    assert!(line.starts_with("EHLO"), "{line}");
    sock.write_all(b"250-mock.example\r\n250-PIPELINING\r\n250 STARTTLS\r\n")
        .unwrap();
    line.clear();
    r.read_line(&mut line).unwrap();
    assert_eq!(line.trim(), "STARTTLS");
    sock.write_all(b"220 Ready to start TLS\r\n").unwrap();
}
