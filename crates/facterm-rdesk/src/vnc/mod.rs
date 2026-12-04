//! A VNC client: the RFB protocol (RFC 6143), versions 3.3, 3.7 and 3.8.
//!
//! Security: None and VNC Authentication. Encodings: ZRLE, Hextile,
//! CopyRect, RRE, Raw, plus the DesktopSize, ExtendedDesktopSize and
//! LastRect pseudo-encodings. The cursor is drawn by the server (the Cursor
//! pseudo-encoding is not requested).
//!
//! [`connect`] performs the handshake, then a background task keeps the
//! shared [`Framebuffer`] current, reports [`VncEvent`]s and sends the
//! [`VncInput`] the app gives it.

mod decode;
mod framebuffer;
pub mod proto;

use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::mpsc;

pub use framebuffer::{Framebuffer, MAX_DIMENSION, Rect};
pub use proto::{Version, security_type_name, vnc_auth_response};

use decode::{Decoder, ServerMsg};

/// Pointer button mask bits (RFB PointerEvent).
pub mod buttons {
    pub const LEFT: u8 = 1;
    pub const MIDDLE: u8 = 2;
    pub const RIGHT: u8 = 4;
    pub const WHEEL_UP: u8 = 8;
    pub const WHEEL_DOWN: u8 = 16;
    pub const WHEEL_LEFT: u8 = 32;
    pub const WHEEL_RIGHT: u8 = 64;
}

#[derive(Debug, Clone, Default)]
pub struct VncOptions {
    pub password: Option<String>,
    /// Unused by None / VNC Authentication; kept for the profile and for
    /// security types that take one (not implemented).
    pub username: String,
    /// ClientInit shared flag: let other viewers stay connected.
    pub shared: bool,
    /// Drop all keyboard, pointer and clipboard input.
    pub view_only: bool,
}

impl VncOptions {
    pub fn from_profile(
        profile: &facterm_core::profile::VncProfile,
        password: Option<String>,
    ) -> Self {
        Self {
            password,
            username: profile.username.clone(),
            shared: profile.shared,
            view_only: profile.view_only,
        }
    }
}

#[derive(Debug)]
pub enum VncError {
    Io(std::io::Error),
    Timeout,
    /// The peer did not send an RFB version string (the text is included).
    NotRfb(String),
    UnsupportedVersion(String),
    /// None of the offered security types is supported.
    UnsupportedSecurity {
        offered: Vec<u8>,
    },
    /// The server wants VNC Authentication and no password was given.
    PasswordRequired,
    /// VNC Authentication failed; the reason is sent by 3.8 servers.
    AuthFailed(Option<String>),
    /// The server refused the connection before authentication.
    Refused(String),
    Protocol(String),
}

impl std::fmt::Display for VncError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            VncError::Io(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                f.write_str("connection closed by the server")
            }
            VncError::Io(e) => write!(f, "{e}"),
            VncError::Timeout => f.write_str("timed out"),
            VncError::NotRfb(s) => write!(f, "not a VNC server (it said \"{s}\")"),
            VncError::UnsupportedVersion(v) => write!(f, "unsupported RFB version {v}"),
            VncError::UnsupportedSecurity { offered } => {
                let names: Vec<String> = offered.iter().map(|&t| security_type_name(t)).collect();
                write!(
                    f,
                    "the server offers no supported security type (offered: {}; supported: None, VNC Authentication)",
                    names.join(", ")
                )
            }
            VncError::PasswordRequired => f.write_str("the server requires a password"),
            VncError::AuthFailed(Some(r)) => write!(f, "authentication failed: {r}"),
            VncError::AuthFailed(None) => f.write_str("authentication failed"),
            VncError::Refused(r) => write!(f, "connection refused by the server: {r}"),
            VncError::Protocol(m) => write!(f, "protocol error: {m}"),
        }
    }
}

impl std::error::Error for VncError {}

