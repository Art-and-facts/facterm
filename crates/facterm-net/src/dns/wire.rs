//! DNS message encoding/decoding (RFC 1035, AAAA RFC 3596, SRV RFC 2782,
//! CAA RFC 8659, EDNS(0) RFC 6891 OPT pseudo-record in queries).

use crate::{NetError, Result};
use serde::Serialize;
use std::fmt;
use std::net::{Ipv4Addr, Ipv6Addr};
use std::str::FromStr;

/// Maximum encoded length of a domain name (RFC 1035 §2.3.4).
const MAX_NAME_LEN: usize = 255;
/// Maximum number of compression pointers followed while reading one name.
const MAX_POINTERS: usize = 64;
/// Advertised EDNS(0) UDP payload size (DNS flag day 2020 value).
pub const EDNS_UDP_SIZE: u16 = 1232;

/// Query / record type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
pub enum RecordType {
    A,
    Ns,
    Cname,
    Soa,
    Ptr,
    Mx,
    Txt,
    Aaaa,
    Srv,
    Opt,
    Caa,
    Other(u16),
}

impl RecordType {
    /// Types offered in the UI.
    pub const QUERYABLE: [RecordType; 10] = [
        RecordType::A,
        RecordType::Aaaa,
        RecordType::Cname,
        RecordType::Mx,
        RecordType::Ns,
        RecordType::Txt,
        RecordType::Soa,
        RecordType::Ptr,
        RecordType::Srv,
        RecordType::Caa,
    ];

    pub fn code(self) -> u16 {
        match self {
            RecordType::A => 1,
            RecordType::Ns => 2,
            RecordType::Cname => 5,
            RecordType::Soa => 6,
            RecordType::Ptr => 12,
            RecordType::Mx => 15,
            RecordType::Txt => 16,
            RecordType::Aaaa => 28,
            RecordType::Srv => 33,
            RecordType::Opt => 41,
            RecordType::Caa => 257,
            RecordType::Other(c) => c,
        }
    }

    pub fn from_code(c: u16) -> Self {
        match c {
            1 => RecordType::A,
            2 => RecordType::Ns,
            5 => RecordType::Cname,
            6 => RecordType::Soa,
            12 => RecordType::Ptr,
            15 => RecordType::Mx,
            16 => RecordType::Txt,
            28 => RecordType::Aaaa,
            33 => RecordType::Srv,
            41 => RecordType::Opt,
            257 => RecordType::Caa,
            c => RecordType::Other(c),
        }
    }
}

impl fmt::Display for RecordType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RecordType::A => f.write_str("A"),
            RecordType::Ns => f.write_str("NS"),
            RecordType::Cname => f.write_str("CNAME"),
            RecordType::Soa => f.write_str("SOA"),
            RecordType::Ptr => f.write_str("PTR"),
            RecordType::Mx => f.write_str("MX"),
            RecordType::Txt => f.write_str("TXT"),
            RecordType::Aaaa => f.write_str("AAAA"),
            RecordType::Srv => f.write_str("SRV"),
            RecordType::Opt => f.write_str("OPT"),
            RecordType::Caa => f.write_str("CAA"),
            RecordType::Other(c) => write!(f, "TYPE{c}"),
        }
    }
}

impl FromStr for RecordType {
    type Err = NetError;
    fn from_str(s: &str) -> Result<Self> {
        let u = s.trim().to_ascii_uppercase();
        Ok(match u.as_str() {
            "A" => RecordType::A,
            "NS" => RecordType::Ns,
            "CNAME" => RecordType::Cname,
            "SOA" => RecordType::Soa,
            "PTR" => RecordType::Ptr,
            "MX" => RecordType::Mx,
            "TXT" => RecordType::Txt,
            "AAAA" => RecordType::Aaaa,
            "SRV" => RecordType::Srv,
            "CAA" => RecordType::Caa,
            other => match other.strip_prefix("TYPE").and_then(|n| n.parse().ok()) {
                Some(c) => RecordType::from_code(c),
                None => return Err(NetError::InvalidInput(format!("unknown record type {s:?}"))),
            },
        })
    }
}

