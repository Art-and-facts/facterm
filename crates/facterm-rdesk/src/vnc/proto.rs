//! RFB wire format: handshake and client-to-server messages (RFC 6143).

use des::Des;
use des::cipher::{Array, BlockCipherEncrypt, KeyInit};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use super::{VncError, VncOptions};

pub const ENC_RAW: i32 = 0;
pub const ENC_COPYRECT: i32 = 1;
pub const ENC_RRE: i32 = 2;
pub const ENC_HEXTILE: i32 = 5;
pub const ENC_ZRLE: i32 = 16;
pub const ENC_DESKTOP_SIZE: i32 = -223;
pub const ENC_LAST_RECT: i32 = -224;
pub const ENC_EXTENDED_DESKTOP_SIZE: i32 = -308;

/// What we ask for, in order of preference.
pub const ENCODINGS: [i32; 8] = [
    ENC_ZRLE,
    ENC_HEXTILE,
    ENC_COPYRECT,
    ENC_RRE,
    ENC_RAW,
    ENC_DESKTOP_SIZE,
    ENC_EXTENDED_DESKTOP_SIZE,
    ENC_LAST_RECT,
];

/// Longest reason / desktop-name string accepted from the server.
const MAX_STRING: u32 = 64 * 1024;

/// Protocol version agreed with the server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Version {
    V3_3,
    V3_7,
    V3_8,
}

impl Version {
    fn wire(self) -> &'static [u8; 12] {
        match self {
            Version::V3_3 => b"RFB 003.003\n",
            Version::V3_7 => b"RFB 003.007\n",
            Version::V3_8 => b"RFB 003.008\n",
        }
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Version::V3_3 => "3.3",
            Version::V3_7 => "3.7",
            Version::V3_8 => "3.8",
        })
    }
}

/// Parse the 12-byte ProtocolVersion and pick the version we answer with.
/// 3.4/3.6 (UltraVNC) and 3.5 fall back to 3.3 as RFC 6143 §7.1.1 says;
/// Apple's "003.889" and anything newer use 3.8.
pub fn negotiate_version(msg: &[u8; 12]) -> Result<Version, VncError> {
    let text = String::from_utf8_lossy(msg);
    let bad = || VncError::NotRfb(text.trim_end().escape_debug().to_string());
    if &msg[..4] != b"RFB " || msg[7] != b'.' || msg[11] != b'\n' {
        return Err(bad());
    }
    let num = |s: &[u8]| -> Option<u32> {
        s.iter().try_fold(0u32, |acc, &b| {
            b.is_ascii_digit().then(|| acc * 10 + u32::from(b - b'0'))
        })
    };
    let (Some(major), Some(minor)) = (num(&msg[4..7]), num(&msg[8..11])) else {
        return Err(bad());
    };
    match (major, minor) {
        (3, 3..=6) => Ok(Version::V3_3),
        (3, 7) => Ok(Version::V3_7),
        (3, m) if m >= 8 => Ok(Version::V3_8),
        (m, _) if m > 3 => Ok(Version::V3_8),
        _ => Err(VncError::UnsupportedVersion(format!("{major}.{minor}"))),
    }
}

/// Human name of a security type number (IANA RFB registry).
pub fn security_type_name(t: u8) -> String {
    let name = match t {
        0 => "Invalid",
        1 => "None",
        2 => "VNC Authentication",
        5 => "RA2",
        6 => "RA2ne",
        16 => "Tight",
        17 => "Ultra",
        18 => "TLS",
        19 => "VeNCrypt",
        20 => "GTK-VNC SASL",
        21 => "MD5 hash",
        22 => "xvp",
        30 => "Apple Remote Desktop (Diffie-Hellman)",
        113 => "MS-Logon II",
        _ => return format!("type {t}"),
    };
    format!("{name} ({t})")
}

