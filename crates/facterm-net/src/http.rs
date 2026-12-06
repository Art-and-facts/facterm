//! HTTP(S) probe: HEAD or GET, redirect chain, per-phase timing.
//!
//! Implemented directly on tokio + rustls (HTTP/1.1, `Connection: close`)
//! so that DNS, TCP connect, TLS handshake and time-to-first-byte can be
//! measured separately. The body is counted, never stored, and the download
//! stops at [`HttpOptions::max_body`] (1 MiB by default).

use crate::tls::{assess, cipher_name, client_config, protocol_name, server_name};
use crate::tlsio::TlsStream;
use crate::util::{ms, resolve, validate_host, with_timeout};
use crate::x509::parse_certificate;
use crate::{NetError, Report, Result};
use serde::Serialize;
use std::fmt::Write as _;
use std::net::{IpAddr, SocketAddr};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

const MAX_HEAD: usize = 64 * 1024;

/// Request method.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Method {
    #[serde(rename = "HEAD")]
    Head,
    #[serde(rename = "GET")]
    Get,
}

impl Method {
    fn as_str(self) -> &'static str {
        match self {
            Method::Head => "HEAD",
            Method::Get => "GET",
        }
    }
}

/// Options of [`probe`].
#[derive(Debug, Clone)]
pub struct HttpOptions {
    pub method: Method,
    /// Time limit of each hop (resolution + connect + TLS + transfer).
    pub timeout: Duration,
    /// Maximum redirects followed (each hop is recorded).
    pub max_redirects: usize,
    /// Stop on an untrusted certificate (default true). When false the
    /// verdict is still reported in [`HttpTlsInfo`].
    pub verify_tls: bool,
    /// DER trust anchors; `None` = platform verifier.
    pub trust_anchors: Option<Vec<Vec<u8>>>,
    pub user_agent: String,
    /// Body download cap in bytes.
    pub max_body: usize,
}

impl Default for HttpOptions {
    fn default() -> Self {
        Self {
            method: Method::Get,
            timeout: Duration::from_secs(15),
            max_redirects: 10,
            verify_tls: true,
            trust_anchors: None,
            user_agent: concat!("facterm-net/", env!("CARGO_PKG_VERSION")).into(),
            max_body: 1024 * 1024,
        }
    }
}

/// A parsed `http`/`https` URL.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Url {
    pub https: bool,
    pub host: String,
    pub port: u16,
    /// Path and query, always starting with `/`.
    pub path: String,
}

impl Url {
    fn default_port(&self) -> u16 {
        if self.https { 443 } else { 80 }
    }

    fn host_header(&self) -> String {
        let h = if self.host.contains(':') {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        };
        if self.port == self.default_port() {
            h
        } else {
            format!("{h}:{}", self.port)
        }
    }
}

impl std::fmt::Display for Url {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}://{}{}",
            if self.https { "https" } else { "http" },
            self.host_header(),
            self.path
        )
    }
}