/// Decoded record data.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "UPPERCASE")]
pub enum RData {
    A {
        address: Ipv4Addr,
    },
    Aaaa {
        address: Ipv6Addr,
    },
    Cname {
        target: String,
    },
    Ns {
        target: String,
    },
    Ptr {
        target: String,
    },
    Mx {
        preference: u16,
        exchange: String,
    },
    Txt {
        strings: Vec<String>,
    },
    Soa {
        mname: String,
        rname: String,
        serial: u32,
        refresh: u32,
        retry: u32,
        expire: u32,
        minimum: u32,
    },
    Srv {
        priority: u16,
        weight: u16,
        port: u16,
        target: String,
    },
    Caa {
        flags: u8,
        tag: String,
        value: String,
    },
    Unknown {
        rtype: u16,
        hex: String,
    },
}

impl fmt::Display for RData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RData::A { address } => write!(f, "{address}"),
            RData::Aaaa { address } => write!(f, "{address}"),
            RData::Cname { target } | RData::Ns { target } | RData::Ptr { target } => {
                f.write_str(target)
            }
            RData::Mx {
                preference,
                exchange,
            } => write!(f, "{preference} {exchange}"),
            RData::Txt { strings } => {
                let parts: Vec<String> = strings.iter().map(|s| format!("{s:?}")).collect();
                f.write_str(&parts.join(" "))
            }
            RData::Soa {
                mname,
                rname,
                serial,
                refresh,
                retry,
                expire,
                minimum,
            } => write!(
                f,
                "{mname} {rname} {serial} {refresh} {retry} {expire} {minimum}"
            ),
            RData::Srv {
                priority,
                weight,
                port,
                target,
            } => write!(f, "{priority} {weight} {port} {target}"),
            RData::Caa { flags, tag, value } => write!(f, "{flags} {tag} {value:?}"),
            RData::Unknown { hex, .. } => write!(f, "\\# {hex}"),
        }
    }
}

/// One resource record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Record {
    pub name: String,
    pub rtype: RecordType,
    pub class: u16,
    pub ttl: u32,
    pub data: RData,
}

/// One question.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Question {
    pub name: String,
    pub qtype: RecordType,
    pub class: u16,
}

/// A decoded DNS message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Message {
    pub id: u16,
    pub response: bool,
    pub opcode: u8,
    pub authoritative: bool,
    pub truncated: bool,
    pub recursion_desired: bool,
    pub recursion_available: bool,
    pub authentic_data: bool,
    pub rcode: u8,
    pub questions: Vec<Question>,
    pub answers: Vec<Record>,
    pub authority: Vec<Record>,
    pub additional: Vec<Record>,
}

/// Textual name of a response code.
pub fn rcode_name(rcode: u8) -> String {
    match rcode {
        0 => "NOERROR".into(),
        1 => "FORMERR".into(),
        2 => "SERVFAIL".into(),
        3 => "NXDOMAIN".into(),
        4 => "NOTIMP".into(),
        5 => "REFUSED".into(),
        6 => "YXDOMAIN".into(),
        7 => "YXRRSET".into(),
        8 => "NXRRSET".into(),
        9 => "NOTAUTH".into(),
        10 => "NOTZONE".into(),
        n => format!("RCODE{n}"),
    }
}

