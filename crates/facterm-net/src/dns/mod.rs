//! Minimal DNS client (no external resolver library).
//!
//! * [`lookup`] / [`lookup_with`] send one query over UDP (EDNS(0), random
//!   16-bit id, id + question matching, retries) and fall back to TCP when
//!   the answer is truncated (TC bit).
//! * [`reverse`] queries the PTR record of an address (in-addr.arpa / ip6.arpa).
//! * [`system_nameservers`] reads the OS configuration (`/etc/resolv.conf` on
//!   Unix, PowerShell `Get-DnsClientServerAddress` on Windows). It never falls
//!   back to a public resolver: when nothing is configured the user is asked
//!   to enter a server.
//! * [`system_lookup`] shows what the OS resolver (`getaddrinfo`) returns.

mod wire;

pub use wire::{
    EDNS_UDP_SIZE, Message, Question, RData, Record, RecordType, build_query, encode_name,
    parse_message, rcode_name,
};

use crate::util::{ms, with_timeout};
use crate::{NetError, Report, Result};
use serde::Serialize;
use std::fmt::Write as _;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV6};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpStream, UdpSocket};

/// Options of a DNS query.
#[derive(Debug, Clone, Serialize)]
pub struct LookupOptions {
    /// Time limit of one attempt (UDP) or of the whole TCP exchange.
    pub timeout: Duration,
    /// Number of UDP attempts (at least 1).
    pub attempts: u32,
    /// Set the RD (recursion desired) flag.
    pub recursion_desired: bool,
    /// Query over TCP directly instead of UDP.
    pub tcp: bool,
}

impl Default for LookupOptions {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(2),
            attempts: 3,
            recursion_desired: true,
            tcp: false,
        }
    }
}

/// Transport that produced the answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Transport {
    Udp,
    Tcp,
}

/// Result of a DNS query.
#[derive(Debug, Clone, Serialize)]
pub struct DnsResponse {
    pub server: SocketAddr,
    pub name: String,
    pub qtype: RecordType,
    pub transport: Transport,
    /// UDP attempts made (0 when TCP was used directly).
    pub attempts: u32,
    /// True when the UDP answer was truncated and TCP was used.
    pub udp_truncated: bool,
    pub rtt_ms: f64,
    pub rcode: String,
    pub message: Message,
}

impl Report for DnsResponse {
    fn to_text(&self) -> String {
        let m = &self.message;
        let mut s = String::new();
        let _ = writeln!(
            s,
            ";; {} {} @{} ({}, {:.1} ms{})",
            self.name,
            self.qtype,
            self.server,
            match self.transport {
                Transport::Udp => "udp",
                Transport::Tcp => "tcp",
            },
            self.rtt_ms,
            if self.udp_truncated {
                ", UDP answer truncated -> TCP"
            } else {
                ""
            }
        );
        let mut flags = vec!["qr"];
        if m.authoritative {
            flags.push("aa");
        }
        if m.truncated {
            flags.push("tc");
        }
        if m.recursion_desired {
            flags.push("rd");
        }
        if m.recursion_available {
            flags.push("ra");
        }
        if m.authentic_data {
            flags.push("ad");
        }
        let _ = writeln!(
            s,
            ";; status: {}, id: {}, flags: {}",
            self.rcode,
            m.id,
            flags.join(" ")
        );
        for (title, recs) in [
            ("ANSWER", &m.answers),
            ("AUTHORITY", &m.authority),
            ("ADDITIONAL", &m.additional),
        ] {
            let recs: Vec<&Record> = recs.iter().filter(|r| r.rtype != RecordType::Opt).collect();
            if recs.is_empty() {
                continue;
            }
            let _ = writeln!(s, "\n;; {title} SECTION:");
            for r in recs {
                let _ = writeln!(s, "{}\t{}\tIN\t{}\t{}", r.name, r.ttl, r.rtype, r.data);
            }
        }
        s
    }
}

