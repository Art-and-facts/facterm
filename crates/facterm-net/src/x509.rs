//! Minimal X.509 certificate reader (RFC 5280) built on a tiny DER parser.
//!
//! Only the fields shown to the user are decoded: subject, issuer, SANs,
//! validity, serial, signature algorithm, public key type/size, basic
//! constraints and the SHA-256 fingerprint. Signatures are *not* checked
//! here (chain verification is done by rustls / the platform verifier).

use crate::util::{days_from_civil, format_rfc3339, hex_colon, now_unix};
use crate::{NetError, Result};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// Decoded certificate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CertInfo {
    pub subject: String,
    pub issuer: String,
    pub common_name: Option<String>,
    /// Subject alternative names, prefixed `DNS:`, `IP:`, `email:`, `URI:`.
    pub sans: Vec<String>,
    pub not_before: String,
    pub not_after: String,
    pub not_before_unix: i64,
    pub not_after_unix: i64,
    /// Whole days until expiry (negative when expired), at parse time.
    pub days_left: i64,
    pub serial: String,
    pub signature_algorithm: String,
    pub key_type: String,
    pub key_bits: Option<u32>,
    pub sha256_fingerprint: String,
    pub is_ca: bool,
    /// Subject equals issuer (self-issued; usually self-signed).
    pub self_issued: bool,
}

impl CertInfo {
    pub fn dns_names(&self) -> impl Iterator<Item = &str> {
        self.sans.iter().filter_map(|s| s.strip_prefix("DNS:"))
    }

    pub fn ip_addresses(&self) -> impl Iterator<Item = IpAddr> + '_ {
        self.sans
            .iter()
            .filter_map(|s| s.strip_prefix("IP:"))
            .filter_map(|s| s.parse().ok())
    }

    pub fn is_expired_at(&self, t: i64) -> bool {
        t > self.not_after_unix
    }

    pub fn is_not_yet_valid_at(&self, t: i64) -> bool {
        t < self.not_before_unix
    }

    /// RFC 6125 style match of `host` (DNS name or IP literal) against the
    /// SANs; wildcard only as the whole left-most label. When the
    /// certificate has no SAN at all the CN is used (legacy behaviour).
    pub fn matches_host(&self, host: &str) -> bool {
        let host = crate::util::strip_brackets(host.trim());
        if let Ok(ip) = host.parse::<IpAddr>() {
            return self.ip_addresses().any(|a| a == ip);
        }
        let host = host.trim_end_matches('.').to_ascii_lowercase();
        let mut names: Vec<String> = self.dns_names().map(|n| n.to_ascii_lowercase()).collect();
        if self.sans.is_empty()
            && let Some(cn) = &self.common_name
        {
            names.push(cn.to_ascii_lowercase());
        }
        names
            .iter()
            .any(|pat| dns_match(pat.trim_end_matches('.'), &host))
    }
}

fn dns_match(pattern: &str, host: &str) -> bool {
    if let Some(rest) = pattern.strip_prefix("*.") {
        match host.split_once('.') {
            Some((first, tail)) => !first.is_empty() && tail == rest && rest.contains('.'),
            None => false,
        }
    } else {
        pattern == host
    }
}

// ---------------------------------------------------------------- DER

#[derive(Clone, Copy)]
struct Tlv<'a> {
    tag: u8,
    content: &'a [u8],
    raw: &'a [u8],
}

struct Der<'a> {
    buf: &'a [u8],
    pos: usize,
}

fn bad(m: &str) -> NetError {
    NetError::Protocol(format!("malformed certificate: {m}"))
}

impl<'a> Der<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Der { buf, pos: 0 }
    }

    fn is_empty(&self) -> bool {
        self.pos >= self.buf.len()
    }

    fn peek_tag(&self) -> Option<u8> {
        self.buf.get(self.pos).copied()
    }

    fn next(&mut self) -> Result<Tlv<'a>> {
        let start = self.pos;
        let tag = *self
            .buf
            .get(self.pos)
            .ok_or_else(|| bad("unexpected end"))?;
        if tag & 0x1F == 0x1F {
            return Err(bad("high tag numbers are not supported"));
        }
        let first = *self
            .buf
            .get(self.pos + 1)
            .ok_or_else(|| bad("missing length"))?;
        let mut p = self.pos + 2;
        let len = if first & 0x80 == 0 {
            usize::from(first)
        } else {
            let n = usize::from(first & 0x7F);
            if n == 0 || n > 4 {
                return Err(bad("unsupported length encoding"));
            }
            let mut l = 0usize;
            for _ in 0..n {
                let b = *self.buf.get(p).ok_or_else(|| bad("truncated length"))?;
                l = (l << 8) | usize::from(b);
                p += 1;
            }
            l
        };
        let end = p.checked_add(len).ok_or_else(|| bad("length overflow"))?;
        let content = self.buf.get(p..end).ok_or_else(|| bad("truncated value"))?;
        self.pos = end;
        Ok(Tlv {
            tag,
            content,
            raw: &self.buf[start..end],
        })
    }

    fn expect(&mut self, tag: u8, what: &str) -> Result<Tlv<'a>> {
        let t = self.next()?;
        if t.tag != tag {
            return Err(bad(&format!(
                "expected {what} (tag 0x{tag:02x}), found 0x{:02x}",
                t.tag
            )));
        }
        Ok(t)
    }
}