/// Encode a domain name in wire format (no compression).
pub fn encode_name(name: &str, out: &mut Vec<u8>) -> Result<()> {
    let name = name.trim();
    let trimmed = name.strip_suffix('.').unwrap_or(name);
    let start = out.len();
    if !trimmed.is_empty() {
        for label in trimmed.split('.') {
            let b = label.as_bytes();
            if b.is_empty() {
                return Err(NetError::InvalidInput(format!("empty label in {name:?}")));
            }
            if b.len() > 63 {
                return Err(NetError::InvalidInput(format!(
                    "label longer than 63 bytes in {name:?}"
                )));
            }
            if b.iter()
                .any(|c| c.is_ascii_whitespace() || c.is_ascii_control())
            {
                return Err(NetError::InvalidInput(format!(
                    "invalid character in {name:?}"
                )));
            }
            out.push(b.len() as u8);
            out.extend_from_slice(b);
        }
    }
    out.push(0);
    if out.len() - start > MAX_NAME_LEN {
        return Err(NetError::InvalidInput(format!("name too long: {name:?}")));
    }
    Ok(())
}

/// Build a standard query with one question and an EDNS(0) OPT record.
pub fn build_query(
    id: u16,
    name: &str,
    qtype: RecordType,
    recursion_desired: bool,
) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(64);
    out.extend_from_slice(&id.to_be_bytes());
    let flags: u16 = if recursion_desired { 0x0100 } else { 0 };
    out.extend_from_slice(&flags.to_be_bytes());
    out.extend_from_slice(&1u16.to_be_bytes()); // QDCOUNT
    out.extend_from_slice(&0u16.to_be_bytes()); // ANCOUNT
    out.extend_from_slice(&0u16.to_be_bytes()); // NSCOUNT
    out.extend_from_slice(&1u16.to_be_bytes()); // ARCOUNT (OPT)
    encode_name(name, &mut out)?;
    out.extend_from_slice(&qtype.code().to_be_bytes());
    out.extend_from_slice(&1u16.to_be_bytes()); // IN
    // OPT pseudo-RR: root name, type 41, class = UDP size, ttl = 0, rdlen 0.
    out.push(0);
    out.extend_from_slice(&41u16.to_be_bytes());
    out.extend_from_slice(&EDNS_UDP_SIZE.to_be_bytes());
    out.extend_from_slice(&0u32.to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes());
    Ok(out)
}

struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
}

fn truncated(what: &str) -> NetError {
    NetError::Protocol(format!("truncated DNS message ({what})"))
}

