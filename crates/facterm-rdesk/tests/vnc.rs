//! The VNC client against a scripted RFB server over an in-memory duplex.

use std::time::Duration;

use facterm_rdesk::vnc::{
    self, VncError, VncEvent, VncInput, VncOptions, VncSession, proto::ENCODINGS,
};
use flate2::{Compress, Compression, FlushCompress};
use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream, duplex};

const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const WHITE: [u8; 4] = [255, 255, 255, 255];
const BLACK: [u8; 4] = [0, 0, 0, 255];

/// Wire pixel (32 bpp little-endian, R<<16 | G<<8 | B): B G R x.
fn px(c: [u8; 4]) -> [u8; 4] {
    [c[2], c[1], c[0], 0]
}

/// ZRLE CPIXEL: the three low bytes, B G R.
fn cpx(c: [u8; 4]) -> [u8; 3] {
    [c[2], c[1], c[0]]
}

fn opts() -> VncOptions {
    VncOptions {
        shared: true,
        ..VncOptions::default()
    }
}

async fn read_n(s: &mut DuplexStream, n: usize) -> Vec<u8> {
    let mut b = vec![0u8; n];
    tokio::time::timeout(Duration::from_secs(5), s.read_exact(&mut b))
        .await
        .expect("server read timed out")
        .expect("server read");
    b
}

fn server_init(w: u16, h: u16, name: &str) -> Vec<u8> {
    let mut m = Vec::new();
    m.extend_from_slice(&w.to_be_bytes());
    m.extend_from_slice(&h.to_be_bytes());
    // The server's own format (16 bpp here: the client must override it).
    m.extend_from_slice(&[16, 16, 0, 1, 0, 31, 0, 63, 0, 31, 11, 5, 0, 0, 0, 0]);
    m.extend_from_slice(&(name.len() as u32).to_be_bytes());
    m.extend_from_slice(name.as_bytes());
    m
}

/// After ServerInit: SetPixelFormat, SetEncodings, full FramebufferUpdateRequest.
async fn expect_client_setup(s: &mut DuplexStream, w: u16, h: u16) {
    let pf = read_n(s, 20).await;
    assert_eq!(
        pf,
        [
            0, 0, 0, 0, 32, 24, 0, 1, 0, 255, 0, 255, 0, 255, 16, 8, 0, 0, 0, 0
        ]
    );
    let enc = read_n(s, 4 + 4 * ENCODINGS.len()).await;
    assert_eq!(&enc[..4], &[2, 0, 0, ENCODINGS.len() as u8]);
    let got: Vec<i32> = enc[4..]
        .chunks(4)
        .map(|c| i32::from_be_bytes([c[0], c[1], c[2], c[3]]))
        .collect();
    assert_eq!(got, [16, 5, 1, 2, 0, -223, -308, -224]);
    let req = read_n(s, 10).await;
    let mut want = vec![3, 0, 0, 0, 0, 0];
    want.extend_from_slice(&w.to_be_bytes());
    want.extend_from_slice(&h.to_be_bytes());
    assert_eq!(req, want);
}

/// Server side of a 3.8 / None handshake.
async fn serve_38_none(s: &mut DuplexStream, w: u16, h: u16) {
    s.write_all(b"RFB 003.008\n").await.unwrap();
    assert_eq!(read_n(s, 12).await, b"RFB 003.008\n");
    s.write_all(&[1, 1]).await.unwrap();
    assert_eq!(read_n(s, 1).await, [1]);
    s.write_all(&0u32.to_be_bytes()).await.unwrap();
    assert_eq!(read_n(s, 1).await, [1], "shared flag");
    s.write_all(&server_init(w, h, "test")).await.unwrap();
    expect_client_setup(s, w, h).await;
}