/// Result of a lookup through the operating system resolver.
#[derive(Debug, Clone, Serialize)]
pub struct SystemLookup {
    pub host: String,
    pub addresses: Vec<IpAddr>,
    pub elapsed_ms: f64,
}

impl Report for SystemLookup {
    fn to_text(&self) -> String {
        let mut s = format!(
            "System resolver: {} ({:.1} ms)\n",
            self.host, self.elapsed_ms
        );
        for a in &self.addresses {
            let _ = writeln!(s, "  {a}");
        }
        s
    }
}

/// Parse a user-entered server: `1.1.1.1`, `1.1.1.1:5353`, `2001:db8::1`,
/// `[2001:db8::1]:53`. The default port is 53.
pub fn parse_server(s: &str) -> Result<SocketAddr> {
    let s = s.trim();
    if let Ok(sa) = s.parse::<SocketAddr>() {
        return Ok(sa);
    }
    let bare = s
        .strip_prefix('[')
        .and_then(|x| x.strip_suffix(']'))
        .unwrap_or(s);
    bare.parse::<IpAddr>()
        .map(|ip| SocketAddr::new(ip, 53))
        .map_err(|_| NetError::InvalidInput(format!("{s:?} is not an IP address or IP:port")))
}

/// Query `name` for `qtype` with default options. When `server` is `None`
/// the system name servers are used (tried in order, at most three).
pub async fn lookup(
    name: &str,
    qtype: RecordType,
    server: Option<SocketAddr>,
) -> Result<DnsResponse> {
    lookup_with(name, qtype, server, &LookupOptions::default()).await
}

/// Query with explicit options.
pub async fn lookup_with(
    name: &str,
    qtype: RecordType,
    server: Option<SocketAddr>,
    opts: &LookupOptions,
) -> Result<DnsResponse> {
    let mut check = Vec::new();
    encode_name(name, &mut check)?;
    let servers = match server {
        Some(s) => vec![s],
        None => system_nameservers().await?,
    };
    let mut last = NetError::NoNameservers("no DNS server configured".into());
    for s in servers.into_iter().take(3) {
        match query_server(name, qtype, s, opts).await {
            Ok(r) => return Ok(r),
            Err(e) => last = e,
        }
    }
    Err(last)
}

/// PTR lookup for an address.
pub async fn reverse(ip: IpAddr, server: Option<SocketAddr>) -> Result<DnsResponse> {
    lookup(&reverse_name(ip), RecordType::Ptr, server).await
}

/// The reverse-mapping name of an address (`in-addr.arpa.` / `ip6.arpa.`).
pub fn reverse_name(ip: IpAddr) -> String {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            format!("{}.{}.{}.{}.in-addr.arpa.", o[3], o[2], o[1], o[0])
        }
        IpAddr::V6(v6) => {
            let mut s = String::with_capacity(73);
            for b in v6.octets().iter().rev() {
                let _ = write!(s, "{:x}.{:x}.", b & 0x0F, b >> 4);
            }
            s.push_str("ip6.arpa.");
            s
        }
    }
}

/// Resolve with the operating system resolver (`getaddrinfo`).
pub async fn system_lookup(host: &str, timeout: Duration) -> Result<SystemLookup> {
    let h = crate::util::validate_host(host)?;
    let start = Instant::now();
    let addrs = crate::util::resolve(&h, 0, timeout).await?;
    let mut addresses: Vec<IpAddr> = Vec::new();
    for a in addrs {
        if !addresses.contains(&a.ip()) {
            addresses.push(a.ip());
        }
    }
    Ok(SystemLookup {
        host: h,
        addresses,
        elapsed_ms: ms(start.elapsed()),
    })
}

fn random_id() -> u16 {
    let mut b = [0u8; 2];
    if getrandom::fill(&mut b).is_err() {
        // Extremely unlikely; fall back to clock bits (still matched by id+question).
        let n = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or(0);
        return (n ^ (n >> 16)) as u16;
    }
    u16::from_be_bytes(b)
}