/// VNC Authentication (RFC 6143 §7.2.2): DES-encrypt the 16-byte challenge
/// with the password (first 8 bytes, zero-padded) as key, where each key
/// byte has its bits mirrored (the historical quirk every VNC server shares).
pub fn vnc_auth_response(password: &str, challenge: &[u8; 16]) -> [u8; 16] {
    let mut key = [0u8; 8];
    for (k, b) in key.iter_mut().zip(password.bytes()) {
        *k = b.reverse_bits();
    }
    let cipher = Des::new(&Array::from(key));
    let mut out = *challenge;
    for half in out.as_chunks_mut::<8>().0 {
        let mut block = Array::from(*half);
        cipher.encrypt_block(&mut block);
        half.copy_from_slice(&block);
    }
    key.fill(0);
    out
}

/// What ServerInit told us.
#[derive(Debug, Clone)]
pub struct ServerInfo {
    pub version: Version,
    pub width: u16,
    pub height: u16,
    pub name: String,
}

async fn read_string<R: AsyncRead + Unpin>(r: &mut R) -> Result<String, VncError> {
    let len = r.read_u32().await?;
    if len > MAX_STRING {
        return Err(VncError::Protocol(format!("server string of {len} bytes")));
    }
    let mut buf = vec![0u8; len as usize];
    r.read_exact(&mut buf).await?;
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

/// Version, security, ClientInit / ServerInit, then our SetPixelFormat,
/// SetEncodings and a first full FramebufferUpdateRequest.
pub async fn handshake<R, W>(
    r: &mut R,
    w: &mut W,
    opts: &VncOptions,
) -> Result<ServerInfo, VncError>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut ver = [0u8; 12];
    r.read_exact(&mut ver).await?;
    let version = negotiate_version(&ver)?;
    w.write_all(version.wire()).await?;
    w.flush().await?;

    // Security type.
    let chosen = if version == Version::V3_3 {
        match r.read_u32().await? {
            0 => return Err(VncError::Refused(read_string(r).await?)),
            1 => 1u8,
            2 => 2u8,
            t => {
                return Err(VncError::UnsupportedSecurity {
                    offered: vec![u8::try_from(t).unwrap_or(u8::MAX)],
                });
            }
        }
    } else {
        let n = r.read_u8().await?;
        if n == 0 {
            return Err(VncError::Refused(read_string(r).await?));
        }
        let mut offered = vec![0u8; usize::from(n)];
        r.read_exact(&mut offered).await?;
        let t = if offered.contains(&1) {
            1
        } else if offered.contains(&2) {
            2
        } else {
            return Err(VncError::UnsupportedSecurity { offered });
        };
        w.write_u8(t).await?;
        w.flush().await?;
        t
    };

    if chosen == 2 {
        let Some(password) = opts.password.as_deref() else {
            return Err(VncError::PasswordRequired);
        };
        let mut challenge = [0u8; 16];
        r.read_exact(&mut challenge).await?;
        w.write_all(&vnc_auth_response(password, &challenge))
            .await?;
        w.flush().await?;
    }

    // SecurityResult: always in 3.8; after VNC auth only in 3.3 / 3.7.
    if chosen == 2 || version == Version::V3_8 {
        match r.read_u32().await? {
            0 => {}
            status => {
                let reason = if version == Version::V3_8 {
                    Some(read_string(r).await?)
                } else {
                    None
                };
                return Err(if chosen == 2 {
                    VncError::AuthFailed(reason)
                } else {
                    VncError::Refused(reason.unwrap_or_else(|| format!("security status {status}")))
                });
            }
        }
    }

    // ClientInit.
    w.write_u8(u8::from(opts.shared)).await?;
    w.flush().await?;

    // ServerInit.
    let width = r.read_u16().await?;
    let height = r.read_u16().await?;
    let mut _server_format = [0u8; 16];
    r.read_exact(&mut _server_format).await?;
    let name = read_string(r).await?;
    super::framebuffer::check_size(width, height)?;

    w.write_all(&set_pixel_format()).await?;
    w.write_all(&set_encodings(&ENCODINGS)).await?;
    w.write_all(&update_request(false, 0, 0, width, height))
        .await?;
    w.flush().await?;

    Ok(ServerInfo {
        version,
        width,
        height,
        name,
    })
}