async fn connected(w: u16, h: u16, o: VncOptions) -> (VncSession, DuplexStream) {
    let (client, mut server) = duplex(1 << 20);
    let srv = tokio::spawn(async move {
        serve_38_none(&mut server, w, h).await;
        server
    });
    let session = vnc::connect(client, o).await.expect("connect");
    (session, srv.await.unwrap())
}

async fn next_event(s: &mut VncSession) -> VncEvent {
    tokio::time::timeout(Duration::from_secs(5), s.events.recv())
        .await
        .expect("event timed out")
        .expect("event channel closed")
}

/// Skip Updated events until something else arrives.
async fn next_non_update(s: &mut VncSession) -> VncEvent {
    loop {
        match next_event(s).await {
            VncEvent::Updated => continue,
            e => return e,
        }
    }
}

async fn closed_reason(s: &mut VncSession) -> String {
    match next_non_update(s).await {
        VncEvent::Closed(Some(r)) => r,
        e => panic!("expected Closed(Some), got {e:?}"),
    }
}

fn rect_header(x: u16, y: u16, w: u16, h: u16, enc: i32) -> Vec<u8> {
    let mut m = Vec::new();
    for v in [x, y, w, h] {
        m.extend_from_slice(&v.to_be_bytes());
    }
    m.extend_from_slice(&enc.to_be_bytes());
    m
}

fn update_header(n: u16) -> Vec<u8> {
    let mut m = vec![0, 0];
    m.extend_from_slice(&n.to_be_bytes());
    m
}

async fn expect_incremental_request(s: &mut DuplexStream) {
    let r = read_n(s, 10).await;
    assert_eq!(&r[..2], &[3, 1], "incremental FramebufferUpdateRequest");
}

#[tokio::test]
async fn handshake_38_none() {
    let (session, _server) = connected(16, 8, opts()).await;
    assert_eq!(session.name(), "test");
    assert_eq!(session.version(), vnc::Version::V3_8);
    let fb = session.framebuffer.lock();
    assert_eq!((fb.width(), fb.height()), (16, 8));
    assert_eq!(fb.pixels().len(), 16 * 8 * 4);
    assert_eq!(fb.pixel(0, 0), Some(BLACK));
}

/// VNC Authentication with password "password" and challenge 00 01 .. 0f.
///
/// Expected value computed outside this crate, following libvncserver's
/// `rfbEncryptBytes` (vncauth.c): key = the password's first 8 bytes with
/// each byte bit-reversed ("password" -> 0e 86 ce ce ee f6 4e 26), then
/// plain DES-ECB over the two 8-byte halves. Checked with both
/// `openssl enc -des-ecb -K 0e86ceceeef64e26 -nopad -provider legacy` and
/// Python `cryptography` (TripleDES with K1=K2=K3, which is single DES).
const PASSWORD_RESPONSE: [u8; 16] = [
    0xb8, 0x66, 0x92, 0x41, 0x25, 0xc8, 0xee, 0xbb, 0x9d, 0xeb, 0xc1, 0xdb, 0x61, 0xc5, 0x38, 0xe2,
];

#[test]
fn des_known_vector() {
    let challenge: [u8; 16] = std::array::from_fn(|i| i as u8);
    assert_eq!(
        vnc::vnc_auth_response("password", &challenge),
        PASSWORD_RESPONSE
    );
    // Only the first 8 bytes of the password count.
    assert_eq!(
        vnc::vnc_auth_response("passwordEXTRA", &challenge),
        PASSWORD_RESPONSE
    );
}

