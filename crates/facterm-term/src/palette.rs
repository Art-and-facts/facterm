//! Terminal colours (baseline spec §9.1). The terminal surface is near-black in
//! both light and dark UI themes.

use egui::Color32;

const fn hex(rgb: u32) -> Color32 {
    Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

pub const BG: Color32 = hex(0x0b0c0d);
pub const FG: Color32 = hex(0xd3d7dc);
/// Neutral grey selection (`#80808066`), readable on every ANSI colour.
pub const SELECTION: Color32 = Color32::from_rgba_premultiplied(0x33, 0x33, 0x33, 0x66);
pub const CURSOR: Color32 = FG;
pub const FIND_MATCH_BG: Color32 = hex(0x5a4a1a);
pub const FIND_ACTIVE_BG: Color32 = hex(0x9a7a1c);

pub const ANSI: [Color32; 16] = [
    hex(0x1b1d20),
    hex(0xe5766d),
    hex(0x7fbf7a),
    hex(0xd6b35a),
    hex(0x5c9de0),
    hex(0xb58be0),
    hex(0x5fb3c9),
    hex(0xd3d7dc),
    hex(0x5d646c),
    hex(0xf0928a),
    hex(0x9fd69b),
    hex(0xe6c97a),
    hex(0x82b6ec),
    hex(0xc9a8ec),
    hex(0x86cbdb),
    hex(0xf2f4f6),
];

/// xterm 256-colour palette entry `i`.
pub fn indexed(i: u8) -> Color32 {
    match i {
        0..=15 => ANSI[i as usize],
        16..=231 => {
            let i = i - 16;
            let level = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
            Color32::from_rgb(level(i / 36), level((i / 6) % 6), level(i % 6))
        }
        232..=255 => {
            let v = 8 + (i - 232) * 10;
            Color32::from_rgb(v, v, v)
        }
    }
}

/// Selection over the terminal background, as an opaque colour (#2f5f9a at 0x88 over BG).
pub const SELECTION_OPAQUE: Color32 = Color32::from_rgb(0x1f, 0x38, 0x57);