impl From<std::io::Error> for VncError {
    fn from(e: std::io::Error) -> Self {
        VncError::Io(e)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VncEvent {
    Resized {
        width: u16,
        height: u16,
    },
    /// The framebuffer changed (coalesced: several updates may produce one).
    Updated,
    Bell,
    /// Text the server put on its clipboard.
    Clipboard(String),
    /// The session ended; `None` when the app closed it.
    Closed(Option<String>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VncInput {
    Key {
        keysym: u32,
        down: bool,
    },
    /// `buttons` is a [`buttons`] mask; a wheel step is a press and a
    /// release of WHEEL_UP / WHEEL_DOWN (see [`VncInput::wheel`]).
    Pointer {
        x: u16,
        y: u16,
        buttons: u8,
    },
    Clipboard(String),
    /// Ask for a full (non-incremental) refresh.
    RequestFull,
    Close,
}

impl VncInput {
    /// One wheel step at (x, y) with `held` buttons still pressed.
    pub fn wheel(x: u16, y: u16, held: u8, up: bool) -> [VncInput; 2] {
        let bit = if up {
            buttons::WHEEL_UP
        } else {
            buttons::WHEEL_DOWN
        };
        [
            VncInput::Pointer {
                x,
                y,
                buttons: held | bit,
            },
            VncInput::Pointer {
                x,
                y,
                buttons: held,
            },
        ]
    }
}

/// A connected session. Dropping it (and every [`VncSession::input`]
/// clone) closes the connection.
pub struct VncSession {
    pub framebuffer: Arc<Mutex<Framebuffer>>,
    pub events: mpsc::Receiver<VncEvent>,
    input: mpsc::UnboundedSender<VncInput>,
    name: String,
    version: Version,
    view_only: bool,
}

impl VncSession {
    /// Desktop name from ServerInit.
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn version(&self) -> Version {
        self.version
    }

    pub fn view_only(&self) -> bool {
        self.view_only
    }

    /// Queue input. Returns false once the session has ended.
    pub fn send(&self, input: VncInput) -> bool {
        self.input.send(input).is_ok()
    }

    /// A sender usable from other threads.
    pub fn input(&self) -> mpsc::UnboundedSender<VncInput> {
        self.input.clone()
    }

    pub fn close(&self) {
        let _ = self.input.send(VncInput::Close);
    }
}

/// Handshake on an established stream, then run the session in a task.
pub async fn connect<S>(stream: S, opts: VncOptions) -> Result<VncSession, VncError>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let (rd, mut wr) = tokio::io::split(stream);
    let mut rd = BufReader::with_capacity(64 * 1024, rd);
    let info = proto::handshake(&mut rd, &mut wr, &opts).await?;
    let framebuffer = Arc::new(Mutex::new(Framebuffer::new(info.width, info.height)?));
    let (event_tx, events) = mpsc::channel(64);
    let (input, input_rx) = mpsc::unbounded_channel();
    tokio::spawn(run(
        rd,
        wr,
        framebuffer.clone(),
        event_tx,
        input_rx,
        opts.view_only,
    ));
    Ok(VncSession {
        framebuffer,
        events,
        input,
        name: info.name,
        version: info.version,
        view_only: opts.view_only,
    })
}

/// TCP connect plus handshake, both within `timeout`.
pub async fn connect_tcp(
    host: &str,
    port: u16,
    opts: VncOptions,
    timeout: Duration,
) -> Result<VncSession, VncError> {
    tokio::time::timeout(timeout, async {
        let stream = tokio::net::TcpStream::connect((host, port)).await?;
        let _ = stream.set_nodelay(true);
        connect(stream, opts).await
    })
    .await
    .map_err(|_| VncError::Timeout)?
}

/// Bytes to send for one input, `None` when it is dropped.
fn encode_input(input: &VncInput, view_only: bool, fb: &Mutex<Framebuffer>) -> Option<Vec<u8>> {
    match input {
        VncInput::Key { .. } | VncInput::Pointer { .. } | VncInput::Clipboard(_) if view_only => {
            None
        }
        VncInput::Key { keysym, down } => Some(proto::key_event(*keysym, *down).to_vec()),
        VncInput::Pointer { x, y, buttons } => {
            let (w, h) = {
                let fb = fb.lock();
                (fb.width(), fb.height())
            };
            let x = (*x).min(w.saturating_sub(1));
            let y = (*y).min(h.saturating_sub(1));
            Some(proto::pointer_event(x, y, *buttons).to_vec())
        }
        VncInput::Clipboard(text) => Some(proto::client_cut_text(text)),
        VncInput::RequestFull => {
            let (w, h) = {
                let fb = fb.lock();
                (fb.width(), fb.height())
            };
            Some(proto::update_request(false, 0, 0, w, h).to_vec())
        }
        VncInput::Close => None,
    }
}

async fn read_loop<R: AsyncRead + Unpin>(
    mut rd: R,
    fb: Arc<Mutex<Framebuffer>>,
    events: mpsc::Sender<VncEvent>,
    out: mpsc::UnboundedSender<Vec<u8>>,
) -> Result<(), VncError> {
    let mut decoder = Decoder::default();
    loop {
        match decoder.next(&mut rd, &fb).await? {
            ServerMsg::Update { resized } => {
                let (w, h) = {
                    let fb = fb.lock();
                    (fb.width(), fb.height())
                };
                if resized {
                    let _ = events
                        .send(VncEvent::Resized {
                            width: w,
                            height: h,
                        })
                        .await;
                }
                // Coalesced: the framebuffer generation carries the detail.
                let _ = events.try_send(VncEvent::Updated);
                let _ = out.send(proto::update_request(true, 0, 0, w, h).to_vec());
            }
            ServerMsg::Bell => {
                let _ = events.send(VncEvent::Bell).await;
            }
            ServerMsg::CutText(text) => {
                let _ = events.send(VncEvent::Clipboard(text)).await;
            }
            ServerMsg::Ignored => {}
        }
    }
}

async fn run<R, W>(
    rd: R,
    mut wr: W,
    fb: Arc<Mutex<Framebuffer>>,
    events: mpsc::Sender<VncEvent>,
    mut input: mpsc::UnboundedReceiver<VncInput>,
    view_only: bool,
) where
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin,
{
    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<Vec<u8>>();
    let mut reader = tokio::spawn(read_loop(rd, fb.clone(), events.clone(), out_tx));
    let reason = loop {
        tokio::select! {
            res = &mut reader => {
                break match res {
                    Ok(Ok(())) => None,
                    Ok(Err(e)) => Some(e.to_string()),
                    Err(e) => Some(format!("VNC decoder stopped: {e}")),
                };
            }
            Some(bytes) = out_rx.recv() => {
                if let Err(e) = write(&mut wr, &bytes).await {
                    reader.abort();
                    break Some(e.to_string());
                }
            }
            msg = input.recv() => {
                let Some(msg) = msg.filter(|m| *m != VncInput::Close) else {
                    reader.abort();
                    break None;
                };
                if let Some(bytes) = encode_input(&msg, view_only, &fb)
                    && let Err(e) = write(&mut wr, &bytes).await
                {
                    reader.abort();
                    break Some(e.to_string());
                }
            }
        }
    };
    let _ = wr.shutdown().await;
    let _ = events.send(VncEvent::Closed(reason)).await;
}

async fn write<W: AsyncWrite + Unpin>(w: &mut W, bytes: &[u8]) -> std::io::Result<()> {
    w.write_all(bytes).await?;
    w.flush().await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn view_only_drops_input() {
        let fb = Mutex::new(Framebuffer::new(10, 10).unwrap());
        let key = VncInput::Key {
            keysym: 0x61,
            down: true,
        };
        assert!(encode_input(&key, true, &fb).is_none());
        assert!(encode_input(&VncInput::Clipboard("x".into()), true, &fb).is_none());
        assert!(encode_input(&VncInput::RequestFull, true, &fb).is_some());
        assert_eq!(
            encode_input(&key, false, &fb).unwrap(),
            vec![4, 1, 0, 0, 0, 0, 0, 0x61]
        );
        // Clamped to the desktop.
        let p = VncInput::Pointer {
            x: 500,
            y: 3,
            buttons: 1,
        };
        assert_eq!(
            encode_input(&p, false, &fb).unwrap(),
            vec![5, 1, 0, 9, 0, 3]
        );
    }
}
