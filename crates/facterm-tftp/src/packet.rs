//! TFTP packets and option values.

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Packet {
    Rrq {
        file: String,
        mode: String,
        opts: Vec<(String, String)>,
    },
    Wrq {
        file: String,
        mode: String,
        opts: Vec<(String, String)>,
    },
    Data {
        block: u16,
        data: Vec<u8>,
    },
    Ack {
        block: u16,
    },
    Error {
        code: u16,
        msg: String,
    },
    Oack {
        opts: Vec<(String, String)>,
    },
}

pub const ERR_NOT_DEFINED: u16 = 0;
pub const ERR_NOT_FOUND: u16 = 1;
pub const ERR_ACCESS: u16 = 2;
pub const ERR_DISK_FULL: u16 = 3;
pub const ERR_ILLEGAL: u16 = 4;
pub const ERR_EXISTS: u16 = 6;
pub const ERR_OPTIONS: u16 = 8;

fn push_str(v: &mut Vec<u8>, s: &str) {
    v.extend_from_slice(s.as_bytes());
    v.push(0);
}

pub fn encode(p: &Packet) -> Vec<u8> {
    let mut v = Vec::new();
    match p {
        Packet::Rrq { file, mode, opts } | Packet::Wrq { file, mode, opts } => {
            v.extend_from_slice(
                &(if matches!(p, Packet::Rrq { .. }) {
                    1u16
                } else {
                    2u16
                })
                .to_be_bytes(),
            );
            push_str(&mut v, file);
            push_str(&mut v, mode);
            for (k, val) in opts {
                push_str(&mut v, k);
                push_str(&mut v, val);
            }
        }
        Packet::Data { block, data } => {
            v.extend_from_slice(&3u16.to_be_bytes());
            v.extend_from_slice(&block.to_be_bytes());
            v.extend_from_slice(data);
        }
        Packet::Ack { block } => {
            v.extend_from_slice(&4u16.to_be_bytes());
            v.extend_from_slice(&block.to_be_bytes());
        }
        Packet::Error { code, msg } => {
            v.extend_from_slice(&5u16.to_be_bytes());
            v.extend_from_slice(&code.to_be_bytes());
            push_str(&mut v, msg);
        }
        Packet::Oack { opts } => {
            v.extend_from_slice(&6u16.to_be_bytes());
            for (k, val) in opts {
                push_str(&mut v, k);
                push_str(&mut v, val);
            }
        }
    }
    v
}

fn strings(b: &[u8]) -> Result<Vec<String>, String> {
    if b.is_empty() {
        return Ok(Vec::new());
    }
    if *b.last().unwrap_or(&1) != 0 {
        return Err("unterminated string".into());
    }
    b[..b.len() - 1]
        .split(|c| *c == 0)
        .map(|s| String::from_utf8(s.to_vec()).map_err(|_| "string is not UTF-8".to_string()))
        .collect()
}

fn pairs(v: &[String]) -> Result<Vec<(String, String)>, String> {
    if !v.len().is_multiple_of(2) {
        return Err("option without a value".into());
    }
    Ok(v.chunks(2)
        .map(|c| (c[0].to_lowercase(), c[1].clone()))
        .collect())
}

pub fn decode(b: &[u8]) -> Result<Packet, String> {
    if b.len() < 2 {
        return Err("packet too short".into());
    }
    let op = u16::from_be_bytes([b[0], b[1]]);
    let rest = &b[2..];
    let u16_at = |i: usize| -> Result<u16, String> {
        rest.get(i..i + 2)
            .map(|x| u16::from_be_bytes([x[0], x[1]]))
            .ok_or_else(|| "packet too short".to_string())
    };
    match op {
        1 | 2 => {
            let s = strings(rest)?;
            if s.len() < 2 {
                return Err("request without file name and mode".into());
            }
            let opts = pairs(&s[2..])?;
            let (file, mode) = (s[0].clone(), s[1].to_lowercase());
            Ok(if op == 1 {
                Packet::Rrq { file, mode, opts }
            } else {
                Packet::Wrq { file, mode, opts }
            })
        }
        3 => Ok(Packet::Data {
            block: u16_at(0)?,
            data: rest[2..].to_vec(),
        }),
        4 => Ok(Packet::Ack { block: u16_at(0)? }),
        5 => Ok(Packet::Error {
            code: u16_at(0)?,
            msg: strings(&rest[2..]).map(|v| v.join(" ")).unwrap_or_default(),
        }),
        6 => Ok(Packet::Oack {
            opts: pairs(&strings(rest)?)?,
        }),
        _ => Err(format!("unknown opcode {op}")),
    }
}

