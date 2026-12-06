//! WHOIS client (RFC 3912, TCP port 43) with referral following.
//!
//! Algorithm (deliberately simple):
//! 1. ask `whois.iana.org` (or [`WhoisOptions::server`]);
//! 2. follow the referral found in the answer: `refer:` / `whois:` (IANA),
//!    `ReferralServer: whois://host[:port]` (ARIN), `Registrar WHOIS Server:`
//!    (thin gTLD registries such as Verisign); at most
//!    [`WhoisOptions::max_referrals`] hops, never twice the same server;
//! 3. per-server query quirks: ARIN gets `n + <ip>` for addresses (network
//!    record only, without the noisy customer list); every other server
//!    gets the bare query. (DENIC's `-T dn,ace` and similar quirks are not
//!    handled: the raw answer is still shown.)
//!
//! Key fields are extracted from the deepest answer that contains them.

use crate::util::{ms, with_timeout};
use crate::{NetError, Report, Result};
use serde::Serialize;
use std::fmt::Write as _;
use std::net::IpAddr;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

/// Cap on one answer.
const MAX_RESPONSE: usize = 1024 * 1024;

/// Options of [`lookup_with`].
#[derive(Debug, Clone)]
pub struct WhoisOptions {
    /// First server, `host` or `host:port` (default `whois.iana.org`).
    pub server: String,
    /// Time limit of each hop.
    pub timeout: Duration,
    /// Maximum number of referrals followed after the first server.
    pub max_referrals: usize,
}

impl Default for WhoisOptions {
    fn default() -> Self {
        Self {
            server: "whois.iana.org".into(),
            timeout: Duration::from_secs(10),
            max_referrals: 3,
        }
    }
}

/// One server queried.
#[derive(Debug, Clone, Serialize)]
pub struct WhoisHop {
    pub server: String,
    pub query: String,
    pub response: String,
    pub elapsed_ms: f64,
}

/// Fields extracted from the answers (all optional).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct WhoisFields {
    pub registrar: Option<String>,
    pub created: Option<String>,
    pub expires: Option<String>,
    pub netname: Option<String>,
    pub country: Option<String>,
    pub org: Option<String>,
    pub abuse_email: Option<String>,
}

/// Result of a WHOIS lookup.
#[derive(Debug, Clone, Serialize)]
pub struct WhoisReport {
    pub query: String,
    pub hops: Vec<WhoisHop>,
    pub fields: WhoisFields,
    /// Error of a referral hop (earlier hops are still reported).
    pub error: Option<String>,
}

impl Report for WhoisReport {
    fn to_text(&self) -> String {
        let mut s = format!("WHOIS {}\n", self.query);
        let f = &self.fields;
        for (k, v) in [
            ("Registrar", &f.registrar),
            ("Created", &f.created),
            ("Expires", &f.expires),
            ("Net name", &f.netname),
            ("Organisation", &f.org),
            ("Country", &f.country),
            ("Abuse e-mail", &f.abuse_email),
        ] {
            if let Some(v) = v {
                let _ = writeln!(s, "{k:<13} {v}");
            }
        }
        if let Some(e) = &self.error {
            let _ = writeln!(s, "Error: {e}");
        }
        for h in &self.hops {
            let _ = writeln!(
                s,
                "\n===== {} (query {:?}, {:.0} ms) =====\n{}",
                h.server,
                h.query,
                h.elapsed_ms,
                h.response.trim_end()
            );
        }
        s
    }
}

fn validate_query(q: &str) -> Result<String> {
    let q = q.trim();
    if q.is_empty() || q.len() > 253 {
        return Err(NetError::InvalidInput(
            "query must be 1-253 characters".into(),
        ));
    }
    if q.starts_with('-') {
        return Err(NetError::InvalidInput(
            "query must not start with '-'".into(),
        ));
    }
    if !q
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b".-:/_".contains(&b))
    {
        return Err(NetError::InvalidInput(
            "query may only contain letters, digits and . - : / _".into(),
        ));
    }
    Ok(q.to_string())
}

