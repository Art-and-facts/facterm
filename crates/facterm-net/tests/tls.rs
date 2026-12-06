//! TLS inspection against local rustls servers using the test PKI in
//! tests/fixtures/tls (CA + leaf for localhost, expired leaf, self-signed RSA).

mod common;

use common::*;
use facterm_net::Report;
use facterm_net::tls::{StartTls, TlsOptions, Verdict, inspect};
use facterm_net::x509::{parse_certificate, pem_certificates};
use std::time::Duration;

fn opts_with_ca() -> TlsOptions {
    TlsOptions {
        trust_anchors: Some(vec![ca_der()]),
        timeout: Duration::from_secs(10),
        ..TlsOptions::default()
    }
}

#[test]
fn x509_leaf_fields() {
    let der = pem_certificates(&fixture("tls/leaf_cert.pem")).remove(0);
    let c = parse_certificate(&der).unwrap();
    assert_eq!(c.subject, "CN=localhost, O=facterm test");
    assert_eq!(c.issuer, "CN=facterm test CA, O=facterm test");
    assert_eq!(c.common_name.as_deref(), Some("localhost"));
    assert_eq!(c.sans, ["DNS:localhost", "IP:127.0.0.1", "IP:::1"]);
    assert_eq!(c.serial, "12:34");
    assert_eq!(c.signature_algorithm, "ecdsa-with-SHA256");
    assert_eq!(c.key_type, "EC P-256");
    assert_eq!(c.key_bits, Some(256));
    assert_eq!(c.not_after, "2126-11-10T11:52:38Z"); // GeneralizedTime
    assert_eq!(
        c.sha256_fingerprint,
        "18:9F:7E:E6:91:67:AE:4F:B0:4E:59:69:71:8E:96:6D:01:84:86:10:44:E0:A3:2C:5E:05:04:B2:37:D5:74:3E"
    );
    assert!(!c.is_ca);
    assert!(!c.self_issued);
    assert!(c.days_left > 30_000);
    assert!(c.matches_host("localhost"));
    assert!(c.matches_host("127.0.0.1"));
    assert!(c.matches_host("[::1]"));
    assert!(!c.matches_host("example.com"));
}

#[test]
fn x509_rsa_and_expired() {
    let der = pem_certificates(&fixture("tls/rsa_cert.pem")).remove(0);
    let c = parse_certificate(&der).unwrap();
    assert_eq!(c.subject, "CN=rsa.test, O=facterm test, C=FR");
    assert_eq!(c.key_type, "RSA");
    assert_eq!(c.key_bits, Some(2048));
    assert_eq!(c.signature_algorithm, "sha256WithRSAEncryption");
    assert!(c.self_issued);
    assert!(c.is_ca);
    assert!(c.matches_host("www.rsa.test"));
    assert!(!c.matches_host("a.b.rsa.test"));
    assert_eq!(
        c.sha256_fingerprint,
        "E6:30:EB:F1:E1:E6:9D:27:2C:D0:10:10:69:54:91:48:8C:89:05:7D:90:90:AD:45:18:E1:22:ED:78:E4:12:BA"
    );

    let der = pem_certificates(&fixture("tls/expired_cert.pem")).remove(0);
    let c = parse_certificate(&der).unwrap();
    assert_eq!(c.not_before, "2000-01-01T00:00:00Z"); // UTCTime
    assert_eq!(c.not_after, "2001-01-01T00:00:00Z");
    assert!(c.days_left < 0);
    assert_eq!(c.serial, "12:35");

    // Truncated DER never panics.
    for cut in [0, 1, 10, der.len() / 2, der.len() - 1] {
        assert!(parse_certificate(&der[..cut]).is_err());
    }
}

#[tokio::test]
async fn trusted_chain() {
    let cfg = server_config(
        "tls/leaf_cert.pem",
        Some("tls/ca_cert.pem"),
        "tls/leaf_key.pem",
    );
    let addr = tls_server(cfg, 1, None, ignore_after_handshake);
    let r = inspect(
        "127.0.0.1",
        addr.port(),
        &TlsOptions {
            sni: Some("localhost".into()),
            ..opts_with_ca()
        },
    )
    .await
    .unwrap();
    assert!(r.verification.verified, "{:?}", r.verification);
    assert_eq!(r.verification.verdict, Verdict::Trusted);
    assert_eq!(r.protocol, "TLS 1.3");
    assert!(r.cipher_suite.starts_with("TLS13_"), "{}", r.cipher_suite);
    assert_eq!(r.alpn.as_deref(), Some("http/1.1"));
    assert_eq!(r.chain.len(), 2);
    assert_eq!(r.chain[0].common_name.as_deref(), Some("localhost"));
    assert!(r.chain[1].is_ca);
    let text = r.to_text();
    assert!(text.contains("trusted"));
    assert!(text.contains("SHA-256"));
    assert!(r.to_json().contains("\"verdict\": \"trusted\""));
}