fn normalize(name: &str) -> String {
    let n = name.trim().trim_end_matches('.').to_ascii_lowercase();
    n + "."
}

fn matches_question(msg: &Message, name: &str, qtype: RecordType) -> bool {
    match msg.questions.first() {
        Some(q) => normalize(&q.name) == normalize(name) && q.qtype == qtype,
        // Some servers omit the question in error responses (e.g. FORMERR).
        None => msg.rcode != 0,
    }
}

async fn query_server(
    name: &str,
    qtype: RecordType,
    server: SocketAddr,
    opts: &LookupOptions,
) -> Result<DnsResponse> {
    let start = Instant::now();
    let finish = |msg: Message, transport, attempts, udp_truncated| DnsResponse {
        server,
        name: normalize(name),
        qtype,
        transport,
        attempts,
        udp_truncated,
        rtt_ms: ms(start.elapsed()),
        rcode: rcode_name(msg.rcode),
        message: msg,
    };
    if opts.tcp {
        let msg = tcp_exchange(name, qtype, server, opts).await?;
        return Ok(finish(msg, Transport::Tcp, 0, false));
    }
    let attempts = opts.attempts.max(1);
    let mut last = NetError::Timeout("no answer".into());
    for attempt in 1..=attempts {
        match udp_exchange(name, qtype, server, opts).await {
            Ok(msg) if msg.truncated => {
                let msg = tcp_exchange(name, qtype, server, opts).await?;
                return Ok(finish(msg, Transport::Tcp, attempt, true));
            }
            Ok(msg) => return Ok(finish(msg, Transport::Udp, attempt, false)),
            Err(e @ NetError::Timeout(_)) => last = e,
            Err(e) => return Err(e),
        }
    }
    Err(match last {
        NetError::Timeout(_) => NetError::Timeout(format!(
            "no answer from {server} after {attempts} attempt(s) of {} ms",
            opts.timeout.as_millis()
        )),
        e => e,
    })
}

async fn udp_exchange(
    name: &str,
    qtype: RecordType,
    server: SocketAddr,
    opts: &LookupOptions,
) -> Result<Message> {
    let id = random_id();
    let query = build_query(id, name, qtype, opts.recursion_desired)?;
    let bind: SocketAddr = if server.is_ipv4() {
        (Ipv4Addr::UNSPECIFIED, 0).into()
    } else {
        (Ipv6Addr::UNSPECIFIED, 0).into()
    };
    let sock = UdpSocket::bind(bind).await?;
    sock.connect(server).await?;
    with_timeout(opts.timeout, "DNS query", async {
        sock.send(&query).await?;
        let mut buf = vec![0u8; 65_535];
        loop {
            let n = sock.recv(&mut buf).await.map_err(|e| {
                if e.kind() == std::io::ErrorKind::ConnectionRefused {
                    NetError::Io(format!(
                        "{server}: port unreachable (no DNS server listening)"
                    ))
                } else {
                    NetError::from(e)
                }
            })?;
            let pkt = &buf[..n];
            // Ignore anything that does not carry our id or is not a response.
            match wire::peek_header(pkt) {
                Some((rid, _)) if rid == id && pkt[2] & 0x80 != 0 => {}
                _ => continue,
            }
            let msg = match parse_message(pkt) {
                Ok(m) => m,
                // A truncated answer may legitimately fail to parse fully.
                Err(e) => match wire::peek_header(pkt) {
                    Some((_, true)) => {
                        let mut m = empty_message(id);
                        m.truncated = true;
                        return Ok(m);
                    }
                    _ => return Err(e),
                },
            };
            if !matches_question(&msg, name, qtype) {
                continue;
            }
            return Ok(msg);
        }
    })
    .await
}

