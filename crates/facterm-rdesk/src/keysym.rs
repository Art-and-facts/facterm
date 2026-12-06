//! X11 keysyms, the key codes of the RFB KeyEvent message (RFC 6143 §7.5.4).
//! Values from X.Org `keysymdef.h`.

pub const BACKSPACE: u32 = 0xff08;
pub const TAB: u32 = 0xff09;
pub const RETURN: u32 = 0xff0d;
pub const PAUSE: u32 = 0xff13;
pub const SCROLL_LOCK: u32 = 0xff14;
pub const SYS_REQ: u32 = 0xff15;
pub const ESCAPE: u32 = 0xff1b;
pub const DELETE: u32 = 0xffff;

pub const HOME: u32 = 0xff50;
pub const LEFT: u32 = 0xff51;
pub const UP: u32 = 0xff52;
pub const RIGHT: u32 = 0xff53;
pub const DOWN: u32 = 0xff54;
/// `Prior`.
pub const PAGE_UP: u32 = 0xff55;
/// `Next`.
pub const PAGE_DOWN: u32 = 0xff56;
pub const END: u32 = 0xff57;

pub const PRINT: u32 = 0xff61;
pub const INSERT: u32 = 0xff63;
pub const MENU: u32 = 0xff67;
pub const NUM_LOCK: u32 = 0xff7f;

pub const KP_ENTER: u32 = 0xff8d;
pub const KP_HOME: u32 = 0xff95;
pub const KP_LEFT: u32 = 0xff96;
pub const KP_UP: u32 = 0xff97;
pub const KP_RIGHT: u32 = 0xff98;
pub const KP_DOWN: u32 = 0xff99;
pub const KP_PAGE_UP: u32 = 0xff9a;
pub const KP_PAGE_DOWN: u32 = 0xff9b;
pub const KP_END: u32 = 0xff9c;
pub const KP_INSERT: u32 = 0xff9e;
pub const KP_DELETE: u32 = 0xff9f;
pub const KP_EQUAL: u32 = 0xffbd;
pub const KP_MULTIPLY: u32 = 0xffaa;
pub const KP_ADD: u32 = 0xffab;
pub const KP_SEPARATOR: u32 = 0xffac;
pub const KP_SUBTRACT: u32 = 0xffad;
pub const KP_DECIMAL: u32 = 0xffae;
pub const KP_DIVIDE: u32 = 0xffaf;
pub const KP_0: u32 = 0xffb0;

pub const F1: u32 = 0xffbe;

pub const SHIFT_L: u32 = 0xffe1;
pub const SHIFT_R: u32 = 0xffe2;
pub const CONTROL_L: u32 = 0xffe3;
pub const CONTROL_R: u32 = 0xffe4;
pub const CAPS_LOCK: u32 = 0xffe5;
pub const META_L: u32 = 0xffe7;
pub const META_R: u32 = 0xffe8;
pub const ALT_L: u32 = 0xffe9;
pub const ALT_R: u32 = 0xffea;
pub const SUPER_L: u32 = 0xffeb;
pub const SUPER_R: u32 = 0xffec;

/// `F<n>` for n in 1..=24 (X11 defines F1..F35 contiguously from 0xffbe).
pub fn function_key(n: u8) -> Option<u32> {
    (1..=24).contains(&n).then(|| F1 + u32::from(n) - 1)
}

/// `KP_<digit>` for digit in 0..=9.
pub fn keypad_digit(digit: u8) -> Option<u32> {
    (digit <= 9).then(|| KP_0 + u32::from(digit))
}

/// The keysym for a typed character.
///
/// Printable Latin-1 (U+0020..U+007E, U+00A0..U+00FF) maps to itself, as in
/// `keysymdef.h`. A few control characters map to their function keys
/// (CR/LF to Return, tab, backspace, escape, DEL to Delete). Everything else
/// uses the Unicode keysym range: `0x0100_0000 + codepoint`.
pub fn from_char(c: char) -> u32 {
    let cp = c as u32;
    match cp {
        0x20..=0x7e | 0xa0..=0xff => cp,
        0x0d | 0x0a => RETURN,
        0x09 => TAB,
        0x08 => BACKSPACE,
        0x1b => ESCAPE,
        0x7f => DELETE,
        _ => 0x0100_0000 + cp,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chars() {
        assert_eq!(from_char('a'), 0x61);
        assert_eq!(from_char('é'), 0xe9);
        assert_eq!(from_char('€'), 0x0100_20ac);
        assert_eq!(from_char('\n'), RETURN);
    }

    #[test]
    fn function_keys() {
        assert_eq!(function_key(1), Some(0xffbe));
        assert_eq!(function_key(12), Some(0xffc9));
        assert_eq!(function_key(24), Some(0xffd5));
        assert_eq!(function_key(0), None);
        assert_eq!(function_key(25), None);
        assert_eq!(keypad_digit(9), Some(0xffb9));
    }
}