/// Negotiated transfer options.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Opts {
    pub blksize: usize,
    pub timeout_secs: u64,
    pub windowsize: usize,
    pub tsize: Option<u64>,
}

impl Default for Opts {
    fn default() -> Self {
        Opts {
            blksize: 512,
            timeout_secs: 3,
            windowsize: 1,
            tsize: None,
        }
    }
}

impl Opts {
    /// Accept the client's options, clamped to safe ranges. `file_size` is
    /// the size to report for `tsize` on reads. Returns the options and the
    /// OACK pairs (empty when the client asked for none we support).
    pub fn negotiate(
        req: &[(String, String)],
        file_size: Option<u64>,
    ) -> (Opts, Vec<(String, String)>) {
        let mut o = Opts::default();
        let mut ack = Vec::new();
        for (k, v) in req {
            let Ok(n) = v.trim().parse::<u64>() else {
                continue;
            };
            match k.as_str() {
                "blksize" => {
                    o.blksize = n.clamp(8, 65464) as usize;
                    ack.push((k.clone(), o.blksize.to_string()));
                }
                "timeout" => {
                    o.timeout_secs = n.clamp(1, 255);
                    ack.push((k.clone(), o.timeout_secs.to_string()));
                }
                "windowsize" => {
                    o.windowsize = n.clamp(1, 64) as usize;
                    ack.push((k.clone(), o.windowsize.to_string()));
                }
                "tsize" => {
                    let size = file_size.unwrap_or(n);
                    o.tsize = Some(size);
                    ack.push((k.clone(), size.to_string()));
                }
                _ => {}
            }
        }
        (o, ack)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kv(k: &str, v: &str) -> (String, String) {
        (k.into(), v.into())
    }

    #[test]
    fn codec_roundtrip_each_packet() {
        for p in [
            Packet::Rrq {
                file: "a/b.cfg".into(),
                mode: "octet".into(),
                opts: vec![kv("blksize", "1428")],
            },
            Packet::Wrq {
                file: "x".into(),
                mode: "netascii".into(),
                opts: vec![],
            },
            Packet::Data {
                block: 65535,
                data: vec![1, 2, 3],
            },
            Packet::Data {
                block: 7,
                data: vec![],
            },
            Packet::Ack { block: 0 },
            Packet::Error {
                code: 1,
                msg: "File not found".into(),
            },
            Packet::Oack {
                opts: vec![kv("tsize", "42"), kv("windowsize", "8")],
            },
        ] {
            assert_eq!(decode(&encode(&p)).unwrap(), p);
        }
    }

    #[test]
    fn decode_rejects_garbage() {
        assert!(decode(&[]).is_err());
        assert!(decode(&[0, 9]).is_err());
        assert!(decode(&[0, 1, b'f', 0]).is_err(), "no mode");
        assert!(decode(&[0, 1, b'f', 0, b'o']).is_err(), "unterminated");
        assert!(decode(&[0, 4, 1]).is_err(), "short ack");
        assert!(
            decode(&[0, 1, b'f', 0, b'o', 0, b'k', 0]).is_err(),
            "option without value"
        );
    }

    #[test]
    fn options_are_clamped_and_echoed() {
        let (o, ack) = Opts::negotiate(
            &[
                kv("blksize", "99999"),
                kv("timeout", "0"),
                kv("windowsize", "500"),
                kv("tsize", "0"),
                kv("bogus", "1"),
            ],
            Some(1234),
        );
        assert_eq!(
            (o.blksize, o.timeout_secs, o.windowsize, o.tsize),
            (65464, 1, 64, Some(1234))
        );
        assert_eq!(ack.len(), 4);
        assert!(ack.contains(&kv("tsize", "1234")));
        let (d, none) = Opts::negotiate(&[], None);
        assert_eq!((d, none.is_empty()), (Opts::default(), true));
    }
}