#[tokio::test]
async fn ip_san_is_verified() {
    let cfg = server_config(
        "tls/leaf_cert.pem",
        Some("tls/ca_cert.pem"),
        "tls/leaf_key.pem",
    );
    let addr = tls_server(cfg, 1, None, ignore_after_handshake);
    let r = inspect("127.0.0.1", addr.port(), &opts_with_ca())
        .await
        .unwrap();
    assert_eq!(r.verification.verdict, Verdict::Trusted);
}

#[tokio::test]
async fn hostname_mismatch() {
    let cfg = server_config(
        "tls/leaf_cert.pem",
        Some("tls/ca_cert.pem"),
        "tls/leaf_key.pem",
    );
    let addr = tls_server(cfg, 1, None, ignore_after_handshake);
    let r = inspect(
        "127.0.0.1",
        addr.port(),
        &TlsOptions {
            sni: Some("wrong.example".into()),
            ..opts_with_ca()
        },
    )
    .await
    .unwrap();
    assert!(!r.verification.verified);
    assert_eq!(r.verification.verdict, Verdict::HostnameMismatch);
    assert!(!r.verification.hostname_matches);
    assert_eq!(r.chain.len(), 2, "chain captured despite failure");
}

#[tokio::test]
async fn expired_certificate() {
    let cfg = server_config(
        "tls/expired_cert.pem",
        Some("tls/ca_cert.pem"),
        "tls/expired_key.pem",
    );
    let addr = tls_server(cfg, 1, None, ignore_after_handshake);
    let r = inspect("localhost", addr.port(), &opts_with_ca()).await;
    // "localhost" may resolve to ::1 first where nothing listens; use IP.
    let r = match r {
        Ok(r) => r,
        Err(_) => inspect(
            "127.0.0.1",
            addr.port(),
            &TlsOptions {
                sni: Some("localhost".into()),
                ..opts_with_ca()
            },
        )
        .await
        .unwrap(),
    };
    assert_eq!(r.verification.verdict, Verdict::Expired);
    assert!(r.verification.expired);
    assert!(r.chain[0].days_left < 0);
}

#[tokio::test]
async fn self_signed_certificate() {
    let cfg = server_config("tls/rsa_cert.pem", None, "tls/rsa_key.pem");
    let addr = tls_server(cfg, 1, None, ignore_after_handshake);
    let r = inspect(
        "127.0.0.1",
        addr.port(),
        &TlsOptions {
            sni: Some("rsa.test".into()),
            ..opts_with_ca()
        },
    )
    .await
    .unwrap();
    assert!(!r.verification.verified);
    assert!(r.verification.self_signed);
    assert_eq!(r.verification.verdict, Verdict::SelfSigned);
    assert_eq!(r.chain[0].key_bits, Some(2048));
}

#[tokio::test]
async fn platform_verifier_rejects_private_ca() {
    let cfg = server_config(
        "tls/leaf_cert.pem",
        Some("tls/ca_cert.pem"),
        "tls/leaf_key.pem",
    );
    let addr = tls_server(cfg, 1, None, ignore_after_handshake);
    let r = inspect(
        "127.0.0.1",
        addr.port(),
        &TlsOptions {
            sni: Some("localhost".into()),
            timeout: Duration::from_secs(20),
            ..TlsOptions::default()
        },
    )
    .await
    .unwrap();
    assert!(!r.verification.verified);
    assert_eq!(r.verification.verifier, "platform");
    assert_eq!(r.chain.len(), 2);
}

#[tokio::test]
async fn smtp_starttls() {
    let cfg = server_config(
        "tls/leaf_cert.pem",
        Some("tls/ca_cert.pem"),
        "tls/leaf_key.pem",
    );
    let addr = tls_server(cfg, 1, Some(smtp_pre), ignore_after_handshake);
    let r = inspect(
        "127.0.0.1",
        addr.port(),
        &TlsOptions {
            sni: Some("localhost".into()),
            starttls: Some(StartTls::Smtp),
            ..opts_with_ca()
        },
    )
    .await
    .unwrap();
    assert_eq!(r.verification.verdict, Verdict::Trusted);
    assert_eq!(r.starttls, Some(StartTls::Smtp));
}

#[tokio::test]
async fn not_tls_times_out_or_fails() {
    // A server that accepts and stays silent: the time limit applies.
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        let (_s, _) = l.accept().await.unwrap();
        tokio::time::sleep(Duration::from_secs(5)).await;
    });
    let e = inspect(
        "127.0.0.1",
        port,
        &TlsOptions {
            timeout: Duration::from_millis(300),
            ..opts_with_ca()
        },
    )
    .await
    .unwrap_err();
    assert!(matches!(e, facterm_net::NetError::Timeout(_)), "{e}");
}

#[tokio::test]
async fn garbage_server_is_an_error() {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        use tokio::io::AsyncWriteExt;
        let (mut s, _) = l.accept().await.unwrap();
        let _ = s.write_all(b"SSH-2.0-OpenSSH_9.9\r\n").await;
        tokio::time::sleep(Duration::from_secs(1)).await;
    });
    assert!(inspect("127.0.0.1", port, &opts_with_ca()).await.is_err());
}
