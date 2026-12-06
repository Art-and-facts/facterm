//! TLS inspection: protocol, cipher suite, ALPN and the full certificate
//! chain, plus the verification verdict of the platform verifier.
//!
//! The handshake always completes (a recording verifier captures the chain
//! and the verdict, then accepts) so that the chain can be shown even when
//! it is untrusted, expired or for another name. Nothing is sent after the
//! handshake: the connection is closed immediately.
//!
//! Uses rustls with the *ring* provider and `rustls-platform-verifier`
//! (or caller-supplied trust anchors). Optional STARTTLS for SMTP, IMAP
//! and POP3.

use crate::tlsio::TlsStream;
use crate::util::{ms, now_unix, resolve, validate_host, with_timeout};
use crate::x509::{CertInfo, parse_certificate};
use crate::{NetError, Report, Result};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::CryptoProvider;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{
    CertificateError, ClientConfig, DigitallySignedStruct, RootCertStore, SignatureScheme,
};
use serde::Serialize;
use std::fmt::Write as _;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

/// Plain-text protocols upgraded with STARTTLS.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum StartTls {
    Smtp,
    Imap,
    Pop3,
}

/// Options of [`inspect`].
#[derive(Debug, Clone)]
pub struct TlsOptions {
    /// SNI / name to verify. Defaults to the host argument.
    pub sni: Option<String>,
    /// ALPN protocols offered.
    pub alpn: Vec<String>,
    /// Time limit of the whole operation.
    pub timeout: Duration,
    pub starttls: Option<StartTls>,
    /// DER trust anchors. `None` = platform verifier (OS trust store).
    pub trust_anchors: Option<Vec<Vec<u8>>>,
}

impl Default for TlsOptions {
    fn default() -> Self {
        Self {
            sni: None,
            alpn: vec!["h2".into(), "http/1.1".into()],
            timeout: Duration::from_secs(10),
            starttls: None,
            trust_anchors: None,
        }
    }
}

/// Summary verdict of the verification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Trusted,
    Expired,
    NotYetValid,
    HostnameMismatch,
    SelfSigned,
    UntrustedIssuer,
    Revoked,
    Invalid,
}

impl Verdict {
    pub fn label(self) -> &'static str {
        match self {
            Verdict::Trusted => "trusted",
            Verdict::Expired => "EXPIRED certificate",
            Verdict::NotYetValid => "certificate NOT YET VALID",
            Verdict::HostnameMismatch => "HOSTNAME MISMATCH",
            Verdict::SelfSigned => "SELF-SIGNED certificate (not trusted)",
            Verdict::UntrustedIssuer => "UNTRUSTED issuer (unknown CA / incomplete chain)",
            Verdict::Revoked => "REVOKED certificate",
            Verdict::Invalid => "INVALID certificate",
        }
    }
}

/// Verification details.
#[derive(Debug, Clone, Serialize)]
pub struct Verification {
    pub verified: bool,
    pub verdict: Verdict,
    /// Verifier error message, when verification failed.
    pub error: Option<String>,
    /// Independent checks on the leaf certificate.
    pub hostname_matches: bool,
    pub expired: bool,
    pub not_yet_valid: bool,
    pub self_signed: bool,
    /// "platform" or "custom trust anchors".
    pub verifier: String,
}

/// Result of [`inspect`].
#[derive(Debug, Clone, Serialize)]
pub struct TlsReport {
    pub host: String,
    pub port: u16,
    pub sni: String,
    pub address: SocketAddr,
    pub starttls: Option<StartTls>,
    pub connect_ms: f64,
    pub handshake_ms: f64,
    pub protocol: String,
    pub cipher_suite: String,
    pub alpn: Option<String>,
    pub verification: Verification,
    /// Leaf first, as sent by the server.
    pub chain: Vec<CertInfo>,
}