fn empty_message(id: u16) -> Message {
    Message {
        id,
        response: true,
        opcode: 0,
        authoritative: false,
        truncated: false,
        recursion_desired: false,
        recursion_available: false,
        authentic_data: false,
        rcode: 0,
        questions: Vec::new(),
        answers: Vec::new(),
        authority: Vec::new(),
        additional: Vec::new(),
    }
}

async fn tcp_exchange(
    name: &str,
    qtype: RecordType,
    server: SocketAddr,
    opts: &LookupOptions,
) -> Result<Message> {
    let id = random_id();
    let query = build_query(id, name, qtype, opts.recursion_desired)?;
    // TCP gets a longer budget than one UDP attempt (connect + transfer).
    let limit = opts.timeout.saturating_mul(2);
    with_timeout(limit, "DNS over TCP", async {
        let mut s = TcpStream::connect(server).await?;
        let len = u16::try_from(query.len())
            .map_err(|_| NetError::InvalidInput("query too large".into()))?;
        let mut framed = len.to_be_bytes().to_vec();
        framed.extend_from_slice(&query);
        s.write_all(&framed).await?;
        let mut lb = [0u8; 2];
        s.read_exact(&mut lb).await?;
        let mut buf = vec![0u8; usize::from(u16::from_be_bytes(lb))];
        s.read_exact(&mut buf).await?;
        let msg = parse_message(&buf)?;
        if msg.id != id || !msg.response {
            return Err(NetError::Protocol("TCP answer id mismatch".into()));
        }
        if !matches_question(&msg, name, qtype) {
            return Err(NetError::Protocol("TCP answer for another question".into()));
        }
        Ok(msg)
    })
    .await
}

/// Name servers configured on this machine.
///
/// Unix: `/etc/resolv.conf`. Windows: PowerShell
/// `Get-DnsClientServerAddress`. Errors with [`NetError::NoNameservers`]
/// when nothing usable is configured; never substitutes a public resolver.
pub async fn system_nameservers() -> Result<Vec<SocketAddr>> {
    let servers = platform_nameservers().await?;
    if servers.is_empty() {
        return Err(NetError::NoNameservers(
            "no DNS server found in the system configuration; enter a server address".into(),
        ));
    }
    Ok(servers)
}

#[cfg(unix)]
async fn platform_nameservers() -> Result<Vec<SocketAddr>> {
    match tokio::fs::read_to_string("/etc/resolv.conf").await {
        Ok(text) => Ok(parse_resolv_conf(&text)),
        Err(e) => Err(NetError::NoNameservers(format!(
            "cannot read /etc/resolv.conf ({e}); enter a server address"
        ))),
    }
}

#[cfg(windows)]
async fn platform_nameservers() -> Result<Vec<SocketAddr>> {
    let out = crate::sysnet::run::capture(
        "powershell",
        &[
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "Get-DnsClientServerAddress -AddressFamily IPv4,IPv6 | Select-Object -ExpandProperty ServerAddresses",
        ],
        Duration::from_secs(15),
    )
    .await
    .map_err(|e| NetError::NoNameservers(format!("{e}; enter a server address")))?;
    Ok(parse_windows_dns_servers(&out.stdout))
}

#[cfg(not(any(unix, windows)))]
async fn platform_nameservers() -> Result<Vec<SocketAddr>> {
    Err(NetError::NoNameservers(
        "unsupported platform; enter a server address".into(),
    ))
}

/// Parse `resolv.conf` `nameserver` lines. IPv6 zone ids (`%en0` / `%3`)
/// are converted to a scope id; unknown zones are skipped.
pub fn parse_resolv_conf(text: &str) -> Vec<SocketAddr> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.split(['#', ';']).next().unwrap_or("");
        let mut it = line.split_whitespace();
        if it.next() != Some("nameserver") {
            continue;
        }
        let Some(addr) = it.next() else { continue };
        if let Some(sa) = parse_ns_addr(addr)
            && !out.contains(&sa)
        {
            out.push(sa);
        }
    }
    out
}

