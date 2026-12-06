//! Server-to-client messages and the rectangle decoders. Every length and
//! coordinate from the server is checked; errors end the session cleanly.

use flate2::{Decompress, FlushDecompress, Status};
use parking_lot::Mutex;
use tokio::io::{AsyncRead, AsyncReadExt};

use super::VncError;
use super::framebuffer::{Framebuffer, Rect};
use super::proto::{
    ENC_COPYRECT, ENC_DESKTOP_SIZE, ENC_EXTENDED_DESKTOP_SIZE, ENC_HEXTILE, ENC_LAST_RECT, ENC_RAW,
    ENC_RRE, ENC_ZRLE, MAX_CUT_TEXT, latin1_to_string,
};

/// Largest compressed ZRLE rectangle accepted.
const MAX_ZRLE_COMPRESSED: u32 = 64 * 1024 * 1024;
/// Bytes of raw pixel data decoded per framebuffer lock.
const RAW_CHUNK: usize = 256 * 1024;

/// What one server message amounted to.
#[derive(Debug)]
pub enum ServerMsg {
    /// A FramebufferUpdate was applied; `resized` if the desktop size changed.
    Update {
        resized: bool,
    },
    Bell,
    CutText(String),
    /// SetColourMapEntries (meaningless in true-colour mode) or an
    /// oversized cut text that was skipped.
    Ignored,
}

/// Decoder state that lives as long as the connection.
pub struct Decoder {
    /// ZRLE uses one zlib stream for the whole connection.
    zlib: Decompress,
}

impl Default for Decoder {
    fn default() -> Self {
        Self {
            zlib: Decompress::new(true),
        }
    }
}

fn bgrx_to_rgba(p: &[u8]) -> [u8; 4] {
    [p[2], p[1], p[0], 255]
}

/// Convert a run of `B G R x` pixels to RGBA in place.
fn convert_in_place(buf: &mut [u8]) {
    for p in buf.as_chunks_mut::<4>().0 {
        p.swap(0, 2);
        p[3] = 255;
    }
}

async fn read_pixel<R: AsyncRead + Unpin>(r: &mut R) -> Result<[u8; 4], VncError> {
    let mut p = [0u8; 4];
    r.read_exact(&mut p).await?;
    Ok(bgrx_to_rgba(&p))
}

async fn skip<R: AsyncRead + Unpin>(r: &mut R, n: u64) -> Result<(), VncError> {
    let copied = tokio::io::copy(&mut r.take(n), &mut tokio::io::sink()).await?;
    if copied != n {
        return Err(VncError::Io(std::io::ErrorKind::UnexpectedEof.into()));
    }
    Ok(())
}

impl Decoder {
    /// Read and apply one server message (the type byte included).
    pub async fn next<R: AsyncRead + Unpin>(
        &mut self,
        r: &mut R,
        fb: &Mutex<Framebuffer>,
    ) -> Result<ServerMsg, VncError> {
        let kind = r.read_u8().await?;
        match kind {
            0 => self.update(r, fb).await,
            1 => {
                let mut hdr = [0u8; 5];
                r.read_exact(&mut hdr).await?;
                let count = u16::from_be_bytes([hdr[3], hdr[4]]);
                skip(r, u64::from(count) * 6).await?;
                Ok(ServerMsg::Ignored)
            }
            2 => Ok(ServerMsg::Bell),
            3 => {
                let mut pad = [0u8; 3];
                r.read_exact(&mut pad).await?;
                let len = r.read_u32().await?;
                if len as usize > MAX_CUT_TEXT {
                    skip(r, u64::from(len)).await?;
                    return Ok(ServerMsg::Ignored);
                }
                let mut buf = vec![0u8; len as usize];
                r.read_exact(&mut buf).await?;
                Ok(ServerMsg::CutText(latin1_to_string(&buf)))
            }
            other => Err(VncError::Protocol(format!(
                "unknown server message type {other}"
            ))),
        }
    }