/// SetPixelFormat: 32 bpp, depth 24, little-endian true colour, 8 bits per
/// channel at shifts R 16, G 8, B 0, so each pixel arrives as `B G R x`.
pub fn set_pixel_format() -> [u8; 20] {
    [
        0, 0, 0, 0, // type, padding
        32, 24, 0, 1, // bpp, depth, big-endian, true-colour
        0, 255, 0, 255, 0, 255, // red/green/blue max
        16, 8, 0, // shifts
        0, 0, 0, // padding
    ]
}

pub fn set_encodings(encodings: &[i32]) -> Vec<u8> {
    let mut m = vec![2, 0];
    m.extend_from_slice(&(encodings.len() as u16).to_be_bytes());
    for e in encodings {
        m.extend_from_slice(&e.to_be_bytes());
    }
    m
}

pub fn update_request(incremental: bool, x: u16, y: u16, w: u16, h: u16) -> [u8; 10] {
    let mut m = [0u8; 10];
    m[0] = 3;
    m[1] = u8::from(incremental);
    m[2..4].copy_from_slice(&x.to_be_bytes());
    m[4..6].copy_from_slice(&y.to_be_bytes());
    m[6..8].copy_from_slice(&w.to_be_bytes());
    m[8..10].copy_from_slice(&h.to_be_bytes());
    m
}

pub fn key_event(keysym: u32, down: bool) -> [u8; 8] {
    let mut m = [0u8; 8];
    m[0] = 4;
    m[1] = u8::from(down);
    m[4..8].copy_from_slice(&keysym.to_be_bytes());
    m
}

pub fn pointer_event(x: u16, y: u16, buttons: u8) -> [u8; 6] {
    let mut m = [0u8; 6];
    m[0] = 5;
    m[1] = buttons;
    m[2..4].copy_from_slice(&x.to_be_bytes());
    m[4..6].copy_from_slice(&y.to_be_bytes());
    m
}

/// Longest clipboard text sent or accepted.
pub const MAX_CUT_TEXT: usize = 10 * 1024 * 1024;

/// ClientCutText. RFB text is Latin-1 with LF line ends: CRLF becomes LF and
/// characters outside Latin-1 become `?`.
pub fn client_cut_text(text: &str) -> Vec<u8> {
    let latin1: Vec<u8> = text
        .replace("\r\n", "\n")
        .chars()
        .map(|c| u8::try_from(u32::from(c)).unwrap_or(b'?'))
        .take(MAX_CUT_TEXT)
        .collect();
    let mut m = vec![6, 0, 0, 0];
    m.extend_from_slice(&(latin1.len() as u32).to_be_bytes());
    m.extend_from_slice(&latin1);
    m
}

pub fn latin1_to_string(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| char::from(b)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert_eq!(negotiate_version(b"RFB 003.003\n").unwrap(), Version::V3_3);
        assert_eq!(negotiate_version(b"RFB 003.005\n").unwrap(), Version::V3_3);
        assert_eq!(negotiate_version(b"RFB 003.007\n").unwrap(), Version::V3_7);
        assert_eq!(negotiate_version(b"RFB 003.008\n").unwrap(), Version::V3_8);
        assert_eq!(negotiate_version(b"RFB 003.889\n").unwrap(), Version::V3_8);
        assert_eq!(negotiate_version(b"RFB 004.001\n").unwrap(), Version::V3_8);
        assert!(matches!(
            negotiate_version(b"SSH-2.0-xxxx"),
            Err(VncError::NotRfb(_))
        ));
        assert!(matches!(
            negotiate_version(b"RFB 002.000\n"),
            Err(VncError::UnsupportedVersion(_))
        ));
    }

    #[test]
    fn cut_text_latin1() {
        let m = client_cut_text("é€\r\nx");
        assert_eq!(&m[..8], &[6, 0, 0, 0, 0, 0, 0, 4]);
        assert_eq!(&m[8..], &[0xe9, b'?', b'\n', b'x']);
        assert_eq!(latin1_to_string(&[0x63, 0x61, 0x66, 0xe9]), "café");
    }
}
