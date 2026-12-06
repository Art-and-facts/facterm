//! The server side of SOCKS4, SOCKS4a and SOCKS5 (no authentication, CONNECT
//! only) for dynamic port forwarding. Only the handshake lives here; the
//! caller opens the SSH channel and copies bytes.

use std::net::{Ipv4Addr, Ipv6Addr};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Version {
    V4,
    V5,
}

/// Where the client wants to go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub version: Version,
    pub host: String,
    pub port: u16,
}

const MAX_NAME: usize = 255;

async fn read_cstr<S: AsyncRead + Unpin>(s: &mut S) -> Result<String, String> {
    let mut out = Vec::new();
    loop {
        let b = s.read_u8().await.map_err(|e| e.to_string())?;
        if b == 0 {
            break;
        }
        if out.len() >= MAX_NAME {
            return Err("SOCKS4 field too long".into());
        }
        out.push(b);
    }
    String::from_utf8(out).map_err(|_| "SOCKS4 field is not text".into())
}

/// Reads the greeting and request. On a request facterm cannot serve, the
/// refusal is sent before the error is returned.
pub async fn accept<S: AsyncRead + AsyncWrite + Unpin>(s: &mut S) -> Result<Request, String> {
    let ver = s.read_u8().await.map_err(|e| e.to_string())?;
    match ver {
        4 => {
            let cmd = s.read_u8().await.map_err(|e| e.to_string())?;
            let port = s.read_u16().await.map_err(|e| e.to_string())?;
            let mut ip = [0u8; 4];
            s.read_exact(&mut ip).await.map_err(|e| e.to_string())?;
            let _user = read_cstr(s).await?;
            // SOCKS4a: 0.0.0.x with x != 0 means "a host name follows".
            let host = if ip[0] == 0 && ip[1] == 0 && ip[2] == 0 && ip[3] != 0 {
                read_cstr(s).await?
            } else {
                Ipv4Addr::from(ip).to_string()
            };
            if cmd != 1 {
                let _ = s.write_all(&[0, 0x5b, 0, 0, 0, 0, 0, 0]).await;
                return Err(format!(
                    "SOCKS4 command {cmd} is not supported (CONNECT only)"
                ));
            }
            Ok(Request {
                version: Version::V4,
                host,
                port,
            })
        }
        5 => {
            let n = s.read_u8().await.map_err(|e| e.to_string())? as usize;
            let mut methods = vec![0u8; n];
            s.read_exact(&mut methods)
                .await
                .map_err(|e| e.to_string())?;
            if !methods.contains(&0) {
                let _ = s.write_all(&[5, 0xff]).await;
                return Err("the SOCKS5 client requires authentication".into());
            }
            s.write_all(&[5, 0]).await.map_err(|e| e.to_string())?;
            let mut head = [0u8; 4];
            s.read_exact(&mut head).await.map_err(|e| e.to_string())?;
            if head[0] != 5 {
                return Err("bad SOCKS5 request".into());
            }
            let host = match head[3] {
                1 => {
                    let mut ip = [0u8; 4];
                    s.read_exact(&mut ip).await.map_err(|e| e.to_string())?;
                    Ipv4Addr::from(ip).to_string()
                }
                3 => {
                    let len = s.read_u8().await.map_err(|e| e.to_string())? as usize;
                    let mut name = vec![0u8; len];
                    s.read_exact(&mut name).await.map_err(|e| e.to_string())?;
                    String::from_utf8(name).map_err(|_| "SOCKS5 host name is not text")?
                }
                4 => {
                    let mut ip = [0u8; 16];
                    s.read_exact(&mut ip).await.map_err(|e| e.to_string())?;
                    Ipv6Addr::from(ip).to_string()
                }
                t => {
                    let _ = s.write_all(&reply5(8)).await;
                    return Err(format!("SOCKS5 address type {t} is not supported"));
                }
            };
            let port = s.read_u16().await.map_err(|e| e.to_string())?;
            if head[1] != 1 {
                let _ = s.write_all(&reply5(7)).await;
                return Err(format!(
                    "SOCKS5 command {} is not supported (CONNECT only)",
                    head[1]
                ));
            }
            Ok(Request {
                version: Version::V5,
                host,
                port,
            })
        }
        v => Err(format!("not a SOCKS client (version byte {v})")),
    }
}