    async fn update<R: AsyncRead + Unpin>(
        &mut self,
        r: &mut R,
        fb: &Mutex<Framebuffer>,
    ) -> Result<ServerMsg, VncError> {
        let _pad = r.read_u8().await?;
        let count = r.read_u16().await?;
        let mut resized = false;
        for _ in 0..count {
            let x = r.read_u16().await?;
            let y = r.read_u16().await?;
            let w = r.read_u16().await?;
            let h = r.read_u16().await?;
            let enc = r.read_i32().await?;
            let rect = Rect::new(x, y, w, h);
            match enc {
                ENC_LAST_RECT => break,
                ENC_DESKTOP_SIZE => {
                    fb.lock().resize(w, h)?;
                    resized = true;
                    continue;
                }
                ENC_EXTENDED_DESKTOP_SIZE => {
                    let screens = r.read_u8().await?;
                    skip(r, 3 + u64::from(screens) * 16).await?;
                    // y is the status; non-zero answers a resize request
                    // (which we never send) and carries no new size.
                    if y == 0 {
                        fb.lock().resize(w, h)?;
                        resized = true;
                    }
                    continue;
                }
                _ => {}
            }
            fb.lock().check(rect)?;
            match enc {
                ENC_RAW => raw(r, fb, rect).await?,
                ENC_COPYRECT => {
                    let sx = r.read_u16().await?;
                    let sy = r.read_u16().await?;
                    let mut fb = fb.lock();
                    fb.check(Rect::new(sx, sy, w, h))?;
                    fb.copy_rect(rect, sx, sy);
                }
                ENC_RRE => rre(r, fb, rect).await?,
                ENC_HEXTILE => hextile(r, fb, rect).await?,
                ENC_ZRLE => self.zrle(r, fb, rect).await?,
                other => {
                    return Err(VncError::Protocol(format!(
                        "server used encoding {other}, which was not requested"
                    )));
                }
            }
            fb.lock().mark_dirty(rect);
        }
        fb.lock().bump();
        Ok(ServerMsg::Update { resized })
    }

    async fn zrle<R: AsyncRead + Unpin>(
        &mut self,
        r: &mut R,
        fb: &Mutex<Framebuffer>,
        rect: Rect,
    ) -> Result<(), VncError> {
        let len = r.read_u32().await?;
        if len > MAX_ZRLE_COMPRESSED {
            return Err(VncError::Protocol(format!(
                "ZRLE rectangle of {len} compressed bytes"
            )));
        }
        let mut compressed = vec![0u8; len as usize];
        r.read_exact(&mut compressed).await?;
        let data = inflate(&mut self.zlib, &compressed, zrle_bound(rect))?;
        let mut fb = fb.lock();
        decode_zrle(&data, &mut fb, rect)
    }
}

async fn raw<R: AsyncRead + Unpin>(
    r: &mut R,
    fb: &Mutex<Framebuffer>,
    rect: Rect,
) -> Result<(), VncError> {
    if rect.width == 0 {
        return Ok(());
    }
    let row_bytes = usize::from(rect.width) * 4;
    let rows_per_chunk = (RAW_CHUNK / row_bytes).max(1);
    let mut buf = Vec::new();
    let mut row = 0usize;
    while row < usize::from(rect.height) {
        let rows = rows_per_chunk.min(usize::from(rect.height) - row);
        buf.resize(rows * row_bytes, 0);
        r.read_exact(&mut buf).await?;
        convert_in_place(&mut buf);
        let part = Rect::new(rect.x, rect.y + row as u16, rect.width, rows as u16);
        fb.lock().blit(part, &buf);
        row += rows;
    }
    Ok(())
}

async fn rre<R: AsyncRead + Unpin>(
    r: &mut R,
    fb: &Mutex<Framebuffer>,
    rect: Rect,
) -> Result<(), VncError> {
    let n = r.read_u32().await?;
    let bg = read_pixel(r).await?;
    fb.lock().fill(rect, bg);
    for _ in 0..n {
        let colour = read_pixel(r).await?;
        let sx = r.read_u16().await?;
        let sy = r.read_u16().await?;
        let sw = r.read_u16().await?;
        let sh = r.read_u16().await?;
        let sub = sub_rect(
            rect,
            u32::from(sx),
            u32::from(sy),
            u32::from(sw),
            u32::from(sh),
        )?;
        fb.lock().fill(sub, colour);
    }
    Ok(())
}

/// A sub-rectangle relative to `parent`, checked to lie inside it.
fn sub_rect(parent: Rect, x: u32, y: u32, w: u32, h: u32) -> Result<Rect, VncError> {
    if x + w > u32::from(parent.width) || y + h > u32::from(parent.height) {
        return Err(VncError::Protocol(format!(
            "sub-rectangle {w}x{h} at ({x}, {y}) outside its {}x{} rectangle",
            parent.width, parent.height
        )));
    }
    // Fits in u16: bounded by the parent, itself inside the desktop.
    Ok(Rect::new(
        parent.x + x as u16,
        parent.y + y as u16,
        w as u16,
        h as u16,
    ))
}