impl<'a> Reader<'a> {
    fn u8(&mut self) -> Result<u8> {
        let v = *self.buf.get(self.pos).ok_or_else(|| truncated("u8"))?;
        self.pos += 1;
        Ok(v)
    }
    fn u16(&mut self) -> Result<u16> {
        let b = self.bytes(2)?;
        Ok(u16::from_be_bytes([b[0], b[1]]))
    }
    fn u32(&mut self) -> Result<u32> {
        let b = self.bytes(4)?;
        Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn bytes(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self.pos.checked_add(n).ok_or_else(|| truncated("length"))?;
        let s = self
            .buf
            .get(self.pos..end)
            .ok_or_else(|| truncated("data"))?;
        self.pos = end;
        Ok(s)
    }

    /// Read a possibly compressed name. Pointers must point strictly
    /// backwards (which makes loops impossible) and are capped in number.
    fn name(&mut self) -> Result<String> {
        let mut labels: Vec<String> = Vec::new();
        let mut pos = self.pos;
        let mut jumped = false;
        let mut pointers = 0usize;
        let mut wire_len = 0usize;
        // Lowest offset we may jump to: any pointer must go below the
        // start of the label sequence currently being read.
        let mut limit = self.pos;
        loop {
            let len = *self.buf.get(pos).ok_or_else(|| truncated("name"))?;
            match len & 0xC0 {
                0x00 => {
                    if len == 0 {
                        if !jumped {
                            self.pos = pos + 1;
                        }
                        break;
                    }
                    let l = usize::from(len);
                    let label = self
                        .buf
                        .get(pos + 1..pos + 1 + l)
                        .ok_or_else(|| truncated("label"))?;
                    wire_len += l + 1;
                    if wire_len + 1 > MAX_NAME_LEN {
                        return Err(NetError::Protocol("DNS name too long".into()));
                    }
                    labels.push(escape_label(label));
                    pos += 1 + l;
                }
                0xC0 => {
                    let lo = *self.buf.get(pos + 1).ok_or_else(|| truncated("pointer"))?;
                    let target = (usize::from(len & 0x3F) << 8) | usize::from(lo);
                    if target >= limit {
                        return Err(NetError::Protocol(
                            "DNS compression pointer does not point backwards (loop?)".into(),
                        ));
                    }
                    pointers += 1;
                    if pointers > MAX_POINTERS {
                        return Err(NetError::Protocol(
                            "too many DNS compression pointers".into(),
                        ));
                    }
                    if !jumped {
                        self.pos = pos + 2;
                        jumped = true;
                    }
                    limit = target;
                    pos = target;
                }
                _ => {
                    return Err(NetError::Protocol(format!(
                        "unsupported DNS label type 0x{len:02x}"
                    )));
                }
            }
        }
        if labels.is_empty() {
            Ok(".".into())
        } else {
            Ok(labels.join(".") + ".")
        }
    }
}

fn escape_label(b: &[u8]) -> String {
    let mut s = String::with_capacity(b.len());
    for &c in b {
        if c == b'.' || c == b'\\' {
            s.push('\\');
            s.push(c as char);
        } else if c.is_ascii_graphic() {
            s.push(c as char);
        } else {
            s.push_str(&format!("\\{c:03}"));
        }
    }
    s
}

fn char_string(r: &mut Reader<'_>) -> Result<String> {
    let l = r.u8()?;
    let b = r.bytes(usize::from(l))?;
    Ok(String::from_utf8_lossy(b).into_owned())
}

fn parse_record(r: &mut Reader<'_>) -> Result<Record> {
    let name = r.name()?;
    let rtype = RecordType::from_code(r.u16()?);
    let class = r.u16()?;
    let ttl = r.u32()?;
    let rdlen = usize::from(r.u16()?);
    let start = r.pos;
    let end = start.checked_add(rdlen).ok_or_else(|| truncated("rdata"))?;
    if end > r.buf.len() {
        return Err(truncated("rdata"));
    }
    let data = parse_rdata(r, rtype, end).map_err(|e| match e {
        NetError::Protocol(m) => NetError::Protocol(format!("{rtype} record: {m}")),
        e => e,
    })?;
    // Whatever the decoder consumed, continue right after the RDATA.
    r.pos = end;
    Ok(Record {
        name,
        rtype,
        class,
        ttl,
        data,
    })
}

fn parse_rdata(r: &mut Reader<'_>, rtype: RecordType, end: usize) -> Result<RData> {
    let rdlen = end - r.pos;
    let data = match rtype {
        RecordType::A => {
            if rdlen != 4 {
                return Err(NetError::Protocol("bad A length".into()));
            }
            let b = r.bytes(4)?;
            RData::A {
                address: Ipv4Addr::new(b[0], b[1], b[2], b[3]),
            }
        }
        RecordType::Aaaa => {
            if rdlen != 16 {
                return Err(NetError::Protocol("bad AAAA length".into()));
            }
            let b: [u8; 16] = r.bytes(16)?.try_into().map_err(|_| truncated("AAAA"))?;
            RData::Aaaa {
                address: Ipv6Addr::from(b),
            }
        }
        RecordType::Cname => RData::Cname { target: r.name()? },
        RecordType::Ns => RData::Ns { target: r.name()? },
        RecordType::Ptr => RData::Ptr { target: r.name()? },
        RecordType::Mx => RData::Mx {
            preference: r.u16()?,
            exchange: r.name()?,
        },
        RecordType::Txt => {
            let mut strings = Vec::new();
            while r.pos < end {
                strings.push(char_string(r)?);
            }
            RData::Txt { strings }
        }
        RecordType::Soa => RData::Soa {
            mname: r.name()?,
            rname: r.name()?,
            serial: r.u32()?,
            refresh: r.u32()?,
            retry: r.u32()?,
            expire: r.u32()?,
            minimum: r.u32()?,
        },
        RecordType::Srv => RData::Srv {
            priority: r.u16()?,
            weight: r.u16()?,
            port: r.u16()?,
            target: r.name()?,
        },
        RecordType::Caa => {
            let flags = r.u8()?;
            let tag = char_string(r)?;
            let rest = end
                .checked_sub(r.pos)
                .ok_or_else(|| NetError::Protocol("bad CAA length".into()))?;
            let value = String::from_utf8_lossy(r.bytes(rest)?).into_owned();
            RData::Caa { flags, tag, value }
        }
        RecordType::Opt | RecordType::Other(_) => {
            let b = r.bytes(rdlen)?;
            RData::Unknown {
                rtype: rtype.code(),
                hex: b.iter().map(|x| format!("{x:02x}")).collect(),
            }
        }
    };
    if r.pos > end {
        return Err(NetError::Protocol("record data overruns its length".into()));
    }
    Ok(data)
}

/// Decode a DNS message.
pub fn parse_message(buf: &[u8]) -> Result<Message> {
    let mut r = Reader { buf, pos: 0 };
    if buf.len() < 12 {
        return Err(truncated("header"));
    }
    let id = r.u16()?;
    let flags = r.u16()?;
    let qd = r.u16()?;
    let an = r.u16()?;
    let ns = r.u16()?;
    let ar = r.u16()?;
    let mut questions = Vec::new();
    for _ in 0..qd {
        let name = r.name()?;
        let qtype = RecordType::from_code(r.u16()?);
        let class = r.u16()?;
        questions.push(Question { name, qtype, class });
    }
    let mut section = |n: u16| -> Result<Vec<Record>> {
        let mut v = Vec::new();
        for _ in 0..n {
            v.push(parse_record(&mut r)?);
        }
        Ok(v)
    };
    let answers = section(an)?;
    let authority = section(ns)?;
    let additional = section(ar)?;
    Ok(Message {
        id,
        response: flags & 0x8000 != 0,
        opcode: ((flags >> 11) & 0x0F) as u8,
        authoritative: flags & 0x0400 != 0,
        truncated: flags & 0x0200 != 0,
        recursion_desired: flags & 0x0100 != 0,
        recursion_available: flags & 0x0080 != 0,
        authentic_data: flags & 0x0020 != 0,
        rcode: (flags & 0x000F) as u8,
        questions,
        answers,
        authority,
        additional,
    })
}

/// Parse only the header fields needed to match a response (id, TC flag).
pub fn peek_header(buf: &[u8]) -> Option<(u16, bool)> {
    if buf.len() < 12 {
        return None;
    }
    let id = u16::from_be_bytes([buf[0], buf[1]]);
    let flags = u16::from_be_bytes([buf[2], buf[3]]);
    Some((id, flags & 0x0200 != 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(id: u16, flags: u16, qd: u16, an: u16, ns: u16, ar: u16) -> Vec<u8> {
        let mut v = Vec::new();
        for x in [id, flags, qd, an, ns, ar] {
            v.extend_from_slice(&x.to_be_bytes());
        }
        v
    }

    #[test]
    fn query_encoding() {
        let q = build_query(0xBEEF, "www.Example.com.", RecordType::Aaaa, true).unwrap();
        assert_eq!(&q[..2], &[0xBE, 0xEF]);
        assert_eq!(&q[2..4], &[0x01, 0x00]);
        assert_eq!(&q[4..6], &[0, 1]);
        assert_eq!(&q[10..12], &[0, 1]);
        assert_eq!(&q[12..29], b"\x03www\x07Example\x03com\x00".as_slice());
        assert_eq!(&q[29..33], &[0, 28, 0, 1]);
        // OPT record
        assert_eq!(&q[33..], &[0, 0, 41, 0x04, 0xD0, 0, 0, 0, 0, 0, 0]);
        let parsed = parse_message(&q).unwrap();
        assert_eq!(parsed.questions[0].name, "www.Example.com.");
        assert_eq!(parsed.questions[0].qtype, RecordType::Aaaa);
        assert!(parsed.recursion_desired);
        assert_eq!(parsed.additional[0].rtype, RecordType::Opt);
    }

    #[test]
    fn bad_names_rejected() {
        let mut v = Vec::new();
        assert!(encode_name(&"a".repeat(64), &mut v).is_err());
        assert!(encode_name("a..b", &mut v).is_err());
        assert!(encode_name("a b.com", &mut v).is_err());
        let long = vec!["abcdefghij"; 30].join(".");
        assert!(encode_name(&long, &mut v).is_err());
        let mut root = Vec::new();
        encode_name(".", &mut root).unwrap();
        assert_eq!(root, vec![0]);
    }

    #[test]
    fn compression_pointers() {
        // Response to example.com A with two answers using pointers.
        let mut m = header(7, 0x8180, 1, 3, 0, 0);
        m.extend_from_slice(b"\x07example\x03com\x00\x00\x01\x00\x01"); // q at 12
        // answer 1: name = ptr to 12
        m.extend_from_slice(&[
            0xC0, 12, 0, 1, 0, 1, 0, 0, 0x0E, 0x10, 0, 4, 93, 184, 216, 34,
        ]);
        // answer 2: CNAME www.<ptr 12> -> target "cdn" + ptr to 12
        let www_off = m.len();
        m.extend_from_slice(b"\x03www\xC0\x0C");
        m.extend_from_slice(&[0, 5, 0, 1, 0, 0, 0, 60, 0, 6]);
        m.extend_from_slice(b"\x03cdn\xC0\x0C");
        // answer 3: MX at ptr to www (pointer to a name which itself has a pointer)
        m.extend_from_slice(&[
            0xC0,
            www_off as u8,
            0,
            15,
            0,
            1,
            0,
            0,
            0,
            60,
            0,
            4,
            0,
            10,
            0xC0,
            12,
        ]);
        let msg = parse_message(&m).unwrap();
        assert!(msg.response);
        assert!(msg.recursion_available);
        assert_eq!(msg.answers.len(), 3);
        assert_eq!(msg.answers[0].name, "example.com.");
        assert_eq!(
            msg.answers[0].data,
            RData::A {
                address: Ipv4Addr::new(93, 184, 216, 34)
            }
        );
        assert_eq!(msg.answers[1].name, "www.example.com.");
        assert_eq!(
            msg.answers[1].data,
            RData::Cname {
                target: "cdn.example.com.".into()
            }
        );
        assert_eq!(msg.answers[2].name, "www.example.com.");
        assert_eq!(
            msg.answers[2].data,
            RData::Mx {
                preference: 10,
                exchange: "example.com.".into()
            }
        );
    }

    #[test]
    fn pointer_loops_rejected() {
        // Self pointer at offset 12.
        let mut m = header(1, 0x8180, 1, 0, 0, 0);
        m.extend_from_slice(&[0xC0, 12, 0, 1, 0, 1]);
        assert!(parse_message(&m).is_err());
        // Forward pointer.
        let mut m = header(1, 0x8180, 1, 0, 0, 0);
        m.extend_from_slice(&[0xC0, 20, 0, 1, 0, 1, 0, 0, 0]);
        assert!(parse_message(&m).is_err());
        // Two names pointing at each other: second label sequence at 14
        // points to 12 which points to 14.
        let mut m = header(1, 0x8180, 2, 0, 0, 0);
        m.extend_from_slice(&[0xC0, 16, 0, 1, 0, 1]); // q1 @12 -> 16 (forward)
        m.extend_from_slice(&[0xC0, 12, 0, 1, 0, 1]); // q2 @18 -> 12
        assert!(parse_message(&m).is_err());
        // A label followed by a pointer back to its own start.
        let mut m = header(1, 0x8180, 1, 0, 0, 0);
        m.extend_from_slice(&[1, b'a', 0xC0, 12, 0, 1, 0, 1]);
        assert!(parse_message(&m).is_err());
    }

    #[test]
    fn truncated_packets_rejected() {
        let mut m = header(7, 0x8180, 1, 1, 0, 0);
        m.extend_from_slice(b"\x07example\x03com\x00\x00\x01\x00\x01");
        m.extend_from_slice(&[
            0xC0, 12, 0, 1, 0, 1, 0, 0, 0x0E, 0x10, 0, 4, 93, 184, 216, 34,
        ]);
        assert!(parse_message(&m).is_ok());
        for cut in 0..m.len() {
            assert!(parse_message(&m[..cut]).is_err(), "cut at {cut} accepted");
        }
        // RDLENGTH larger than remaining data.
        let mut bad = m.clone();
        let l = bad.len();
        bad[l - 5] = 0xFF;
        assert!(parse_message(&bad).is_err());
        // Bad A length.
        let mut bad = m;
        bad[l - 5] = 3;
        bad.pop();
        assert!(parse_message(&bad).is_err());
    }

    #[test]
    fn all_record_types() {
        let mut m = header(9, 0x8580, 0, 8, 0, 0);
        let rr = |m: &mut Vec<u8>, t: u16, rdata: &[u8]| {
            m.push(0);
            m.extend_from_slice(&t.to_be_bytes());
            m.extend_from_slice(&[0, 1, 0, 0, 1, 0]);
            m.extend_from_slice(&(rdata.len() as u16).to_be_bytes());
            m.extend_from_slice(rdata);
        };
        let mut aaaa = vec![0x20, 0x01, 0x0d, 0xb8];
        aaaa.extend_from_slice(&[0; 11]);
        aaaa.push(1);
        rr(&mut m, 28, &aaaa);
        rr(&mut m, 16, b"\x05hello\x05world");
        let mut soa = b"\x02ns\x00\x04host\x00".to_vec();
        for x in [2024u32, 3600, 600, 86400, 300] {
            soa.extend_from_slice(&x.to_be_bytes());
        }
        rr(&mut m, 6, &soa);
        rr(&mut m, 33, b"\x00\x0a\x00\x05\x01\xbb\x03srv\x00");
        rr(&mut m, 257, b"\x00\x05issueletsencrypt.org");
        rr(&mut m, 12, b"\x03ptr\x00");
        rr(&mut m, 2, b"\x02ns\x00");
        rr(&mut m, 99, b"\xde\xad");
        let msg = parse_message(&m).unwrap();
        assert!(msg.authoritative);
        let d: Vec<String> = msg.answers.iter().map(|r| r.data.to_string()).collect();
        assert_eq!(d[0], "2001:db8::1");
        assert_eq!(d[1], "\"hello\" \"world\"");
        assert_eq!(d[2], "ns. host. 2024 3600 600 86400 300");
        assert_eq!(d[3], "10 5 443 srv.");
        assert_eq!(d[4], "0 issue \"letsencrypt.org\"");
        assert_eq!(d[5], "ptr.");
        assert_eq!(d[6], "ns.");
        assert_eq!(d[7], "\\# dead");
        assert_eq!(msg.answers[7].rtype, RecordType::Other(99));
        assert_eq!(msg.answers[0].ttl, 256);
    }

    #[test]
    fn record_type_parsing() {
        assert_eq!("aaaa".parse::<RecordType>().unwrap(), RecordType::Aaaa);
        assert_eq!(
            "TYPE65".parse::<RecordType>().unwrap(),
            RecordType::Other(65)
        );
        assert!("BOGUS".parse::<RecordType>().is_err());
        for t in RecordType::QUERYABLE {
            assert_eq!(t.to_string().parse::<RecordType>().unwrap(), t);
            assert_eq!(RecordType::from_code(t.code()), t);
        }
        assert_eq!(rcode_name(3), "NXDOMAIN");
    }
}