fn oid_to_string(b: &[u8]) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut v: u64 = 0;
    let mut first = true;
    for &byte in b {
        v = (v << 7) | u64::from(byte & 0x7F);
        if byte & 0x80 == 0 {
            if first {
                let (a, c) = if v < 40 {
                    (0, v)
                } else if v < 80 {
                    (1, v - 40)
                } else {
                    (2, v - 80)
                };
                parts.push(a.to_string());
                parts.push(c.to_string());
                first = false;
            } else {
                parts.push(v.to_string());
            }
            v = 0;
        }
    }
    parts.join(".")
}

fn attr_name(oid: &str) -> String {
    match oid {
        "2.5.4.3" => "CN".into(),
        "2.5.4.4" => "SN".into(),
        "2.5.4.5" => "serialNumber".into(),
        "2.5.4.6" => "C".into(),
        "2.5.4.7" => "L".into(),
        "2.5.4.8" => "ST".into(),
        "2.5.4.9" => "street".into(),
        "2.5.4.10" => "O".into(),
        "2.5.4.11" => "OU".into(),
        "2.5.4.12" => "title".into(),
        "2.5.4.42" => "GN".into(),
        "2.5.4.97" => "organizationIdentifier".into(),
        "1.2.840.113549.1.9.1" => "emailAddress".into(),
        "0.9.2342.19200300.100.1.25" => "DC".into(),
        "1.3.6.1.4.1.311.60.2.1.3" => "jurisdictionC".into(),
        "2.5.4.15" => "businessCategory".into(),
        other => other.into(),
    }
}

fn decode_string(t: &Tlv<'_>) -> String {
    match t.tag {
        // BMPString: UTF-16BE
        0x1E => {
            let units: Vec<u16> = t
                .content
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_be_bytes([c[0], c[1]]))
                .collect();
            String::from_utf16_lossy(&units)
        }
        // UniversalString: UTF-32BE
        0x1C => t
            .content
            .as_chunks::<4>()
            .0
            .iter()
            .filter_map(|c| char::from_u32(u32::from_be_bytes([c[0], c[1], c[2], c[3]])))
            .collect(),
        _ => String::from_utf8_lossy(t.content).into_owned(),
    }
}

/// Render a Name as `CN=..., O=..., C=...` (in encoded order).
fn parse_name(content: &[u8]) -> Result<(String, Option<String>)> {
    let mut d = Der::new(content);
    let mut parts = Vec::new();
    let mut cn = None;
    while !d.is_empty() {
        let set = d.expect(0x31, "RDN SET")?;
        let mut s = Der::new(set.content);
        while !s.is_empty() {
            let atv = s.expect(0x30, "AttributeTypeAndValue")?;
            let mut a = Der::new(atv.content);
            let oid = oid_to_string(a.expect(0x06, "attribute OID")?.content);
            let val = decode_string(&a.next()?);
            let name = attr_name(&oid);
            if name == "CN" && cn.is_none() {
                cn = Some(val.clone());
            }
            parts.push(format!("{name}={val}"));
        }
    }
    Ok((parts.join(", "), cn))
}

fn digits(b: &[u8]) -> Result<u32> {
    let mut v = 0u32;
    for &c in b {
        if !c.is_ascii_digit() {
            return Err(bad("non-digit in time"));
        }
        v = v * 10 + u32::from(c - b'0');
    }
    Ok(v)
}

fn parse_time(t: &Tlv<'_>) -> Result<i64> {
    let s = t.content;
    let (year, rest) = match t.tag {
        0x17 => {
            if s.len() < 12 {
                return Err(bad("short UTCTime"));
            }
            let yy = digits(&s[..2])? as i64;
            (if yy >= 50 { 1900 + yy } else { 2000 + yy }, &s[2..])
        }
        0x18 => {
            if s.len() < 14 {
                return Err(bad("short GeneralizedTime"));
            }
            (digits(&s[..4])? as i64, &s[4..])
        }
        _ => return Err(bad("unknown time type")),
    };
    let mo = digits(&rest[0..2])?;
    let d = digits(&rest[2..4])?;
    let h = digits(&rest[4..6])?;
    let mi = digits(&rest[6..8])?;
    let se = digits(&rest[8..10])?;
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || se > 60 {
        return Err(bad("time out of range"));
    }
    Ok(days_from_civil(year, mo, d) * 86_400
        + i64::from(h) * 3600
        + i64::from(mi) * 60
        + i64::from(se))
}