impl Report for TlsReport {
    fn to_text(&self) -> String {
        let mut s = format!(
            "TLS {}:{} (SNI {}) via {}{}\n",
            self.host,
            self.port,
            self.sni,
            self.address,
            match self.starttls {
                Some(p) => format!(", STARTTLS {p:?}"),
                None => String::new(),
            }
        );
        let _ = writeln!(
            s,
            "Connect {:.1} ms, handshake {:.1} ms",
            self.connect_ms, self.handshake_ms
        );
        let _ = writeln!(s, "Protocol:     {}", self.protocol);
        let _ = writeln!(s, "Cipher suite: {}", self.cipher_suite);
        let _ = writeln!(
            s,
            "ALPN:         {}",
            self.alpn.as_deref().unwrap_or("(none)")
        );
        let v = &self.verification;
        let _ = writeln!(s, "Verification: {} ({})", v.verdict.label(), v.verifier);
        if let Some(e) = &v.error {
            let _ = writeln!(s, "  verifier says: {e}");
        }
        let _ = writeln!(
            s,
            "  hostname matches: {}, expired: {}, self-signed: {}",
            v.hostname_matches, v.expired, v.self_signed
        );
        for (i, c) in self.chain.iter().enumerate() {
            let _ = writeln!(s, "\nCertificate #{i}");
            let _ = writeln!(s, "  Subject:    {}", c.subject);
            let _ = writeln!(s, "  Issuer:     {}", c.issuer);
            if !c.sans.is_empty() {
                let _ = writeln!(s, "  SANs:       {}", c.sans.join(", "));
            }
            let _ = writeln!(s, "  Valid from: {}", c.not_before);
            let _ = writeln!(
                s,
                "  Valid to:   {} ({} days left)",
                c.not_after, c.days_left
            );
            let _ = writeln!(s, "  Serial:     {}", c.serial);
            let _ = writeln!(s, "  Signature:  {}", c.signature_algorithm);
            let _ = writeln!(
                s,
                "  Key:        {}{}",
                c.key_type,
                c.key_bits.map(|b| format!(" {b} bits")).unwrap_or_default()
            );
            let _ = writeln!(s, "  SHA-256:    {}", c.sha256_fingerprint);
            if c.is_ca {
                let _ = writeln!(s, "  CA:         yes");
            }
        }
        s
    }
}

// ------------------------------------------------------------ verifier

#[derive(Debug, Default)]
pub(crate) struct Captured {
    pub chain: Vec<Vec<u8>>,
    pub result: Option<std::result::Result<(), rustls::Error>>,
}

/// Wraps the real verifier, records the chain and the verdict, and lets
/// the handshake continue whatever the verdict.
#[derive(Debug)]
struct RecordingVerifier {
    inner: Arc<dyn ServerCertVerifier>,
    captured: Arc<Mutex<Captured>>,
}

impl ServerCertVerifier for RecordingVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp_response: &[u8],
        now: UnixTime,
    ) -> std::result::Result<ServerCertVerified, rustls::Error> {
        let r = self
            .inner
            .verify_server_cert(end_entity, intermediates, server_name, ocsp_response, now)
            .map(|_| ());
        if let Ok(mut c) = self.captured.lock() {
            c.chain = std::iter::once(end_entity)
                .chain(intermediates.iter())
                .map(|c| c.to_vec())
                .collect();
            c.result = Some(r);
        }
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        self.inner.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        self.inner.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.inner.supported_verify_schemes()
    }
}

pub(crate) fn provider() -> Arc<CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

/// Client config with the recording verifier. Returns the capture slot.
pub(crate) fn client_config(
    trust_anchors: Option<&[Vec<u8>]>,
    alpn: &[String],
) -> Result<(Arc<ClientConfig>, Arc<Mutex<Captured>>)> {
    let provider = provider();
    let inner: Arc<dyn ServerCertVerifier> = match trust_anchors {
        Some(anchors) => {
            let mut roots = RootCertStore::empty();
            for a in anchors {
                roots
                    .add(CertificateDer::from(a.clone()))
                    .map_err(|e| NetError::InvalidInput(format!("bad trust anchor: {e}")))?;
            }
            rustls::client::WebPkiServerVerifier::builder_with_provider(
                Arc::new(roots),
                provider.clone(),
            )
            .build()
            .map_err(|e| NetError::Tls(e.to_string()))?
        }
        None => Arc::new(rustls_platform_verifier::Verifier::new(provider.clone())?),
    };
    let captured = Arc::new(Mutex::new(Captured::default()));
    let verifier = RecordingVerifier {
        inner,
        captured: captured.clone(),
    };
    let mut cfg = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(verifier))
        .with_no_client_auth();
    cfg.alpn_protocols = alpn.iter().map(|a| a.as_bytes().to_vec()).collect();
    Ok((Arc::new(cfg), captured))
}

pub(crate) fn server_name(sni: &str) -> Result<ServerName<'static>> {
    let s = crate::util::strip_brackets(sni.trim()).to_string();
    ServerName::try_from(s).map_err(|e| NetError::InvalidInput(format!("bad TLS name: {e}")))
}