fn reply5(code: u8) -> [u8; 10] {
    [5, code, 0, 1, 0, 0, 0, 0, 0, 0]
}

/// Tells the client whether the connection was made.
pub async fn answer<S: AsyncWrite + Unpin>(s: &mut S, v: Version, ok: bool) -> std::io::Result<()> {
    match v {
        Version::V4 => {
            let code = if ok { 0x5a } else { 0x5b };
            s.write_all(&[0, code, 0, 0, 0, 0, 0, 0]).await
        }
        // 5 = "connection refused", the closest to "the SSH server could not open it".
        Version::V5 => s.write_all(&reply5(if ok { 0 } else { 5 })).await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn run(input: &[u8]) -> (Result<Request, String>, Vec<u8>) {
        let (mut a, mut b) = tokio::io::duplex(1024);
        b.write_all(input).await.unwrap();
        // End of input: a truncated request must fail, not wait.
        b.shutdown().await.unwrap();
        let r = accept(&mut a).await;
        drop(a);
        let mut out = Vec::new();
        let _ = b.read_to_end(&mut out).await;
        (r, out)
    }

    #[tokio::test]
    async fn socks5_domain_connect() {
        let mut m = vec![5, 1, 0, 5, 1, 0, 3, 11];
        m.extend_from_slice(b"example.com");
        m.extend_from_slice(&443u16.to_be_bytes());
        let (r, out) = run(&m).await;
        assert_eq!(
            r.unwrap(),
            Request {
                version: Version::V5,
                host: "example.com".into(),
                port: 443
            }
        );
        assert_eq!(out, vec![5, 0]);
    }

    #[tokio::test]
    async fn socks5_ipv6_and_ipv4() {
        let mut m = vec![5, 1, 0, 5, 1, 0, 4];
        m.extend_from_slice(&"2001:db8::1".parse::<Ipv6Addr>().unwrap().octets());
        m.extend_from_slice(&22u16.to_be_bytes());
        assert_eq!(run(&m).await.0.unwrap().host, "2001:db8::1");
        let m = [5, 1, 0, 5, 1, 0, 1, 192, 0, 2, 7, 0, 80];
        let r = run(&m).await.0.unwrap();
        assert_eq!((r.host.as_str(), r.port), ("192.0.2.7", 80));
    }

    #[tokio::test]
    async fn socks5_auth_only_client_is_refused() {
        let (r, out) = run(&[5, 1, 2]).await;
        assert!(r.is_err());
        assert_eq!(out, vec![5, 0xff]);
    }

    #[tokio::test]
    async fn socks5_bind_is_refused() {
        let m = [5, 1, 0, 5, 2, 0, 1, 1, 2, 3, 4, 0, 80];
        let (r, out) = run(&m).await;
        assert!(r.unwrap_err().contains("CONNECT only"));
        assert_eq!(&out[2..4], &[5, 7]);
    }

    #[tokio::test]
    async fn socks4_and_4a() {
        let mut m = vec![4, 1, 0, 22, 198, 51, 100, 9];
        m.extend_from_slice(b"user\0");
        let r = run(&m).await.0.unwrap();
        assert_eq!(
            (r.version, r.host.as_str(), r.port),
            (Version::V4, "198.51.100.9", 22)
        );
        let mut m = vec![4, 1, 1, 187, 0, 0, 0, 1, 0];
        m.extend_from_slice(b"host.example\0");
        let r = run(&m).await.0.unwrap();
        assert_eq!((r.host.as_str(), r.port), ("host.example", 443));
    }

    #[tokio::test]
    async fn garbage_and_truncation_are_errors() {
        assert!(run(&[0x47, 0x45, 0x54]).await.0.is_err());
        assert!(run(&[5, 1]).await.0.is_err());
        let mut long = vec![4, 1, 0, 22, 0, 0, 0, 1, 0];
        long.extend(std::iter::repeat_n(b'a', 400));
        assert!(run(&long).await.0.is_err());
    }

    #[tokio::test]
    async fn answers() {
        let (mut a, mut b) = tokio::io::duplex(64);
        answer(&mut a, Version::V5, true).await.unwrap();
        answer(&mut a, Version::V4, false).await.unwrap();
        drop(a);
        let mut out = Vec::new();
        b.read_to_end(&mut out).await.unwrap();
        assert_eq!(
            out,
            vec![5, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0x5b, 0, 0, 0, 0, 0, 0]
        );
    }
}