#[tokio::test]
async fn handshake_33_vnc_auth() {
    let (client, mut s) = duplex(1 << 16);
    let srv = tokio::spawn(async move {
        s.write_all(b"RFB 003.003\n").await.unwrap();
        assert_eq!(read_n(&mut s, 12).await, b"RFB 003.003\n");
        s.write_all(&2u32.to_be_bytes()).await.unwrap();
        let challenge: Vec<u8> = (0u8..16).collect();
        s.write_all(&challenge).await.unwrap();
        assert_eq!(read_n(&mut s, 16).await, PASSWORD_RESPONSE);
        s.write_all(&0u32.to_be_bytes()).await.unwrap();
        assert_eq!(read_n(&mut s, 1).await, [0], "not shared");
        s.write_all(&server_init(8, 8, "old")).await.unwrap();
        expect_client_setup(&mut s, 8, 8).await;
        s
    });
    let o = VncOptions {
        password: Some("password".into()),
        shared: false,
        ..VncOptions::default()
    };
    let session = vnc::connect(client, o).await.expect("connect");
    assert_eq!(session.version(), vnc::Version::V3_3);
    assert_eq!(session.name(), "old");
    srv.await.unwrap();
}

#[tokio::test]
async fn apple_3889_is_38() {
    let (client, mut s) = duplex(1 << 16);
    let srv = tokio::spawn(async move {
        s.write_all(b"RFB 003.889\n").await.unwrap();
        assert_eq!(read_n(&mut s, 12).await, b"RFB 003.008\n");
        s.write_all(&[2, 30, 1]).await.unwrap();
        assert_eq!(read_n(&mut s, 1).await, [1], "None chosen over ARD");
        s.write_all(&0u32.to_be_bytes()).await.unwrap();
        read_n(&mut s, 1).await;
        s.write_all(&server_init(4, 4, "mac")).await.unwrap();
        expect_client_setup(&mut s, 4, 4).await;
        s
    });
    let session = vnc::connect(client, opts()).await.expect("connect");
    assert_eq!(session.version(), vnc::Version::V3_8);
    srv.await.unwrap();
}

#[tokio::test]
async fn auth_failure_with_reason() {
    let (client, mut s) = duplex(1 << 16);
    tokio::spawn(async move {
        s.write_all(b"RFB 003.008\n").await.unwrap();
        read_n(&mut s, 12).await;
        s.write_all(&[1, 2]).await.unwrap();
        assert_eq!(read_n(&mut s, 1).await, [2]);
        s.write_all(&[7u8; 16]).await.unwrap();
        read_n(&mut s, 16).await;
        let reason = b"Authentication failed: bad password";
        s.write_all(&1u32.to_be_bytes()).await.unwrap();
        s.write_all(&(reason.len() as u32).to_be_bytes())
            .await
            .unwrap();
        s.write_all(reason).await.unwrap();
        s
    });
    let o = VncOptions {
        password: Some("wrong".into()),
        ..VncOptions::default()
    };
    match vnc::connect(client, o).await {
        Err(VncError::AuthFailed(Some(r))) => {
            assert_eq!(r, "Authentication failed: bad password")
        }
        Err(e) => panic!("unexpected error {e}"),
        Ok(_) => panic!("connected"),
    }
}

#[tokio::test]
async fn password_required() {
    let (client, mut s) = duplex(1 << 16);
    tokio::spawn(async move {
        s.write_all(b"RFB 003.007\n").await.unwrap();
        read_n(&mut s, 12).await;
        s.write_all(&[1, 2]).await.unwrap();
        read_n(&mut s, 1).await;
        s.write_all(&[0u8; 16]).await.unwrap();
        s
    });
    let err = vnc::connect(client, opts()).await.err().expect("error");
    assert!(matches!(err, VncError::PasswordRequired), "{err}");
}

#[tokio::test]
async fn unsupported_security_lists_offered() {
    let (client, mut s) = duplex(1 << 16);
    tokio::spawn(async move {
        s.write_all(b"RFB 003.008\n").await.unwrap();
        read_n(&mut s, 12).await;
        s.write_all(&[3, 30, 18, 19]).await.unwrap();
        s
    });
    let err = vnc::connect(client, opts()).await.err().expect("error");
    let msg = err.to_string();
    assert!(matches!(&err, VncError::UnsupportedSecurity { offered } if offered == &[30, 18, 19]));
    for want in ["Apple Remote Desktop", "TLS (18)", "VeNCrypt (19)", "(30)"] {
        assert!(msg.contains(want), "{msg}");
    }
}