/// Parse a URL. A missing scheme means `https://`.
pub fn parse_url(s: &str) -> Result<Url> {
    let s = s.trim();
    let (scheme, rest) = match s.split_once("://") {
        Some((sc, r)) => (sc.to_ascii_lowercase(), r),
        None => ("https".to_string(), s),
    };
    let https = match scheme.as_str() {
        "https" => true,
        "http" => false,
        other => {
            return Err(NetError::InvalidInput(format!(
                "unsupported scheme {other:?}"
            )));
        }
    };
    let rest = rest.split('#').next().unwrap_or("");
    let (authority, path) = match rest.find(['/', '?']) {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let path = if path.starts_with('?') {
        format!("/{path}")
    } else {
        path.to_string()
    };
    if authority.contains('@') {
        return Err(NetError::InvalidInput(
            "credentials in URLs are not supported".into(),
        ));
    }
    if path.bytes().any(|b| b <= b' ' || b == 0x7F) {
        return Err(NetError::InvalidInput(
            "URL path contains spaces or control characters".into(),
        ));
    }
    let default = if https { 443 } else { 80 };
    let (host, port) = if let Some(r) = authority.strip_prefix('[') {
        let (h, after) = r
            .split_once(']')
            .ok_or_else(|| NetError::InvalidInput("unterminated IPv6 literal".into()))?;
        let port = match after.strip_prefix(':') {
            Some(p) => p
                .parse()
                .map_err(|_| NetError::InvalidInput(format!("bad port {p:?}")))?,
            None if after.is_empty() => default,
            None => return Err(NetError::InvalidInput("garbage after IPv6 literal".into())),
        };
        (h.to_string(), port)
    } else {
        match authority.rsplit_once(':') {
            Some((h, p)) => (
                h.to_string(),
                p.parse()
                    .map_err(|_| NetError::InvalidInput(format!("bad port {p:?}")))?,
            ),
            None => (authority.to_string(), default),
        }
    };
    if port == 0 {
        return Err(NetError::InvalidInput("port 0".into()));
    }
    let host = validate_host(&host)?.to_ascii_lowercase();
    Ok(Url {
        https,
        host,
        port,
        path,
    })
}

/// Resolve a `Location` header against the current URL.
pub fn resolve_location(base: &Url, loc: &str) -> Result<Url> {
    let loc = loc.trim();
    if loc.contains("://") {
        return parse_url(loc);
    }
    if let Some(r) = loc.strip_prefix("//") {
        return parse_url(&format!(
            "{}://{r}",
            if base.https { "https" } else { "http" }
        ));
    }
    let mut u = base.clone();
    let loc = loc.split('#').next().unwrap_or("");
    if loc.starts_with('/') {
        u.path = loc.to_string();
    } else if loc.starts_with('?') {
        let p = base.path.split('?').next().unwrap_or("/");
        u.path = format!("{p}{loc}");
    } else {
        let p = base.path.split('?').next().unwrap_or("/");
        let dir = &p[..p.rfind('/').map(|i| i + 1).unwrap_or(1).min(p.len())];
        u.path = format!("{dir}{loc}");
    }
    if u.path.bytes().any(|b| b <= b' ' || b == 0x7F) {
        return Err(NetError::Protocol("invalid Location header".into()));
    }
    Ok(u)
}

/// Timing of one hop, in milliseconds.
#[derive(Debug, Clone, Default, Serialize)]
pub struct HttpTiming {
    pub dns_ms: f64,
    pub connect_ms: f64,
    pub tls_ms: Option<f64>,
    /// From request sent to first response byte.
    pub ttfb_ms: f64,
    pub total_ms: f64,
}

/// TLS details of an HTTPS hop.
#[derive(Debug, Clone, Serialize)]
pub struct HttpTlsInfo {
    pub protocol: String,
    pub cipher_suite: String,
    pub verified: bool,
    pub verdict: crate::tls::Verdict,
    pub error: Option<String>,
    pub leaf_subject: Option<String>,
    pub leaf_not_after: Option<String>,
}

/// One request/response.
#[derive(Debug, Clone, Serialize)]
pub struct HttpHop {
    pub url: String,
    pub address: SocketAddr,
    pub http_version: String,
    pub status: u16,
    pub reason: String,
    pub headers: Vec<(String, String)>,
    pub location: Option<String>,
    pub server: Option<String>,
    pub content_type: Option<String>,
    pub hsts: Option<String>,
    pub body_bytes: u64,
    pub body_truncated: bool,
    pub timing: HttpTiming,
    pub tls: Option<HttpTlsInfo>,
}

impl HttpHop {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// Result of [`probe`].
#[derive(Debug, Clone, Serialize)]
pub struct HttpReport {
    pub url: String,
    pub method: Method,
    pub hops: Vec<HttpHop>,
    pub final_status: Option<u16>,
    pub total_ms: f64,
    /// Set when the chain stopped on an error (earlier hops are kept).
    pub error: Option<String>,
}

impl Report for HttpReport {
    fn to_text(&self) -> String {
        let mut s = format!("{} {}\n", self.method.as_str(), self.url);
        for (i, h) in self.hops.iter().enumerate() {
            let _ = writeln!(
                s,
                "\n[{}] {} -> {} {} {} ({})",
                i + 1,
                h.url,
                h.http_version,
                h.status,
                h.reason,
                h.address
            );
            let t = &h.timing;
            let _ = writeln!(
                s,
                "    dns {:.1} ms, connect {:.1} ms{}, first byte {:.1} ms, total {:.1} ms",
                t.dns_ms,
                t.connect_ms,
                t.tls_ms
                    .map(|x| format!(", tls {x:.1} ms"))
                    .unwrap_or_default(),
                t.ttfb_ms,
                t.total_ms
            );
            if let Some(tls) = &h.tls {
                let _ = writeln!(
                    s,
                    "    {} {} - certificate {}",
                    tls.protocol,
                    tls.cipher_suite,
                    tls.verdict.label()
                );
            }
            let _ = writeln!(
                s,
                "    body: {} bytes{}",
                h.body_bytes,
                if h.body_truncated { " (truncated)" } else { "" }
            );
            let _ = writeln!(s, "    HSTS: {}", h.hsts.as_deref().unwrap_or("(none)"));
            for (k, v) in &h.headers {
                let _ = writeln!(s, "    {k}: {v}");
            }
        }
        if let Some(e) = &self.error {
            let _ = writeln!(s, "\nError: {e}");
        }
        let _ = writeln!(s, "\nTotal {:.1} ms", self.total_ms);
        s
    }
}

// ------------------------------------------------------------ transport

enum Conn {
    Plain(TcpStream),
    Tls(Box<TlsStream>),
}

impl Conn {
    async fn write_all(&mut self, b: &[u8]) -> Result<()> {
        match self {
            Conn::Plain(s) => Ok(s.write_all(b).await?),
            Conn::Tls(s) => s.write_all(b).await,
        }
    }
    async fn read(&mut self, b: &mut [u8]) -> Result<usize> {
        match self {
            Conn::Plain(s) => Ok(s.read(b).await?),
            Conn::Tls(s) => s.read(b).await,
        }
    }
}

struct Buffered {
    conn: Conn,
    buf: Vec<u8>,
    first_byte: Option<Instant>,
}

impl Buffered {
    async fn more(&mut self) -> Result<usize> {
        let mut tmp = [0u8; 16 * 1024];
        let n = self.conn.read(&mut tmp).await?;
        if n > 0 && self.first_byte.is_none() {
            self.first_byte = Some(Instant::now());
        }
        self.buf.extend_from_slice(&tmp[..n]);
        Ok(n)
    }

    async fn head(&mut self) -> Result<Vec<u8>> {
        loop {
            if let Some(p) = find(&self.buf, b"\r\n\r\n") {
                return Ok(self.buf.drain(..p + 4).collect());
            }
            if self.buf.len() > MAX_HEAD {
                return Err(NetError::Protocol("response header too large".into()));
            }
            if self.more().await? == 0 {
                return Err(NetError::Protocol(
                    "connection closed before the response header".into(),
                ));
            }
        }
    }

    async fn line(&mut self) -> Result<String> {
        loop {
            if let Some(p) = find(&self.buf, b"\r\n") {
                let l: Vec<u8> = self.buf.drain(..p + 2).collect();
                return Ok(String::from_utf8_lossy(&l[..p]).into_owned());
            }
            if self.buf.len() > 4096 {
                return Err(NetError::Protocol("chunk header too long".into()));
            }
            if self.more().await? == 0 {
                return Err(NetError::Protocol(
                    "connection closed inside chunked body".into(),
                ));
            }
        }
    }

    /// Consume up to `n` body bytes; returns bytes consumed (< n on EOF).
    async fn skip(&mut self, n: u64) -> Result<u64> {
        let mut done = 0u64;
        while done < n {
            if self.buf.is_empty() && self.more().await? == 0 {
                break;
            }
            let take = (n - done).min(self.buf.len() as u64) as usize;
            self.buf.drain(..take);
            done += take as u64;
        }
        Ok(done)
    }
}

fn find(h: &[u8], n: &[u8]) -> Option<usize> {
    h.windows(n.len()).position(|w| w == n)
}

/// Parsed status line + headers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResponseHead {
    pub version: String,
    pub status: u16,
    pub reason: String,
    pub headers: Vec<(String, String)>,
}

/// Parse an HTTP/1.x response head (status line + headers, CRLF CRLF).
pub fn parse_response_head(raw: &[u8]) -> Result<ResponseHead> {
    let text = String::from_utf8_lossy(raw);
    let mut lines = text.split("\r\n");
    let status_line = lines.next().unwrap_or("");
    let mut parts = status_line.splitn(3, ' ');
    let version = parts.next().unwrap_or("").to_string();
    if !version.starts_with("HTTP/") {
        return Err(NetError::Protocol(format!(
            "not an HTTP response: {status_line:?}"
        )));
    }
    let status: u16 = parts
        .next()
        .and_then(|s| s.parse().ok())
        .filter(|s| (100..=999).contains(s))
        .ok_or_else(|| NetError::Protocol(format!("bad status line {status_line:?}")))?;
    let reason = parts.next().unwrap_or("").to_string();
    let mut headers: Vec<(String, String)> = Vec::new();
    for l in lines {
        if l.is_empty() {
            continue;
        }
        if l.starts_with([' ', '\t']) {
            // Obsolete line folding: append to previous header.
            if let Some(last) = headers.last_mut() {
                last.1.push(' ');
                last.1.push_str(l.trim());
            }
            continue;
        }
        if let Some((k, v)) = l.split_once(':') {
            headers.push((k.trim().to_string(), v.trim().to_string()));
        }
    }
    Ok(ResponseHead {
        version,
        status,
        reason,
        headers,
    })
}

fn get<'a>(h: &'a [(String, String)], name: &str) -> Option<&'a str> {
    h.iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