fn parse_ns_addr(addr: &str) -> Option<SocketAddr> {
    let (ip, zone) = match addr.split_once('%') {
        Some((i, z)) => (i, Some(z)),
        None => (addr, None),
    };
    let ip: IpAddr = ip.parse().ok()?;
    match (ip, zone) {
        (IpAddr::V6(v6), Some(z)) => {
            let scope = match z.parse::<u32>() {
                Ok(n) => n,
                Err(_) => zone_index(z)?,
            };
            Some(SocketAddr::V6(SocketAddrV6::new(v6, 53, 0, scope)))
        }
        (ip, _) => Some(SocketAddr::new(ip, 53)),
    }
}

#[cfg(unix)]
fn zone_index(name: &str) -> Option<u32> {
    let c = std::ffi::CString::new(name).ok()?;
    // SAFETY: `c` is a valid NUL-terminated string for the duration of the call.
    let idx = unsafe { libc::if_nametoindex(c.as_ptr()) };
    (idx != 0).then_some(idx)
}

#[cfg(not(unix))]
fn zone_index(_name: &str) -> Option<u32> {
    None
}

/// Parse the PowerShell `ServerAddresses` output (one address per line).
/// The deprecated site-local defaults `fec0:0:0:ffff::1..3` are ignored.
pub fn parse_windows_dns_servers(text: &str) -> Vec<SocketAddr> {
    let mut out = Vec::new();
    for line in text.lines() {
        let t = line.trim();
        if t.to_ascii_lowercase().starts_with("fec0:0:0:ffff::") {
            continue;
        }
        if let Some(sa) = parse_ns_addr(t)
            && !out.contains(&sa)
        {
            out.push(sa);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reverse_names() {
        assert_eq!(
            reverse_name("192.0.2.10".parse().unwrap()),
            "10.2.0.192.in-addr.arpa."
        );
        assert_eq!(
            reverse_name("2001:db8::567:89ab".parse().unwrap()),
            "b.a.9.8.7.6.5.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.8.b.d.0.1.0.0.2.ip6.arpa."
        );
    }

    #[test]
    fn resolv_conf() {
        let t = "# comment\nsearch lan\nnameserver 192.168.1.1\nnameserver 192.168.1.1\n\
                 nameserver 2001:db8::53 # trailing\nnameserver fe80::1%7\noptions ndots:1\n\
                 nameserver bogus\nnameserver fe80::2%nosuchif0\n";
        let v = parse_resolv_conf(t);
        assert_eq!(v.len(), 3);
        assert_eq!(v[0], "192.168.1.1:53".parse().unwrap());
        assert_eq!(v[1], "[2001:db8::53]:53".parse().unwrap());
        match v[2] {
            SocketAddr::V6(a) => assert_eq!(a.scope_id(), 7),
            _ => panic!(),
        }
        assert!(parse_resolv_conf("").is_empty());
    }

    #[test]
    fn windows_servers() {
        let t = "192.168.1.1\r\n8.8.4.4\r\nfec0:0:0:ffff::1\r\nfec0:0:0:ffff::2\r\n2001:db8::1\r\n\r\n192.168.1.1\r\n";
        let v = parse_windows_dns_servers(t);
        assert_eq!(v.len(), 3);
        assert_eq!(v[2].ip().to_string(), "2001:db8::1");
    }

    #[test]
    fn server_parsing() {
        assert_eq!(parse_server("1.1.1.1").unwrap().port(), 53);
        assert_eq!(parse_server("1.1.1.1:5353").unwrap().port(), 5353);
        assert_eq!(parse_server("2001:db8::1").unwrap().port(), 53);
        assert_eq!(parse_server("[2001:db8::1]:54").unwrap().port(), 54);
        assert_eq!(parse_server("[2001:db8::1]").unwrap().port(), 53);
        assert!(parse_server("dns.google").is_err());
    }
}