#[tokio::test]
async fn refused_before_auth() {
    let (client, mut s) = duplex(1 << 16);
    tokio::spawn(async move {
        s.write_all(b"RFB 003.008\n").await.unwrap();
        read_n(&mut s, 12).await;
        let reason = b"Too many connections";
        s.write_all(&[0]).await.unwrap();
        s.write_all(&(reason.len() as u32).to_be_bytes())
            .await
            .unwrap();
        s.write_all(reason).await.unwrap();
        s
    });
    let err = vnc::connect(client, opts()).await.err().expect("error");
    assert!(err.to_string().contains("Too many connections"), "{err}");
}

#[tokio::test]
async fn not_rfb_and_absurd_size() {
    let (client, mut s) = duplex(1 << 16);
    tokio::spawn(async move {
        s.write_all(b"SSH-2.0-Open").await.unwrap();
        s
    });
    let err = vnc::connect(client, opts()).await.err().expect("error");
    assert!(matches!(err, VncError::NotRfb(_)), "{err}");

    let (client, mut s) = duplex(1 << 16);
    tokio::spawn(async move {
        s.write_all(b"RFB 003.008\n").await.unwrap();
        read_n(&mut s, 12).await;
        s.write_all(&[1, 1]).await.unwrap();
        read_n(&mut s, 1).await;
        s.write_all(&0u32.to_be_bytes()).await.unwrap();
        read_n(&mut s, 1).await;
        s.write_all(&server_init(20000, 20000, "big"))
            .await
            .unwrap();
        s
    });
    let err = vnc::connect(client, opts()).await.err().expect("error");
    assert!(err.to_string().contains("20000x20000"), "{err}");
}

/// Compress one ZRLE rectangle's tile data on the connection's stream.
fn zrle_rect(z: &mut Compress, x: u16, y: u16, w: u16, h: u16, tiles: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(tiles.len() + 1024);
    z.compress_vec(tiles, &mut out, FlushCompress::Sync)
        .unwrap();
    let mut m = rect_header(x, y, w, h, 16);
    m.extend_from_slice(&(out.len() as u32).to_be_bytes());
    m.extend_from_slice(&out);
    m
}