async fn one_hop(url: &Url, opts: &HttpOptions) -> Result<HttpHop> {
    let start = Instant::now();
    let mut timing = HttpTiming::default();
    let addrs = resolve(&url.host, url.port, opts.timeout).await?;
    timing.dns_ms = ms(start.elapsed());
    let c0 = Instant::now();
    let mut last = NetError::Io("no address".into());
    let mut tcp = None;
    for a in addrs {
        match TcpStream::connect(a).await {
            Ok(s) => {
                tcp = Some((s, a));
                break;
            }
            Err(e) => last = NetError::Io(format!("connect {a}: {e}")),
        }
    }
    let (tcp, address) = tcp.ok_or(last)?;
    timing.connect_ms = ms(c0.elapsed());
    let mut tls_info = None;
    let conn = if url.https {
        let t0 = Instant::now();
        let (cfg, captured) =
            client_config(opts.trust_anchors.as_deref(), &["http/1.1".to_string()])?;
        let client = rustls::ClientConnection::new(cfg, server_name(&url.host)?)?;
        let tls = TlsStream::handshake(tcp, client).await?;
        timing.tls_ms = Some(ms(t0.elapsed()));
        let cap = captured
            .lock()
            .map(|c| crate::tls::Captured {
                chain: c.chain.clone(),
                result: c.result.clone(),
            })
            .unwrap_or_default();
        let chain: Vec<_> = cap
            .chain
            .iter()
            .filter_map(|d| parse_certificate(d).ok())
            .collect();
        let v = assess(&cap, &chain, &url.host, "");
        if opts.verify_tls && !v.verified {
            return Err(NetError::Tls(format!(
                "certificate verification failed: {}{}",
                v.verdict.label(),
                v.error.map(|e| format!(" ({e})")).unwrap_or_default()
            )));
        }
        tls_info = Some(HttpTlsInfo {
            protocol: protocol_name(&tls.conn),
            cipher_suite: cipher_name(&tls.conn),
            verified: v.verified,
            verdict: v.verdict,
            error: v.error,
            leaf_subject: chain.first().map(|c| c.subject.clone()),
            leaf_not_after: chain.first().map(|c| c.not_after.clone()),
        });
        Conn::Tls(Box::new(tls))
    } else {
        Conn::Plain(tcp)
    };
    let req = format!(
        "{} {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: {}\r\nAccept: */*\r\nAccept-Encoding: identity\r\nConnection: close\r\n\r\n",
        opts.method.as_str(),
        url.path,
        url.host_header(),
        opts.user_agent.replace(['\r', '\n'], " ")
    );
    let mut b = Buffered {
        conn,
        buf: Vec::new(),
        first_byte: None,
    };
    let sent = Instant::now();
    b.conn.write_all(req.as_bytes()).await?;
    // Skip interim 1xx responses (100 Continue, 103 Early Hints).
    let head = loop {
        let raw = b.head().await?;
        let h = parse_response_head(&raw)?;
        if (100..200).contains(&h.status) && h.status != 101 {
            continue;
        }
        break h;
    };
    timing.ttfb_ms = b.first_byte.map(|t| ms(t - sent)).unwrap_or(0.0);
    let cap = opts.max_body as u64;
    let mut body: u64 = 0;
    let mut truncated = false;
    let no_body = opts.method == Method::Head
        || head.status == 204
        || head.status == 304
        || head.status == 101;
    if !no_body {
        let chunked = get(&head.headers, "transfer-encoding")
            .map(|v| v.to_ascii_lowercase().contains("chunked"))
            .unwrap_or(false);
        if chunked {
            loop {
                let line = b.line().await?;
                let size_s = line.split(';').next().unwrap_or("").trim();
                let size = u64::from_str_radix(size_s, 16)
                    .map_err(|_| NetError::Protocol(format!("bad chunk size {size_s:?}")))?;
                if size == 0 {
                    break;
                }
                let want = size.min(cap - body);
                let got = b.skip(want).await?;
                body += got;
                if got < want {
                    break;
                }
                if body >= cap {
                    truncated = true;
                    break;
                }
                b.line().await?;
            }
        } else if let Some(len) =
            get(&head.headers, "content-length").and_then(|v| v.parse::<u64>().ok())
        {
            let want = len.min(cap);
            body = b.skip(want).await?;
            truncated = len > cap;
        } else {
            body = b.skip(cap).await?;
            if body >= cap {
                // Is there more?
                truncated = !b.buf.is_empty() || b.more().await? > 0;
            }
        }
    }
    timing.total_ms = ms(start.elapsed());
    if let Conn::Tls(t) = &mut b.conn {
        t.close().await;
    }
    Ok(HttpHop {
        url: url.to_string(),
        address,
        http_version: head.version.clone(),
        status: head.status,
        reason: head.reason.clone(),
        location: get(&head.headers, "location").map(str::to_string),
        server: get(&head.headers, "server").map(str::to_string),
        content_type: get(&head.headers, "content-type").map(str::to_string),
        hsts: get(&head.headers, "strict-transport-security").map(str::to_string),
        headers: head.headers,
        body_bytes: body,
        body_truncated: truncated,
        timing,
        tls: tls_info,
    })
}

