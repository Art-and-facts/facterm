//! The client-side copy of the remote screen, RGBA8, row-major.

use super::VncError;

/// Largest accepted desktop side. 16384 x 16384 RGBA is 1 GiB, the upper
/// bound of what a hostile server can make us allocate.
pub const MAX_DIMENSION: u16 = 16384;

/// Above this many pending dirty rectangles they collapse into one.
const MAX_DIRTY: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: u16,
    pub y: u16,
    pub width: u16,
    pub height: u16,
}

impl Rect {
    pub fn new(x: u16, y: u16, width: u16, height: u16) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }
}

#[derive(Debug, Default)]
pub struct Framebuffer {
    width: u16,
    height: u16,
    pixels: Vec<u8>,
    generation: u64,
    dirty: Vec<Rect>,
}

impl Framebuffer {
    pub(crate) fn new(width: u16, height: u16) -> Result<Self, VncError> {
        let mut fb = Framebuffer::default();
        fb.resize(width, height)?;
        Ok(fb)
    }

    pub fn width(&self) -> u16 {
        self.width
    }

    pub fn height(&self) -> u16 {
        self.height
    }

    /// `width * height * 4` bytes, RGBA8, opaque.
    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    /// Incremented after every completed update and every resize: compare
    /// with the last value seen to know whether to re-upload.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Changed areas since the last call (a full-screen rectangle after a
    /// resize or when too many accumulated).
    pub fn take_dirty(&mut self) -> Vec<Rect> {
        std::mem::take(&mut self.dirty)
    }

    /// RGBA at (x, y), `None` outside.
    pub fn pixel(&self, x: u16, y: u16) -> Option<[u8; 4]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let i = (usize::from(y) * usize::from(self.width) + usize::from(x)) * 4;
        let p = self.pixels.get(i..i + 4)?;
        Some([p[0], p[1], p[2], p[3]])
    }

    pub(crate) fn resize(&mut self, width: u16, height: u16) -> Result<(), VncError> {
        check_size(width, height)?;
        let len = usize::from(width) * usize::from(height) * 4;
        let mut pixels = Vec::new();
        pixels.try_reserve_exact(len).map_err(|_| {
            VncError::Protocol(format!("cannot allocate a {width}x{height} desktop"))
        })?;
        // Opaque black.
        pixels.extend(std::iter::repeat_n([0u8, 0, 0, 255], len / 4).flatten());
        self.pixels = pixels;
        self.width = width;
        self.height = height;
        self.generation += 1;
        self.dirty.clear();
        self.dirty.push(Rect::new(0, 0, width, height));
        Ok(())
    }

    pub(crate) fn bump(&mut self) {
        self.generation += 1;
    }

    pub(crate) fn mark_dirty(&mut self, r: Rect) {
        if r.width == 0 || r.height == 0 {
            return;
        }
        if self.dirty.len() >= MAX_DIRTY {
            self.dirty.clear();
            self.dirty.push(Rect::new(0, 0, self.width, self.height));
        } else if !(self.dirty.len() == 1
            && self.dirty[0] == Rect::new(0, 0, self.width, self.height))
        {
            self.dirty.push(r);
        }
    }

    /// Error unless `r` lies within the desktop.
    pub(crate) fn check(&self, r: Rect) -> Result<(), VncError> {
        if u32::from(r.x) + u32::from(r.width) > u32::from(self.width)
            || u32::from(r.y) + u32::from(r.height) > u32::from(self.height)
        {
            return Err(VncError::Protocol(format!(
                "rectangle {}x{} at ({}, {}) exceeds the {}x{} desktop",
                r.width, r.height, r.x, r.y, self.width, self.height
            )));
        }
        Ok(())
    }

    fn offset(&self, x: u16, y: u16) -> usize {
        (usize::from(y) * usize::from(self.width) + usize::from(x)) * 4
    }

    /// Fill `r` (already checked) with one RGBA colour.
    pub(crate) fn fill(&mut self, r: Rect, rgba: [u8; 4]) {
        if self.check(r).is_err() {
            return;
        }
        for row in 0..r.height {
            let start = self.offset(r.x, r.y + row);
            let end = start + usize::from(r.width) * 4;
            if let Some(dst) = self.pixels.get_mut(start..end) {
                for px in dst.as_chunks_mut::<4>().0 {
                    px.copy_from_slice(&rgba);
                }
            }
        }
    }

    /// Write `rgba` (`r.width * r.height * 4` bytes) into `r`.
    pub(crate) fn blit(&mut self, r: Rect, rgba: &[u8]) {
        if self.check(r).is_err() {
            return;
        }
        let row_bytes = usize::from(r.width) * 4;
        for row in 0..usize::from(r.height) {
            let start = self.offset(r.x, r.y + row as u16);
            let (Some(src), Some(dst)) = (
                rgba.get(row * row_bytes..(row + 1) * row_bytes),
                self.pixels.get_mut(start..start + row_bytes),
            ) else {
                return;
            };
            dst.copy_from_slice(src);
        }
    }

    /// Copy `src` (top-left corner) onto `dst`, overlap-safe; both checked
    /// by the caller.
    pub(crate) fn copy_rect(&mut self, dst: Rect, src_x: u16, src_y: u16) {
        let src = Rect::new(src_x, src_y, dst.width, dst.height);
        if self.check(dst).is_err() || self.check(src).is_err() {
            return;
        }
        let row_bytes = usize::from(dst.width) * 4;
        let rows: Box<dyn Iterator<Item = u16>> = if src_y < dst.y {
            Box::new((0..dst.height).rev())
        } else {
            Box::new(0..dst.height)
        };
        for row in rows {
            let s = self.offset(src_x, src_y + row);
            let d = self.offset(dst.x, dst.y + row);
            if s + row_bytes <= self.pixels.len() && d + row_bytes <= self.pixels.len() {
                self.pixels.copy_within(s..s + row_bytes, d);
            }
        }
    }
}

pub(crate) fn check_size(width: u16, height: u16) -> Result<(), VncError> {
    if width == 0 || height == 0 || width > MAX_DIMENSION || height > MAX_DIMENSION {
        return Err(VncError::Protocol(format!(
            "unsupported desktop size {width}x{height} (max {MAX_DIMENSION}x{MAX_DIMENSION})"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_overlapping_down() {
        let mut fb = Framebuffer::new(1, 3).unwrap();
        fb.fill(Rect::new(0, 0, 1, 1), [1, 1, 1, 255]);
        fb.fill(Rect::new(0, 1, 1, 1), [2, 2, 2, 255]);
        fb.copy_rect(Rect::new(0, 1, 1, 2), 0, 0);
        assert_eq!(fb.pixel(0, 1), Some([1, 1, 1, 255]));
        assert_eq!(fb.pixel(0, 2), Some([2, 2, 2, 255]));
    }

    #[test]
    fn size_limits() {
        assert!(Framebuffer::new(0, 10).is_err());
        assert!(Framebuffer::new(16385, 10).is_err());
        assert!(Framebuffer::new(16384, 1).is_ok());
    }
}