#[tokio::test]
async fn all_encodings_exact_pixels() {
    let (mut session, mut s) = connected(16, 8, opts()).await;

    // --- update 1: Raw, CopyRect, RRE, Hextile x2, ZRLE (palette) ---
    let mut m = update_header(6);
    // Raw 2x2 at (0,0): red green / blue white.
    m.extend(rect_header(0, 0, 2, 2, 0));
    for c in [RED, GREEN, BLUE, WHITE] {
        m.extend(px(c));
    }
    // CopyRect 2x2 at (2,0) from (0,0).
    m.extend(rect_header(2, 0, 2, 2, 1));
    m.extend([0, 0, 0, 0]);
    // RRE 4x4 at (4,0): blue background, red 2x2 at (1,1).
    m.extend(rect_header(4, 0, 4, 4, 2));
    m.extend(1u32.to_be_bytes());
    m.extend(px(BLUE));
    m.extend(px(RED));
    for v in [1u16, 1, 2, 2] {
        m.extend(v.to_be_bytes());
    }
    // Hextile 4x4 at (8,0): bg green, fg white, one 2x1 subrect at (0,0)
    // and one coloured... (fg only here).
    m.extend(rect_header(8, 0, 4, 4, 5));
    m.push(2 | 4 | 8);
    m.extend(px(GREEN));
    m.extend(px(WHITE));
    m.push(1);
    m.push(0x00); // x 0, y 0
    m.push(0x10); // w 2, h 1
    // Hextile 2x2 at (12,0), a raw tile: red blue / green white.
    m.extend(rect_header(12, 0, 2, 2, 5));
    m.push(1);
    for c in [RED, BLUE, GREEN, WHITE] {
        m.extend(px(c));
    }
    // ZRLE 4x4 at (0,4): 2-colour packed palette [red, blue], rows 1010.
    let mut z = Compress::new(Compression::default(), true);
    let mut tile = vec![2u8];
    tile.extend(cpx(RED));
    tile.extend(cpx(BLUE));
    tile.extend([0b1010_0000; 4]);
    m.extend(zrle_rect(&mut z, 0, 4, 4, 4, &tile));
    s.write_all(&m).await.unwrap();
    assert_eq!(next_event(&mut session).await, VncEvent::Updated);
    expect_incremental_request(&mut s).await;

    {
        let fb = session.framebuffer.lock();
        let p = |x, y| fb.pixel(x, y).unwrap();
        // Raw
        assert_eq!(
            [p(0, 0), p(1, 0), p(0, 1), p(1, 1)],
            [RED, GREEN, BLUE, WHITE]
        );
        // CopyRect
        assert_eq!(
            [p(2, 0), p(3, 0), p(2, 1), p(3, 1)],
            [RED, GREEN, BLUE, WHITE]
        );
        // RRE
        assert_eq!(p(4, 0), BLUE);
        assert_eq!(p(5, 1), RED);
        assert_eq!(p(6, 2), RED);
        assert_eq!(p(7, 3), BLUE);
        assert_eq!(p(4, 3), BLUE);
        // Hextile
        assert_eq!([p(8, 0), p(9, 0), p(10, 0)], [WHITE, WHITE, GREEN]);
        assert_eq!(p(8, 1), GREEN);
        assert_eq!(p(11, 3), GREEN);
        assert_eq!(
            [p(12, 0), p(13, 0), p(12, 1), p(13, 1)],
            [RED, BLUE, GREEN, WHITE]
        );
        // ZRLE palette
        for y in 4..8 {
            assert_eq!([p(0, y), p(1, y), p(2, y), p(3, y)], [BLUE, RED, BLUE, RED]);
        }
        // Untouched
        assert_eq!(p(15, 7), BLACK);
        assert_eq!(p(14, 0), BLACK);
    }

    // --- update 2: three more ZRLE rectangles on the same zlib stream ---
    let mut m = update_header(4);
    // Solid green 2x2 at (4,4).
    m.extend(zrle_rect(&mut z, 4, 4, 2, 2, &[1, 0, 255, 0]));
    // Plain RLE 2x2 at (6,4): white x3, red x1.
    let mut t = vec![128];
    t.extend(cpx(WHITE));
    t.push(2);
    t.extend(cpx(RED));
    t.push(0);
    m.extend(zrle_rect(&mut z, 6, 4, 2, 2, &t));
    // Palette RLE 2x2 at (8,4): palette [red, green]; run of red x3, green x1.
    let mut t = vec![130];
    t.extend(cpx(RED));
    t.extend(cpx(GREEN));
    t.extend([0x80, 2, 0x01]);
    m.extend(zrle_rect(&mut z, 8, 4, 2, 2, &t));
    // Raw ZRLE tile 1x2 at (10,4): blue, white.
    let mut t = vec![0];
    t.extend(cpx(BLUE));
    t.extend(cpx(WHITE));
    m.extend(zrle_rect(&mut z, 10, 4, 1, 2, &t));
    s.write_all(&m).await.unwrap();
    assert_eq!(next_event(&mut session).await, VncEvent::Updated);
    expect_incremental_request(&mut s).await;

    let mut fb = session.framebuffer.lock();
    let p = |x, y| fb.pixel(x, y).unwrap();
    assert_eq!([p(4, 4), p(5, 4), p(4, 5), p(5, 5)], [GREEN; 4]);
    assert_eq!(
        [p(6, 4), p(7, 4), p(6, 5), p(7, 5)],
        [WHITE, WHITE, WHITE, RED]
    );
    assert_eq!([p(8, 4), p(9, 4), p(8, 5), p(9, 5)], [RED, RED, RED, GREEN]);
    assert_eq!([p(10, 4), p(10, 5)], [BLUE, WHITE]);
    assert!(fb.generation() >= 3);
    assert!(!fb.take_dirty().is_empty());
    assert!(fb.take_dirty().is_empty());
}