/// Probe `url`, following redirects. Only an invalid URL is an `Err`;
/// network failures end the chain and are reported in [`HttpReport::error`].
pub async fn probe(url: &str, opts: &HttpOptions) -> Result<HttpReport> {
    let mut current = parse_url(url)?;
    let start = Instant::now();
    let mut report = HttpReport {
        url: current.to_string(),
        method: opts.method,
        hops: Vec::new(),
        final_status: None,
        total_ms: 0.0,
        error: None,
    };
    loop {
        let hop = with_timeout(
            opts.timeout,
            &format!("HTTP {current}"),
            one_hop(&current, opts),
        )
        .await;
        match hop {
            Err(e) => {
                report.error = Some(format!("{current}: {e}"));
                break;
            }
            Ok(h) => {
                let status = h.status;
                let next = match (&h.location, status) {
                    (Some(l), 301 | 302 | 303 | 307 | 308) => Some(resolve_location(&current, l)),
                    _ => None,
                };
                report.final_status = Some(status);
                report.hops.push(h);
                match next {
                    None => break,
                    Some(Err(e)) => {
                        report.error = Some(e.to_string());
                        break;
                    }
                    Some(Ok(n)) => {
                        if report.hops.len() > opts.max_redirects {
                            report.error =
                                Some(format!("too many redirects (> {})", opts.max_redirects));
                            break;
                        }
                        current = n;
                    }
                }
            }
        }
    }
    report.total_ms = ms(start.elapsed());
    Ok(report)
}