/// Fill `w x h` of a tile-local RGBA buffer of row width `stride`.
fn fill_local(buf: &mut [u8], stride: usize, x: usize, y: usize, w: usize, h: usize, c: [u8; 4]) {
    for row in y..y + h {
        let start = (row * stride + x) * 4;
        if let Some(dst) = buf.get_mut(start..start + w * 4) {
            for px in dst.as_chunks_mut::<4>().0 {
                px.copy_from_slice(&c);
            }
        }
    }
}

async fn hextile<R: AsyncRead + Unpin>(
    r: &mut R,
    fb: &Mutex<Framebuffer>,
    rect: Rect,
) -> Result<(), VncError> {
    const RAW: u8 = 1;
    const BG: u8 = 2;
    const FG: u8 = 4;
    const ANY_SUBRECTS: u8 = 8;
    const COLOURED: u8 = 16;
    let mut bg = [0, 0, 0, 255];
    let mut fg = [255, 255, 255, 255];
    let mut tile = vec![0u8; 16 * 16 * 4];
    for ty in (0..rect.height).step_by(16) {
        for tx in (0..rect.width).step_by(16) {
            let tw = (rect.width - tx).min(16);
            let th = (rect.height - ty).min(16);
            let (tw_us, th_us) = (usize::from(tw), usize::from(th));
            let tile_rect = Rect::new(rect.x + tx, rect.y + ty, tw, th);
            let buf = &mut tile[..tw_us * th_us * 4];
            let mask = r.read_u8().await?;
            if mask & RAW != 0 {
                r.read_exact(buf).await?;
                convert_in_place(buf);
                fb.lock().blit(tile_rect, buf);
                continue;
            }
            if mask & BG != 0 {
                bg = read_pixel(r).await?;
            }
            if mask & FG != 0 {
                fg = read_pixel(r).await?;
            }
            fill_local(buf, tw_us, 0, 0, tw_us, th_us, bg);
            if mask & ANY_SUBRECTS != 0 {
                let n = r.read_u8().await?;
                for _ in 0..n {
                    let colour = if mask & COLOURED != 0 {
                        read_pixel(r).await?
                    } else {
                        fg
                    };
                    let xy = r.read_u8().await?;
                    let wh = r.read_u8().await?;
                    let (sx, sy) = (usize::from(xy >> 4), usize::from(xy & 15));
                    let (sw, sh) = (usize::from(wh >> 4) + 1, usize::from(wh & 15) + 1);
                    if sx + sw > tw_us || sy + sh > th_us {
                        return Err(VncError::Protocol(format!(
                            "Hextile sub-rectangle {sw}x{sh} at ({sx}, {sy}) outside its {tw}x{th} tile"
                        )));
                    }
                    fill_local(buf, tw_us, sx, sy, sw, sh, colour);
                }
            }
            fb.lock().blit(tile_rect, buf);
        }
    }
    Ok(())
}

/// Upper bound of the decompressed ZRLE data for `rect`: per 64x64 tile a
/// subencoding byte and a 127-entry palette; per pixel at most a 3-byte
/// CPIXEL, one run-length byte and the 255-continuations of long runs.
fn zrle_bound(rect: Rect) -> usize {
    let pixels = usize::from(rect.width) * usize::from(rect.height);
    let tiles = usize::from(rect.width).div_ceil(64) * usize::from(rect.height).div_ceil(64);
    pixels * 5 + tiles * 400 + 64
}

/// Feed one rectangle's compressed bytes through the persistent zlib
/// stream and return everything it produces (at most `cap` bytes).
fn inflate(z: &mut Decompress, input: &[u8], cap: usize) -> Result<Vec<u8>, VncError> {
    let mut out: Vec<u8> =
        Vec::with_capacity(input.len().saturating_mul(4).clamp(1024, cap.max(1024)));
    let mut pos = 0usize;
    loop {
        if out.len() == out.capacity() {
            if out.len() >= cap {
                return Err(VncError::Protocol(
                    "ZRLE data larger than its rectangle allows".into(),
                ));
            }
            out.reserve((cap - out.len()).min(1 << 20));
        }
        let (in_before, out_before) = (z.total_in(), z.total_out());
        let status = z
            .decompress_vec(&input[pos..], &mut out, FlushDecompress::Sync)
            .map_err(|e| VncError::Protocol(format!("ZRLE zlib error: {e}")))?;
        let consumed = (z.total_in() - in_before) as usize;
        let produced = z.total_out() - out_before;
        pos += consumed;
        if status == Status::StreamEnd {
            break;
        }
        let room_left = out.len() < out.capacity();
        if consumed == 0 && produced == 0 && room_left {
            break;
        }
        if pos >= input.len() && produced == 0 && room_left {
            break;
        }
    }
    if pos < input.len() {
        return Err(VncError::Protocol("ZRLE zlib stream stalled".into()));
    }
    Ok(out)
}