/// Split `host[:port]` / `[v6]:port` / bare IPv6 into (host, port).
fn split_server(s: &str) -> (String, u16) {
    let s = s.trim();
    if let Ok(sa) = s.parse::<std::net::SocketAddr>() {
        return (sa.ip().to_string(), sa.port());
    }
    if s.parse::<IpAddr>().is_ok() {
        return (s.to_string(), 43);
    }
    match s.rsplit_once(':') {
        Some((h, p)) => match p.parse() {
            Ok(port) => (h.trim_matches(['[', ']']).to_string(), port),
            Err(_) => (s.to_string(), 43),
        },
        None => (s.to_string(), 43),
    }
}

/// Find the next server in an answer.
pub fn parse_referral(text: &str) -> Option<String> {
    for line in text.lines() {
        let Some((k, v)) = line.split_once(':') else {
            continue;
        };
        let key = k.trim().to_ascii_lowercase();
        let v = v.trim();
        if v.is_empty() {
            continue;
        }
        match key.as_str() {
            "refer" | "whois" | "registrar whois server" | "whois server" => {
                return strip_scheme(v);
            }
            "referralserver" if (v.starts_with("whois://") || !v.contains("://")) => {
                return strip_scheme(v);
            }
            _ => {}
        }
    }
    None
}

fn strip_scheme(v: &str) -> Option<String> {
    let v = v.strip_prefix("whois://").unwrap_or(v);
    let v = v.trim_end_matches('/');
    if v.is_empty() || v.contains("://") || v.contains(' ') {
        None
    } else {
        Some(v.to_string())
    }
}

/// The query string actually sent to `server` (ARIN quirk).
pub fn query_for(server: &str, query: &str) -> String {
    let host = split_server(server).0.to_ascii_lowercase();
    if host == "whois.arin.net" && query.parse::<IpAddr>().is_ok() {
        format!("n + {query}")
    } else {
        query.to_string()
    }
}

/// Extract key fields from one answer.
pub fn extract_fields(text: &str) -> WhoisFields {
    let mut f = WhoisFields::default();
    let set = |slot: &mut Option<String>, v: &str| {
        if slot.is_none() && !v.is_empty() {
            *slot = Some(v.to_string());
        }
    };
    for line in text.lines() {
        if line.starts_with('%') || line.starts_with('#') || line.starts_with('>') {
            continue;
        }
        let Some((k, v)) = line.split_once(':') else {
            continue;
        };
        let key = k.trim().to_ascii_lowercase();
        let v = v.trim();
        match key.as_str() {
            "registrar" | "registrar name" | "sponsoring registrar" => set(&mut f.registrar, v),
            "creation date" | "created" | "regdate" | "registered on" | "registered" => {
                set(&mut f.created, v)
            }
            "registry expiry date"
            | "registrar registration expiration date"
            | "expiry date"
            | "expiration date"
            | "expires"
            | "paid-till"
            | "expires on" => set(&mut f.expires, v),
            "netname" => set(&mut f.netname, v),
            "country" | "registrant country" => set(&mut f.country, v),
            "orgname"
            | "org-name"
            | "organization"
            | "organisation"
            | "registrant organization"
            | "owner" => set(&mut f.org, v),
            "orgabuseemail"
            | "abuse-mailbox"
            | "registrar abuse contact email"
            | "abuse-c-email" => set(&mut f.abuse_email, v),
            _ => {}
        }
    }
    f
}

fn merge(into: &mut WhoisFields, from: WhoisFields) {
    fn m(a: &mut Option<String>, b: Option<String>) {
        if b.is_some() {
            *a = b;
        }
    }
    // Later (deeper) hops win.
    m(&mut into.registrar, from.registrar);
    m(&mut into.created, from.created);
    m(&mut into.expires, from.expires);
    m(&mut into.netname, from.netname);
    m(&mut into.country, from.country);
    m(&mut into.org, from.org);
    m(&mut into.abuse_email, from.abuse_email);
}