fn sig_alg_name(oid: &str) -> String {
    match oid {
        "1.2.840.113549.1.1.4" => "md5WithRSAEncryption".into(),
        "1.2.840.113549.1.1.5" => "sha1WithRSAEncryption".into(),
        "1.2.840.113549.1.1.10" => "RSASSA-PSS".into(),
        "1.2.840.113549.1.1.11" => "sha256WithRSAEncryption".into(),
        "1.2.840.113549.1.1.12" => "sha384WithRSAEncryption".into(),
        "1.2.840.113549.1.1.13" => "sha512WithRSAEncryption".into(),
        "1.2.840.10045.4.1" => "ecdsa-with-SHA1".into(),
        "1.2.840.10045.4.3.2" => "ecdsa-with-SHA256".into(),
        "1.2.840.10045.4.3.3" => "ecdsa-with-SHA384".into(),
        "1.2.840.10045.4.3.4" => "ecdsa-with-SHA512".into(),
        "1.3.101.112" => "Ed25519".into(),
        "1.3.101.113" => "Ed448".into(),
        other => other.into(),
    }
}

fn curve(oid: &str) -> (String, Option<u32>) {
    match oid {
        "1.2.840.10045.3.1.7" => ("P-256".into(), Some(256)),
        "1.3.132.0.34" => ("P-384".into(), Some(384)),
        "1.3.132.0.35" => ("P-521".into(), Some(521)),
        "1.3.132.0.10" => ("secp256k1".into(), Some(256)),
        other => (other.into(), None),
    }
}

fn integer_bits(b: &[u8]) -> u32 {
    let mut s = b;
    while let [0, rest @ ..] = s {
        s = rest;
    }
    match s.first() {
        None => 0,
        Some(&f) => (s.len() as u32 - 1) * 8 + (8 - f.leading_zeros()),
    }
}

fn parse_spki(content: &[u8]) -> Result<(String, Option<u32>)> {
    let mut d = Der::new(content);
    let alg = d.expect(0x30, "SPKI algorithm")?;
    let key = d.expect(0x03, "public key BIT STRING")?;
    let mut a = Der::new(alg.content);
    let oid = oid_to_string(a.expect(0x06, "key OID")?.content);
    let key_bytes = key.content.get(1..).unwrap_or(&[]);
    Ok(match oid.as_str() {
        "1.2.840.113549.1.1.1" | "1.2.840.113549.1.1.10" => {
            let bits = (|| -> Result<u32> {
                let mut k = Der::new(key_bytes);
                let seq = k.expect(0x30, "RSA key")?;
                let mut s = Der::new(seq.content);
                Ok(integer_bits(s.expect(0x02, "modulus")?.content))
            })()
            .ok();
            ("RSA".into(), bits)
        }
        "1.2.840.10045.2.1" => {
            let c = match a.next() {
                Ok(p) if p.tag == 0x06 => curve(&oid_to_string(p.content)),
                _ => ("unknown curve".into(), None),
            };
            (format!("EC {}", c.0), c.1)
        }
        "1.3.101.112" => ("Ed25519".into(), Some(256)),
        "1.3.101.113" => ("Ed448".into(), Some(456)),
        "1.2.840.10040.4.1" => ("DSA".into(), None),
        other => (other.into(), None),
    })
}

fn parse_san(ext: &[u8], out: &mut Vec<String>) -> Result<()> {
    let mut d = Der::new(ext);
    let seq = d.expect(0x30, "GeneralNames")?;
    let mut g = Der::new(seq.content);
    while !g.is_empty() {
        let t = g.next()?;
        match t.tag {
            0x81 => out.push(format!("email:{}", String::from_utf8_lossy(t.content))),
            0x82 => out.push(format!("DNS:{}", String::from_utf8_lossy(t.content))),
            0x86 => out.push(format!("URI:{}", String::from_utf8_lossy(t.content))),
            0x87 => {
                let ip = match t.content.len() {
                    4 => IpAddr::V4(Ipv4Addr::new(
                        t.content[0],
                        t.content[1],
                        t.content[2],
                        t.content[3],
                    )),
                    16 => {
                        let mut a = [0u8; 16];
                        a.copy_from_slice(t.content);
                        IpAddr::V6(Ipv6Addr::from(a))
                    }
                    _ => continue,
                };
                out.push(format!("IP:{ip}"));
            }
            _ => {}
        }
    }
    Ok(())
}