pub(crate) fn protocol_name(conn: &rustls::ClientConnection) -> String {
    match conn.protocol_version() {
        Some(rustls::ProtocolVersion::TLSv1_3) => "TLS 1.3".into(),
        Some(rustls::ProtocolVersion::TLSv1_2) => "TLS 1.2".into(),
        Some(v) => format!("{v:?}"),
        None => "unknown".into(),
    }
}

pub(crate) fn cipher_name(conn: &rustls::ClientConnection) -> String {
    conn.negotiated_cipher_suite()
        .map(|c| format!("{:?}", c.suite()))
        .unwrap_or_else(|| "unknown".into())
}

/// Build the verification summary from the captured verdict and the leaf.
pub(crate) fn assess(
    captured: &Captured,
    chain: &[CertInfo],
    name: &str,
    verifier: &str,
) -> Verification {
    let now = now_unix();
    let leaf = chain.first();
    let hostname_matches = leaf.map(|c| c.matches_host(name)).unwrap_or(false);
    let expired = leaf.map(|c| c.is_expired_at(now)).unwrap_or(false);
    let not_yet_valid = leaf.map(|c| c.is_not_yet_valid_at(now)).unwrap_or(false);
    let self_signed = chain.len() == 1 && leaf.map(|c| c.self_issued).unwrap_or(false);
    let (verified, error, verdict) = match &captured.result {
        Some(Ok(())) => (true, None, Verdict::Trusted),
        Some(Err(e)) => {
            let v = match e {
                rustls::Error::InvalidCertificate(ce) => match ce {
                    CertificateError::Expired | CertificateError::ExpiredContext { .. } => {
                        Verdict::Expired
                    }
                    CertificateError::NotValidYet | CertificateError::NotValidYetContext { .. } => {
                        Verdict::NotYetValid
                    }
                    CertificateError::NotValidForName
                    | CertificateError::NotValidForNameContext { .. } => Verdict::HostnameMismatch,
                    CertificateError::Revoked => Verdict::Revoked,
                    CertificateError::UnknownIssuer => Verdict::UntrustedIssuer,
                    _ => Verdict::Invalid,
                },
                _ => Verdict::Invalid,
            };
            // Platform verifiers may report a generic error: refine it with
            // our own checks (most specific first).
            let v = match v {
                Verdict::Invalid | Verdict::UntrustedIssuer => {
                    if expired {
                        Verdict::Expired
                    } else if not_yet_valid {
                        Verdict::NotYetValid
                    } else if !hostname_matches {
                        Verdict::HostnameMismatch
                    } else if self_signed {
                        Verdict::SelfSigned
                    } else {
                        v
                    }
                }
                v => v,
            };
            (false, Some(e.to_string()), v)
        }
        None => (
            false,
            Some("no certificate was presented".into()),
            Verdict::Invalid,
        ),
    };
    Verification {
        verified,
        verdict,
        error,
        hostname_matches,
        expired,
        not_yet_valid,
        self_signed,
        verifier: verifier.into(),
    }
}

// ------------------------------------------------------------ STARTTLS

const MAX_LINE: usize = 8192;

async fn read_line(s: &mut TcpStream) -> Result<String> {
    let mut line = Vec::new();
    let mut b = [0u8; 1];
    loop {
        let n = s.read(&mut b).await?;
        if n == 0 {
            return Err(NetError::Protocol(
                "connection closed during STARTTLS".into(),
            ));
        }
        if b[0] == b'\n' {
            break;
        }
        line.push(b[0]);
        if line.len() > MAX_LINE {
            return Err(NetError::Protocol("line too long".into()));
        }
    }
    if line.last() == Some(&b'\r') {
        line.pop();
    }
    Ok(String::from_utf8_lossy(&line).into_owned())
}

/// Read a (possibly multi-line) SMTP reply; returns (code, lines).
async fn smtp_reply(s: &mut TcpStream) -> Result<(u16, Vec<String>)> {
    let mut lines = Vec::new();
    for _ in 0..200 {
        let l = read_line(s).await?;
        let code: u16 = l
            .get(..3)
            .and_then(|c| c.parse().ok())
            .ok_or_else(|| NetError::Protocol(format!("bad SMTP reply {l:?}")))?;
        let more = l.as_bytes().get(3) == Some(&b'-');
        lines.push(l);
        if !more {
            return Ok((code, lines));
        }
    }
    Err(NetError::Protocol("SMTP reply too long".into()))
}