#[tokio::test]
async fn resize_cut_text_bell() {
    let (mut session, mut s) = connected(16, 8, opts()).await;
    let mut m = update_header(1);
    m.extend(rect_header(0, 0, 32, 16, -223));
    s.write_all(&m).await.unwrap();
    assert_eq!(
        next_non_update(&mut session).await,
        VncEvent::Resized {
            width: 32,
            height: 16
        }
    );
    let r = read_n(&mut s, 10).await;
    assert_eq!(r, [3, 1, 0, 0, 0, 0, 0, 32, 0, 16]);
    assert_eq!(session.framebuffer.lock().pixels().len(), 32 * 16 * 4);

    // ExtendedDesktopSize: one screen.
    let mut m = update_header(1);
    m.extend(rect_header(0, 0, 20, 10, -308));
    m.extend([1, 0, 0, 0]);
    m.extend([0u8; 16]);
    s.write_all(&m).await.unwrap();
    assert_eq!(
        next_non_update(&mut session).await,
        VncEvent::Resized {
            width: 20,
            height: 10
        }
    );
    read_n(&mut s, 10).await;

    // ServerCutText "café" in Latin-1, then Bell, then a colour map.
    let mut m = vec![3, 0, 0, 0, 0, 0, 0, 4, b'c', b'a', b'f', 0xe9];
    m.push(2);
    m.extend([1, 0, 0, 0, 0, 1]);
    m.extend([0u8; 6]);
    s.write_all(&m).await.unwrap();
    assert_eq!(
        next_non_update(&mut session).await,
        VncEvent::Clipboard("café".into())
    );
    assert_eq!(next_non_update(&mut session).await, VncEvent::Bell);

    // Server goes away.
    drop(s);
    let reason = closed_reason(&mut session).await;
    assert!(reason.contains("closed"), "{reason}");
}

#[tokio::test]
async fn hostile_oversized_rectangle() {
    let (mut session, mut s) = connected(16, 8, opts()).await;
    let mut m = update_header(1);
    m.extend(rect_header(10, 0, 100, 4, 0));
    s.write_all(&m).await.unwrap();
    let reason = closed_reason(&mut session).await;
    assert!(reason.contains("exceeds"), "{reason}");
}

#[tokio::test]
async fn hostile_copyrect_source() {
    let (mut session, mut s) = connected(16, 8, opts()).await;
    let mut m = update_header(1);
    m.extend(rect_header(0, 0, 4, 4, 1));
    m.extend(65000u16.to_be_bytes());
    m.extend(0u16.to_be_bytes());
    s.write_all(&m).await.unwrap();
    let reason = closed_reason(&mut session).await;
    assert!(reason.contains("exceeds"), "{reason}");
}

#[tokio::test]
async fn hostile_subrects() {
    // RRE sub-rectangle outside its rectangle.
    let (mut session, mut s) = connected(16, 8, opts()).await;
    let mut m = update_header(1);
    m.extend(rect_header(0, 0, 4, 4, 2));
    m.extend(1u32.to_be_bytes());
    m.extend(px(BLUE));
    m.extend(px(RED));
    for v in [3u16, 3, 60000, 2] {
        m.extend(v.to_be_bytes());
    }
    s.write_all(&m).await.unwrap();
    let reason = closed_reason(&mut session).await;
    assert!(reason.contains("sub-rectangle"), "{reason}");

    // Hextile subrect past the edge of a 4x4 tile.
    let (mut session, mut s) = connected(16, 8, opts()).await;
    let mut m = update_header(1);
    m.extend(rect_header(0, 0, 4, 4, 5));
    m.extend([2 | 8]);
    m.extend(px(GREEN));
    m.extend([1, 0x33, 0xff]);
    s.write_all(&m).await.unwrap();
    let reason = closed_reason(&mut session).await;
    assert!(reason.contains("Hextile"), "{reason}");
}