/// Whether a host string is an IP literal (helper for the UI).
pub fn is_ip_literal(host: &str) -> bool {
    crate::util::strip_brackets(host).parse::<IpAddr>().is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_parsing() {
        let u = parse_url("example.com").unwrap();
        assert!(u.https);
        assert_eq!(u.port, 443);
        assert_eq!(u.path, "/");
        let u = parse_url("HTTP://Example.com:8080/a/b?x=1#frag").unwrap();
        assert!(!u.https);
        assert_eq!(u.host, "example.com");
        assert_eq!(u.port, 8080);
        assert_eq!(u.path, "/a/b?x=1");
        assert_eq!(u.to_string(), "http://example.com:8080/a/b?x=1");
        let u = parse_url("https://[2001:db8::1]:8443?q").unwrap();
        assert_eq!(u.host, "2001:db8::1");
        assert_eq!(u.port, 8443);
        assert_eq!(u.path, "/?q");
        assert_eq!(u.host_header(), "[2001:db8::1]:8443");
        assert!(parse_url("ftp://x").is_err());
        assert!(parse_url("http://user:pw@x/").is_err());
        assert!(parse_url("http://x/a b").is_err());
        assert!(parse_url("http://x:0/").is_err());
        assert!(parse_url("http://-x/").is_err());
    }

    #[test]
    fn locations() {
        let base = parse_url("https://a.example/dir/page?x=1").unwrap();
        assert_eq!(
            resolve_location(&base, "/root").unwrap().to_string(),
            "https://a.example/root"
        );
        assert_eq!(
            resolve_location(&base, "other").unwrap().to_string(),
            "https://a.example/dir/other"
        );
        assert_eq!(
            resolve_location(&base, "?y=2").unwrap().to_string(),
            "https://a.example/dir/page?y=2"
        );
        assert_eq!(
            resolve_location(&base, "//b.example/z")
                .unwrap()
                .to_string(),
            "https://b.example/z"
        );
        assert_eq!(
            resolve_location(&base, "http://c.example:81")
                .unwrap()
                .to_string(),
            "http://c.example:81/"
        );
    }

    #[test]
    fn head_parsing() {
        let h = parse_response_head(
            b"HTTP/1.1 301 Moved Permanently\r\nLocation: /x\r\nX-Long: a\r\n  b\r\n\r\n",
        )
        .unwrap();
        assert_eq!(h.status, 301);
        assert_eq!(h.reason, "Moved Permanently");
        assert_eq!(get(&h.headers, "location"), Some("/x"));
        assert_eq!(get(&h.headers, "x-long"), Some("a b"));
        assert!(parse_response_head(b"SSH-2.0-OpenSSH\r\n\r\n").is_err());
        assert!(parse_response_head(b"HTTP/1.1 abc\r\n\r\n").is_err());
        assert!(parse_response_head(b"").is_err());
    }
}