/// Parse a DER-encoded certificate.
pub fn parse_certificate(der: &[u8]) -> Result<CertInfo> {
    let mut top = Der::new(der);
    let cert = top.expect(0x30, "Certificate")?;
    let mut c = Der::new(cert.content);
    let tbs = c.expect(0x30, "TBSCertificate")?;
    let outer_sig = c.expect(0x30, "signatureAlgorithm")?;
    let mut t = Der::new(tbs.content);
    if t.peek_tag() == Some(0xA0) {
        t.next()?;
    }
    let serial = t.expect(0x02, "serialNumber")?;
    let _inner_sig = t.expect(0x30, "signature")?;
    let issuer = t.expect(0x30, "issuer")?;
    let validity = t.expect(0x30, "validity")?;
    let subject = t.expect(0x30, "subject")?;
    let spki = t.expect(0x30, "subjectPublicKeyInfo")?;
    let mut sans = Vec::new();
    let mut is_ca = false;
    while !t.is_empty() {
        let opt = t.next()?;
        if opt.tag != 0xA3 {
            continue;
        }
        let mut e = Der::new(opt.content);
        let exts = e.expect(0x30, "Extensions")?;
        let mut x = Der::new(exts.content);
        while !x.is_empty() {
            let ext = x.expect(0x30, "Extension")?;
            let mut f = Der::new(ext.content);
            let oid = oid_to_string(f.expect(0x06, "extnID")?.content);
            let mut v = f.next()?;
            if v.tag == 0x01 {
                v = f.next()?;
            }
            if v.tag != 0x04 {
                return Err(bad("extension value is not an OCTET STRING"));
            }
            match oid.as_str() {
                "2.5.29.17" => parse_san(v.content, &mut sans)?,
                "2.5.29.19" => {
                    let mut b = Der::new(v.content);
                    if let Ok(seq) = b.expect(0x30, "BasicConstraints") {
                        let mut s = Der::new(seq.content);
                        if let Ok(first) = s.next() {
                            is_ca = first.tag == 0x01 && first.content.first() == Some(&0xFF);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    let (issuer_s, _) = parse_name(issuer.content)?;
    let (subject_s, cn) = parse_name(subject.content)?;
    let mut v = Der::new(validity.content);
    let nb = parse_time(&v.next()?)?;
    let na = parse_time(&v.next()?)?;
    let mut sa = Der::new(outer_sig.content);
    let sig_oid = oid_to_string(sa.expect(0x06, "signature OID")?.content);
    let (key_type, key_bits) = parse_spki(spki.content)?;
    let serial_bytes = match serial.content {
        [0, rest @ ..] if !rest.is_empty() => rest,
        s => s,
    };
    let digest = Sha256::digest(cert.raw);
    Ok(CertInfo {
        subject: subject_s,
        issuer: issuer_s,
        common_name: cn,
        sans,
        not_before: format_rfc3339(nb),
        not_after: format_rfc3339(na),
        not_before_unix: nb,
        not_after_unix: na,
        days_left: (na - now_unix()).div_euclid(86_400),
        serial: hex_colon(serial_bytes),
        signature_algorithm: sig_alg_name(&sig_oid),
        key_type,
        key_bits,
        sha256_fingerprint: hex_colon(digest.as_slice()),
        is_ca,
        self_issued: subject.content == issuer.content,
    })
}

/// Decode all `CERTIFICATE` blocks of a PEM text into DER.
pub fn pem_certificates(pem: &str) -> Vec<Vec<u8>> {
    use rustls::pki_types::CertificateDer;
    use rustls::pki_types::pem::PemObject;
    CertificateDer::pem_slice_iter(pem.as_bytes())
        .filter_map(|c| c.ok())
        .map(|c| c.to_vec())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oid_decoding() {
        assert_eq!(oid_to_string(&[0x55, 0x04, 0x03]), "2.5.4.3");
        assert_eq!(
            oid_to_string(&[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x0B]),
            "1.2.840.113549.1.1.11"
        );
    }

    #[test]
    fn wildcard_matching() {
        assert!(dns_match("*.example.com", "www.example.com"));
        assert!(!dns_match("*.example.com", "a.b.example.com"));
        assert!(!dns_match("*.example.com", "example.com"));
        assert!(!dns_match("*.com", "example.com"));
        assert!(dns_match("example.com", "example.com"));
    }

    #[test]
    fn garbage_rejected() {
        assert!(parse_certificate(&[]).is_err());
        assert!(parse_certificate(&[0x30, 0x82, 0xFF]).is_err());
        assert!(parse_certificate(&[0x30, 0x03, 0x02, 0x01, 0x00]).is_err());
        assert!(parse_certificate(&[0x30, 0x84, 0xFF, 0xFF, 0xFF, 0xFF]).is_err());
    }

    #[test]
    fn integer_bit_length() {
        assert_eq!(integer_bits(&[0x00, 0x80, 0x00]), 16);
        assert_eq!(integer_bits(&[0x01]), 1);
        assert_eq!(integer_bits(&[]), 0);
    }
}