#[tokio::test]
async fn hostile_zrle() {
    // Not zlib at all.
    let (mut session, mut s) = connected(16, 8, opts()).await;
    let mut m = update_header(1);
    m.extend(rect_header(0, 0, 4, 4, 16));
    m.extend(8u32.to_be_bytes());
    m.extend([0xde, 0xad, 0xbe, 0xef, 1, 2, 3, 4]);
    s.write_all(&m).await.unwrap();
    let reason = closed_reason(&mut session).await;
    assert!(reason.contains("ZRLE"), "{reason}");

    // Valid zlib, run longer than the tile.
    let (mut session, mut s) = connected(16, 8, opts()).await;
    let mut z = Compress::new(Compression::default(), true);
    let mut t = vec![128];
    t.extend(cpx(RED));
    t.push(200);
    let mut m = update_header(1);
    m.extend(zrle_rect(&mut z, 0, 0, 2, 2, &t));
    s.write_all(&m).await.unwrap();
    let reason = closed_reason(&mut session).await;
    assert!(reason.contains("run past"), "{reason}");

    // Compressed length beyond the limit.
    let (mut session, mut s) = connected(16, 8, opts()).await;
    let mut m = update_header(1);
    m.extend(rect_header(0, 0, 4, 4, 16));
    m.extend(u32::MAX.to_be_bytes());
    s.write_all(&m).await.unwrap();
    let reason = closed_reason(&mut session).await;
    assert!(reason.contains("ZRLE"), "{reason}");
}

#[tokio::test]
async fn hostile_unknown_message_and_encoding() {
    let (mut session, mut s) = connected(16, 8, opts()).await;
    s.write_all(&[99]).await.unwrap();
    let reason = closed_reason(&mut session).await;
    assert!(
        reason.contains("unknown server message type 99"),
        "{reason}"
    );

    let (mut session, mut s) = connected(16, 8, opts()).await;
    let mut m = update_header(1);
    m.extend(rect_header(0, 0, 1, 1, 7));
    s.write_all(&m).await.unwrap();
    let reason = closed_reason(&mut session).await;
    assert!(reason.contains("encoding 7"), "{reason}");

    // A resize to an absurd size.
    let (mut session, mut s) = connected(16, 8, opts()).await;
    let mut m = update_header(1);
    m.extend(rect_header(0, 0, 0, 30000, -223));
    s.write_all(&m).await.unwrap();
    let reason = closed_reason(&mut session).await;
    assert!(reason.contains("desktop size"), "{reason}");
}

#[tokio::test]
async fn hostile_huge_cut_text_is_skipped_without_allocating() {
    let (mut session, mut s) = connected(16, 8, opts()).await;
    // Claims 4 GiB, sends a little, then hangs up.
    let mut m = vec![3, 0, 0, 0];
    m.extend(u32::MAX.to_be_bytes());
    m.extend([b'x'; 100]);
    s.write_all(&m).await.unwrap();
    drop(s);
    let reason = closed_reason(&mut session).await;
    assert!(reason.contains("closed"), "{reason}");
}