/// Bounds-checked reader over decompressed ZRLE data.
struct Cursor<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], VncError> {
        let end = self
            .pos
            .checked_add(n)
            .filter(|&e| e <= self.data.len())
            .ok_or_else(|| VncError::Protocol("ZRLE data truncated".into()))?;
        let s = &self.data[self.pos..end];
        self.pos = end;
        Ok(s)
    }

    fn u8(&mut self) -> Result<u8, VncError> {
        Ok(self.take(1)?[0])
    }

    /// A CPIXEL: our 32 bpp depth-24 little-endian format compresses to the
    /// three low bytes, `B G R` (RFC 6143 §7.7.6).
    fn cpixel(&mut self) -> Result<[u8; 4], VncError> {
        let p = self.take(3)?;
        Ok([p[2], p[1], p[0], 255])
    }

    fn run_length(&mut self) -> Result<usize, VncError> {
        let mut len = 1usize;
        loop {
            let b = self.u8()?;
            len += usize::from(b);
            if b != 255 {
                return Ok(len);
            }
        }
    }
}

fn decode_zrle(data: &[u8], fb: &mut Framebuffer, rect: Rect) -> Result<(), VncError> {
    let mut c = Cursor { data, pos: 0 };
    let mut tile = vec![[0u8; 4]; 64 * 64];
    let mut palette: Vec<[u8; 4]> = Vec::with_capacity(128);
    let mut rgba = Vec::with_capacity(64 * 64 * 4);
    for ty in (0..rect.height).step_by(64) {
        for tx in (0..rect.width).step_by(64) {
            let tw = (rect.width - tx).min(64);
            let th = (rect.height - ty).min(64);
            let n = usize::from(tw) * usize::from(th);
            let px = &mut tile[..n];
            let sub = c.u8()?;
            match sub {
                0 => {
                    for p in px.iter_mut() {
                        *p = c.cpixel()?;
                    }
                }
                1 => {
                    let colour = c.cpixel()?;
                    px.fill(colour);
                }
                2..=16 => {
                    palette.clear();
                    for _ in 0..sub {
                        palette.push(c.cpixel()?);
                    }
                    let bits = match sub {
                        2 => 1,
                        3..=4 => 2,
                        _ => 4,
                    };
                    let per_row = (usize::from(tw) * bits).div_ceil(8);
                    for row in 0..usize::from(th) {
                        let bytes = c.take(per_row)?;
                        for col in 0..usize::from(tw) {
                            let bit = col * bits;
                            let byte = bytes[bit / 8];
                            let shift = 8 - bits - (bit % 8);
                            let idx = usize::from((byte >> shift) & ((1u8 << bits) - 1));
                            px[row * usize::from(tw) + col] =
                                *palette.get(idx).ok_or_else(|| {
                                    VncError::Protocol("ZRLE palette index out of range".into())
                                })?;
                        }
                    }
                }
                128 => {
                    let mut i = 0;
                    while i < n {
                        let colour = c.cpixel()?;
                        let len = c.run_length()?;
                        if len > n - i {
                            return Err(VncError::Protocol("ZRLE run past its tile".into()));
                        }
                        px[i..i + len].fill(colour);
                        i += len;
                    }
                }
                130..=255 => {
                    palette.clear();
                    for _ in 0..(sub - 128) {
                        palette.push(c.cpixel()?);
                    }
                    let mut i = 0;
                    while i < n {
                        let b = c.u8()?;
                        let colour = *palette.get(usize::from(b & 127)).ok_or_else(|| {
                            VncError::Protocol("ZRLE palette index out of range".into())
                        })?;
                        let len = if b & 128 != 0 { c.run_length()? } else { 1 };
                        if len > n - i {
                            return Err(VncError::Protocol("ZRLE run past its tile".into()));
                        }
                        px[i..i + len].fill(colour);
                        i += len;
                    }
                }
                other => {
                    return Err(VncError::Protocol(format!(
                        "invalid ZRLE subencoding {other}"
                    )));
                }
            }
            rgba.clear();
            rgba.extend(px.iter().flatten());
            fb.blit(Rect::new(rect.x + tx, rect.y + ty, tw, th), &rgba);
        }
    }
    Ok(())
}