async fn starttls(s: &mut TcpStream, proto: StartTls) -> Result<()> {
    match proto {
        StartTls::Smtp => {
            let (code, l) = smtp_reply(s).await?;
            if code != 220 {
                return Err(NetError::Protocol(format!(
                    "SMTP greeting: {}",
                    l.join(" | ")
                )));
            }
            s.write_all(b"EHLO facterm.invalid\r\n").await?;
            let (code, l) = smtp_reply(s).await?;
            if code != 250 {
                return Err(NetError::Protocol(format!(
                    "EHLO refused: {}",
                    l.join(" | ")
                )));
            }
            if !l.iter().any(|x| {
                x.get(4..)
                    .unwrap_or("")
                    .to_ascii_uppercase()
                    .starts_with("STARTTLS")
            }) {
                return Err(NetError::Protocol("server does not offer STARTTLS".into()));
            }
            s.write_all(b"STARTTLS\r\n").await?;
            let (code, l) = smtp_reply(s).await?;
            if code != 220 {
                return Err(NetError::Protocol(format!(
                    "STARTTLS refused: {}",
                    l.join(" | ")
                )));
            }
        }
        StartTls::Imap => {
            let g = read_line(s).await?;
            if !g.starts_with("* OK") {
                return Err(NetError::Protocol(format!("IMAP greeting: {g}")));
            }
            s.write_all(b"a1 STARTTLS\r\n").await?;
            for _ in 0..100 {
                let l = read_line(s).await?;
                if let Some(rest) = l.strip_prefix("a1 ") {
                    if rest.to_ascii_uppercase().starts_with("OK") {
                        return Ok(());
                    }
                    return Err(NetError::Protocol(format!("STARTTLS refused: {l}")));
                }
            }
            return Err(NetError::Protocol("no IMAP STARTTLS answer".into()));
        }
        StartTls::Pop3 => {
            let g = read_line(s).await?;
            if !g.starts_with("+OK") {
                return Err(NetError::Protocol(format!("POP3 greeting: {g}")));
            }
            s.write_all(b"STLS\r\n").await?;
            let l = read_line(s).await?;
            if !l.starts_with("+OK") {
                return Err(NetError::Protocol(format!("STLS refused: {l}")));
            }
        }
    }
    Ok(())
}

// ------------------------------------------------------------ inspect

/// Connect, (optionally STARTTLS), handshake and report.
pub async fn inspect(host: &str, port: u16, opts: &TlsOptions) -> Result<TlsReport> {
    if port == 0 {
        return Err(NetError::InvalidInput("port must be 1-65535".into()));
    }
    let host = validate_host(host)?;
    let sni = match &opts.sni {
        Some(s) if !s.trim().is_empty() => validate_host(s)?,
        _ => host.clone(),
    };
    let name = server_name(&sni)?;
    let (cfg, captured) = client_config(opts.trust_anchors.as_deref(), &opts.alpn)?;
    let verifier = if opts.trust_anchors.is_some() {
        "custom trust anchors"
    } else {
        "platform"
    };
    with_timeout(opts.timeout, "TLS inspection", async {
        let addrs = resolve(&host, port, opts.timeout).await?;
        let start = Instant::now();
        let mut last = NetError::Io("no address".into());
        let mut conn = None;
        for a in addrs {
            match TcpStream::connect(a).await {
                Ok(s) => {
                    conn = Some((s, a));
                    break;
                }
                Err(e) => last = NetError::Io(format!("connect {a}: {e}")),
            }
        }
        let (mut tcp, address) = conn.ok_or(last)?;
        let connect_ms = ms(start.elapsed());
        if let Some(p) = opts.starttls {
            starttls(&mut tcp, p).await?;
        }
        let hs = Instant::now();
        let client = rustls::ClientConnection::new(cfg, name)?;
        let mut tls = TlsStream::handshake(tcp, client).await?;
        let handshake_ms = ms(hs.elapsed());
        let protocol = protocol_name(&tls.conn);
        let cipher_suite = cipher_name(&tls.conn);
        let alpn = tls
            .conn
            .alpn_protocol()
            .map(|a| String::from_utf8_lossy(a).into_owned());
        tls.close().await;
        let cap = captured
            .lock()
            .map(|c| Captured {
                chain: c.chain.clone(),
                result: c.result.clone(),
            })
            .unwrap_or_default();
        let chain: Vec<CertInfo> = cap
            .chain
            .iter()
            .filter_map(|d| parse_certificate(d).ok())
            .collect();
        let verification = assess(&cap, &chain, &sni, verifier);
        Ok(TlsReport {
            host: host.clone(),
            port,
            sni: sni.clone(),
            address,
            starttls: opts.starttls,
            connect_ms,
            handshake_ms,
            protocol,
            cipher_suite,
            alpn,
            verification,
            chain,
        })
    })
    .await
}