#[tokio::test]
async fn input_bytes() {
    let (session, mut s) = connected(16, 8, opts()).await;
    assert!(session.send(VncInput::Key {
        keysym: facterm_rdesk::keysym::RETURN,
        down: true
    }));
    assert_eq!(read_n(&mut s, 8).await, [4, 1, 0, 0, 0, 0, 0xff, 0x0d]);
    session.send(VncInput::Key {
        keysym: facterm_rdesk::keysym::from_char('€'),
        down: false,
    });
    assert_eq!(read_n(&mut s, 8).await, [4, 0, 0, 0, 0x01, 0, 0x20, 0xac]);
    session.send(VncInput::Pointer {
        x: 5,
        y: 6,
        buttons: vnc::buttons::LEFT,
    });
    assert_eq!(read_n(&mut s, 6).await, [5, 1, 0, 5, 0, 6]);
    for i in VncInput::wheel(3, 4, 0, false) {
        session.send(i);
    }
    assert_eq!(read_n(&mut s, 6).await, [5, 16, 0, 3, 0, 4]);
    assert_eq!(read_n(&mut s, 6).await, [5, 0, 0, 3, 0, 4]);
    session.send(VncInput::Clipboard("hé\r\n".into()));
    assert_eq!(
        read_n(&mut s, 11).await,
        [6, 0, 0, 0, 0, 0, 0, 3, b'h', 0xe9, b'\n']
    );
    session.send(VncInput::RequestFull);
    assert_eq!(read_n(&mut s, 10).await, [3, 0, 0, 0, 0, 0, 0, 16, 0, 8]);
}

#[tokio::test]
async fn view_only_drops_input() {
    let o = VncOptions {
        view_only: true,
        ..opts()
    };
    let (session, mut s) = connected(16, 8, o).await;
    session.send(VncInput::Key {
        keysym: 0x61,
        down: true,
    });
    session.send(VncInput::Pointer {
        x: 1,
        y: 1,
        buttons: 1,
    });
    session.send(VncInput::Clipboard("secret".into()));
    session.send(VncInput::RequestFull);
    // The first bytes the server sees are the refresh request.
    assert_eq!(read_n(&mut s, 10).await, [3, 0, 0, 0, 0, 0, 0, 16, 0, 8]);
}

#[tokio::test]
async fn close_from_app() {
    let (mut session, mut s) = connected(16, 8, opts()).await;
    session.close();
    assert_eq!(next_non_update(&mut session).await, VncEvent::Closed(None));
    // The server sees EOF.
    let mut b = [0u8; 1];
    let n = tokio::time::timeout(Duration::from_secs(5), s.read(&mut b))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(n, 0);
}

#[tokio::test]
async fn tcp_connect() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let srv = tokio::spawn(async move {
        let (mut t, _) = listener.accept().await.unwrap();
        t.write_all(b"RFB 003.008\n").await.unwrap();
        let mut b = [0u8; 12];
        t.read_exact(&mut b).await.unwrap();
        t.write_all(&[1, 1]).await.unwrap();
        t.read_exact(&mut b[..1]).await.unwrap();
        t.write_all(&0u32.to_be_bytes()).await.unwrap();
        t.read_exact(&mut b[..1]).await.unwrap();
        t.write_all(&server_init(2, 2, "tcp")).await.unwrap();
        let mut rest = vec![0u8; 20 + 4 + 4 * ENCODINGS.len() + 10];
        t.read_exact(&mut rest).await.unwrap();
        t
    });
    let session = vnc::connect_tcp("127.0.0.1", port, opts(), Duration::from_secs(5))
        .await
        .expect("tcp connect");
    assert_eq!(session.name(), "tcp");
    srv.await.unwrap();

    // Nothing answering the handshake: a timeout, not a hang.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let _keep = tokio::spawn(async move {
        let (t, _) = listener.accept().await.unwrap();
        tokio::time::sleep(Duration::from_secs(10)).await;
        drop(t);
    });
    let err = vnc::connect_tcp("127.0.0.1", port, opts(), Duration::from_millis(200))
        .await
        .err()
        .expect("timeout");
    assert!(matches!(err, VncError::Timeout), "{err}");
}