async fn ask(server: &str, query: &str, timeout: Duration) -> Result<WhoisHop> {
    let (host, port) = split_server(server);
    let start = Instant::now();
    with_timeout(timeout, &format!("WHOIS {server}"), async {
        let addrs = crate::util::resolve(&host, port, timeout).await?;
        let mut last = NetError::Io("no address".into());
        let mut stream = None;
        for a in addrs {
            match TcpStream::connect(a).await {
                Ok(s) => {
                    stream = Some(s);
                    break;
                }
                Err(e) => last = NetError::Io(format!("connect {a}: {e}")),
            }
        }
        let mut s = stream.ok_or(last)?;
        s.write_all(format!("{query}\r\n").as_bytes()).await?;
        let mut buf = Vec::new();
        let mut chunk = [0u8; 8192];
        loop {
            let n = s.read(&mut chunk).await?;
            if n == 0 {
                break;
            }
            buf.extend_from_slice(&chunk[..n]);
            if buf.len() >= MAX_RESPONSE {
                buf.truncate(MAX_RESPONSE);
                break;
            }
        }
        Ok(WhoisHop {
            server: server.to_string(),
            query: query.to_string(),
            response: String::from_utf8_lossy(&buf).into_owned(),
            elapsed_ms: ms(start.elapsed()),
        })
    })
    .await
}

/// WHOIS with default options (starts at whois.iana.org).
pub async fn lookup(query: &str) -> Result<WhoisReport> {
    lookup_with(query, &WhoisOptions::default()).await
}

/// WHOIS for a domain, an IP address or an AS number (`AS64496`).
pub async fn lookup_with(query: &str, opts: &WhoisOptions) -> Result<WhoisReport> {
    let query = validate_query(query)?;
    let mut server = opts.server.clone();
    let mut hops: Vec<WhoisHop> = Vec::new();
    let mut fields = WhoisFields::default();
    let mut error = None;
    let mut visited: Vec<String> = Vec::new();
    loop {
        visited.push(server.to_ascii_lowercase());
        let q = query_for(&server, &query);
        match ask(&server, &q, opts.timeout).await {
            Ok(hop) => {
                merge(&mut fields, extract_fields(&hop.response));
                let next = parse_referral(&hop.response);
                hops.push(hop);
                match next {
                    Some(n)
                        if hops.len() <= opts.max_referrals
                            && !visited.contains(&n.to_ascii_lowercase()) =>
                    {
                        server = n;
                    }
                    _ => break,
                }
            }
            Err(e) => {
                if hops.is_empty() {
                    return Err(e);
                }
                error = Some(format!("{server}: {e}"));
                break;
            }
        }
    }
    Ok(WhoisReport {
        query,
        hops,
        fields,
        error,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn referrals() {
        assert_eq!(
            parse_referral("% IANA\nrefer:        whois.verisign-grs.com\n\ndomain: COM\n")
                .as_deref(),
            Some("whois.verisign-grs.com")
        );
        assert_eq!(
            parse_referral("ReferralServer:  whois://whois.ripe.net\n").as_deref(),
            Some("whois.ripe.net")
        );
        assert_eq!(
            parse_referral("ReferralServer:  rwhois://rwhois.example.net:4321\n"),
            None
        );
        assert_eq!(
            parse_referral("   Registrar WHOIS Server: whois.markmonitor.com\n").as_deref(),
            Some("whois.markmonitor.com")
        );
        assert_eq!(
            parse_referral("refer: 127.0.0.1:4343\n").as_deref(),
            Some("127.0.0.1:4343")
        );
        assert_eq!(parse_referral("nothing here\n"), None);
    }

    #[test]
    fn server_split() {
        assert_eq!(
            split_server("whois.ripe.net"),
            ("whois.ripe.net".into(), 43)
        );
        assert_eq!(split_server("127.0.0.1:4343"), ("127.0.0.1".into(), 4343));
        assert_eq!(split_server("[::1]:44"), ("::1".into(), 44));
        assert_eq!(split_server("2001:db8::1"), ("2001:db8::1".into(), 43));
    }

    #[test]
    fn arin_quirk() {
        assert_eq!(query_for("whois.arin.net", "8.8.8.8"), "n + 8.8.8.8");
        assert_eq!(query_for("whois.arin.net", "example.com"), "example.com");
        assert_eq!(query_for("whois.ripe.net", "193.0.6.139"), "193.0.6.139");
    }

    #[test]
    fn query_validation() {
        assert!(validate_query("example.com").is_ok());
        assert!(validate_query("AS64496").is_ok());
        assert!(validate_query("2001:db8::/32").is_ok());
        assert!(validate_query("a\r\nb").is_err());
        assert!(validate_query("-h foo").is_err());
        assert!(validate_query("").is_err());
    }
}
