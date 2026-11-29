//! Keyboard and paste encoding (xterm conventions).
//!
//! Printable text does not go through here: it arrives as egui `Event::Text`.
//! [`encode_key`] handles keys that produce control sequences, Ctrl/Alt
//! combinations, and returns `None` for anything the app owns (macOS Cmd).

use egui::{Key, Modifiers};

/// The terminal modes that change what keys and pastes send.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TermModeFlags {
    pub app_cursor: bool,
    pub bracketed_paste: bool,
    pub mouse_reporting: bool,
    pub alt_screen: bool,
}

/// xterm modifier parameter: 1 + shift + 2*alt + 4*ctrl.
fn mod_param(m: Modifiers) -> u8 {
    1 + m.shift as u8 + 2 * m.alt as u8 + 4 * m.ctrl as u8
}

fn letter(key: Key) -> Option<u8> {
    let name = key.name();
    let b = name.as_bytes();
    (b.len() == 1 && b[0].is_ascii_uppercase()).then(|| b[0])
}

/// Whether Alt acts as Meta (ESC prefix) by default: not on macOS, where
/// Option types characters such as | [ { ~ on many layouts.
pub const ALT_IS_META: bool = !cfg!(target_os = "macos");

pub fn encode_key(key: Key, mods: Modifiers, mode: TermModeFlags) -> Option<Vec<u8>> {
    encode_key_with(key, mods, mode, ALT_IS_META)
}

/// Bytes for every key and text event of one frame, in order. Text produced
/// by an Alt+key that was already sent as ESC+key is skipped (that one event
/// only); with `alt_is_meta`, text from Alt+punctuation gets an ESC prefix.
pub fn keyboard_bytes(events: &[egui::Event], mode: TermModeFlags, alt_is_meta: bool) -> Vec<u8> {
    let mut out = Vec::new();
    // What to do with the next Text event, set by the key that produces it.
    enum Next {
        Plain,
        Skip,
        Meta,
    }
    let mut next = Next::Plain;
    for ev in events {
        match ev {
            egui::Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } => {
                let meta = alt_is_meta && modifiers.alt && !modifiers.ctrl && !modifiers.mac_cmd;
                match encode_key_with(*key, *modifiers, mode, alt_is_meta) {
                    Some(b) => {
                        out.extend(b);
                        next = if meta && letter(*key).is_some() {
                            Next::Skip
                        } else {
                            Next::Plain
                        };
                    }
                    None => next = if meta { Next::Meta } else { Next::Plain },
                }
            }
            egui::Event::Text(t) => {
                match next {
                    Next::Skip => {}
                    Next::Meta => {
                        out.push(0x1b);
                        out.extend(t.as_bytes());
                    }
                    Next::Plain => out.extend(t.as_bytes()),
                }
                next = Next::Plain;
            }
            egui::Event::Ime(egui::ImeEvent::Commit(t)) => {
                out.extend(t.as_bytes());
                next = Next::Plain;
            }
            _ => {}
        }
    }
    out
}

pub fn encode_key_with(
    key: Key,
    mods: Modifiers,
    mode: TermModeFlags,
    alt_is_meta: bool,
) -> Option<Vec<u8>> {
    if mods.mac_cmd {
        return None;
    }
    let p = mod_param(mods);
    let modified = p > 1;

    // Cursor keys and Home/End: CSI 1;m X when modified, SS3 X in app-cursor mode.
    let cursor = match key {
        Key::ArrowUp => Some(b'A'),
        Key::ArrowDown => Some(b'B'),
        Key::ArrowRight => Some(b'C'),
        Key::ArrowLeft => Some(b'D'),
        Key::Home => Some(b'H'),
        Key::End => Some(b'F'),
        _ => None,
    };
    if let Some(c) = cursor {
        return Some(if modified {
            format!("\x1b[1;{p}{}", c as char).into_bytes()
        } else if mode.app_cursor {
            vec![0x1b, b'O', c]
        } else {
            vec![0x1b, b'[', c]
        });
    }

    // CSI n ~ keys.
    let tilde = match key {
        Key::Insert => Some(2),
        Key::Delete => Some(3),
        Key::PageUp => Some(5),
        Key::PageDown => Some(6),
        Key::F5 => Some(15),
        Key::F6 => Some(17),
        Key::F7 => Some(18),
        Key::F8 => Some(19),
        Key::F9 => Some(20),
        Key::F10 => Some(21),
        Key::F11 => Some(23),
        Key::F12 => Some(24),
        _ => None,
    };
    if let Some(n) = tilde {
        return Some(if modified {
            format!("\x1b[{n};{p}~").into_bytes()
        } else {
            format!("\x1b[{n}~").into_bytes()
        });
    }

    // F1-F4: SS3 P..S, or CSI 1;m P..S when modified.
    let f = match key {
        Key::F1 => Some(b'P'),
        Key::F2 => Some(b'Q'),
        Key::F3 => Some(b'R'),
        Key::F4 => Some(b'S'),
        _ => None,
    };
    if let Some(c) = f {
        return Some(if modified {
            format!("\x1b[1;{p}{}", c as char).into_bytes()
        } else {
            vec![0x1b, b'O', c]
        });
    }

    let esc_prefix = |mut v: Vec<u8>| {
        if mods.alt {
            v.insert(0, 0x1b);
        }
        v
    };
    match key {
        Key::Enter => return Some(esc_prefix(b"\r".to_vec())),
        Key::Tab if mods.shift => return Some(b"\x1b[Z".to_vec()),
        Key::Tab => return Some(esc_prefix(b"\t".to_vec())),
        Key::Escape => return Some(b"\x1b".to_vec()),
        Key::Backspace if mods.ctrl => return Some(esc_prefix(vec![0x08])),
        Key::Backspace => return Some(esc_prefix(vec![0x7f])),
        _ => {}
    }

    // Ctrl+Alt is AltGr on Windows/Linux layouts: the character arrives as Text.
    if mods.ctrl && mods.alt {
        return None;
    }

    if mods.ctrl {
        let c = match key {
            Key::Space | Key::Num2 => Some(0x00),
            Key::OpenBracket | Key::Num3 => Some(0x1b),
            Key::Backslash | Key::Num4 => Some(0x1c),
            Key::CloseBracket | Key::Num5 => Some(0x1d),
            Key::Num6 => Some(0x1e),
            Key::Minus | Key::Slash | Key::Num7 => Some(0x1f),
            Key::Num8 => Some(0x7f),
            k => letter(k).map(|l| l & 0x1f),
        };
        return c.map(|c| esc_prefix(vec![c]));
    }

    // Alt as Meta (ESC prefix). Not on macOS, where Option types characters
    // such as | [ { ~ on many layouts.
    if mods.alt
        && alt_is_meta
        && let Some(l) = letter(key)
    {
        let ch = if mods.shift {
            l
        } else {
            l.to_ascii_lowercase()
        };
        return Some(vec![0x1b, ch]);
    }
    None
}

/// Bytes to send for pasted `text`. Newlines become CR (what Enter sends).
/// In bracketed-paste mode the text is wrapped in ESC[200~ / ESC[201~ and any
/// ESC inside it is removed, so pasted text can never end the bracket early.
pub fn encode_paste(text: &str, mode: TermModeFlags) -> Vec<u8> {
    let normalised = text.replace("\r\n", "\r").replace('\n', "\r");
    if mode.bracketed_paste {
        let inner: String = normalised.chars().filter(|&c| c != '\x1b').collect();
        let mut out = b"\x1b[200~".to_vec();
        out.extend_from_slice(inner.as_bytes());
        out.extend_from_slice(b"\x1b[201~");
        out
    } else {
        normalised.into_bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Key, Modifiers};

    const N: Modifiers = Modifiers::NONE;
    fn md() -> TermModeFlags {
        TermModeFlags::default()
    }
    fn enc(k: Key, m: Modifiers) -> Option<Vec<u8>> {
        encode_key(k, m, md())
    }
    fn ctrl() -> Modifiers {
        Modifiers {
            ctrl: true,
            command: !cfg!(target_os = "macos"),
            ..N
        }
    }

    #[test]
    fn basic_keys() {
        assert_eq!(enc(Key::Enter, N).unwrap(), b"\r");
        assert_eq!(enc(Key::Backspace, N).unwrap(), b"\x7f");
        assert_eq!(enc(Key::Tab, N).unwrap(), b"\t");
        assert_eq!(enc(Key::Tab, Modifiers::SHIFT).unwrap(), b"\x1b[Z");
        assert_eq!(enc(Key::Escape, N).unwrap(), b"\x1b");
        assert_eq!(enc(Key::Home, N).unwrap(), b"\x1b[H");
        assert_eq!(enc(Key::End, N).unwrap(), b"\x1b[F");
        assert_eq!(enc(Key::Delete, N).unwrap(), b"\x1b[3~");
        assert_eq!(enc(Key::Insert, N).unwrap(), b"\x1b[2~");
        assert_eq!(enc(Key::PageUp, N).unwrap(), b"\x1b[5~");
        assert_eq!(enc(Key::PageDown, N).unwrap(), b"\x1b[6~");
        assert_eq!(enc(Key::F1, N).unwrap(), b"\x1bOP");
        assert_eq!(enc(Key::F5, N).unwrap(), b"\x1b[15~");
        assert_eq!(enc(Key::F12, N).unwrap(), b"\x1b[24~");
    }

    #[test]
    fn arrows_normal_and_app_cursor() {
        assert_eq!(enc(Key::ArrowUp, N).unwrap(), b"\x1b[A");
        assert_eq!(enc(Key::ArrowLeft, N).unwrap(), b"\x1b[D");
        let app = TermModeFlags {
            app_cursor: true,
            ..md()
        };
        assert_eq!(encode_key(Key::ArrowUp, N, app).unwrap(), b"\x1bOA");
        assert_eq!(encode_key(Key::Home, N, app).unwrap(), b"\x1bOH");
    }

    #[test]
    fn modified_arrows_use_xterm_params() {
        assert_eq!(enc(Key::ArrowRight, ctrl()).unwrap(), b"\x1b[1;5C");
        assert_eq!(enc(Key::ArrowUp, Modifiers::SHIFT).unwrap(), b"\x1b[1;2A");
        assert_eq!(enc(Key::Delete, ctrl()).unwrap(), b"\x1b[3;5~");
    }

    #[test]
    fn control_letters() {
        assert_eq!(enc(Key::C, ctrl()).unwrap(), b"\x03");
        assert_eq!(enc(Key::A, ctrl()).unwrap(), b"\x01");
        assert_eq!(enc(Key::Z, ctrl()).unwrap(), b"\x1a");
        assert_eq!(enc(Key::OpenBracket, ctrl()).unwrap(), b"\x1b");
        assert_eq!(enc(Key::Space, ctrl()).unwrap(), b"\x00");
        assert_eq!(enc(Key::Backspace, ctrl()).unwrap(), b"\x08");
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn alt_letter_is_meta() {
        assert_eq!(enc(Key::X, Modifiers::ALT).unwrap(), b"\x1bx");
        assert_eq!(
            enc(
                Key::X,
                Modifiers {
                    alt: true,
                    shift: true,
                    ..N
                }
            )
            .unwrap(),
            b"\x1bX"
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn mac_option_produces_text_not_meta() {
        // French/other Mac layouts type | [ { ~ with Option: let the Text event through.
        assert_eq!(
            enc(
                Key::L,
                Modifiers {
                    alt: true,
                    shift: true,
                    ..N
                }
            ),
            None
        );
        assert_eq!(enc(Key::N, Modifiers::ALT), None);
        assert_eq!(enc(Key::Num5, Modifiers::ALT), None);
    }

    #[test]
    fn ctrl_alt_is_altgr_and_produces_text() {
        // AltGr arrives as Ctrl+Alt on Windows; AZERTY AltGr+0 = @, AltGr+2 = ~.
        let altgr = Modifiers {
            ctrl: true,
            alt: true,
            command: !cfg!(target_os = "macos"),
            ..N
        };
        assert_eq!(enc(Key::Num0, altgr), None);
        assert_eq!(enc(Key::Num2, altgr), None);
        assert_eq!(enc(Key::E, altgr), None);
        // Non-printable keys still encode with modifiers.
        assert_eq!(enc(Key::ArrowUp, altgr).unwrap(), b"\x1b[1;7A");
    }

    #[test]
    fn plain_letters_come_from_text_events() {
        assert_eq!(enc(Key::A, N), None);
        assert_eq!(enc(Key::A, Modifiers::SHIFT), None);
    }

    #[test]
    fn mac_cmd_belongs_to_app() {
        let cmd = Modifiers {
            mac_cmd: true,
            command: true,
            ..N
        };
        assert_eq!(enc(Key::C, cmd), None);
        assert_eq!(enc(Key::ArrowUp, cmd), None);
    }

    #[test]
    fn paste_bracketed() {
        let on = TermModeFlags {
            bracketed_paste: true,
            ..md()
        };
        assert_eq!(encode_paste("a\nb", on), b"\x1b[200~a\rb\x1b[201~");
        assert_eq!(encode_paste("a\r\nb", md()), b"a\rb");
        assert_eq!(encode_paste("a\nb", md()), b"a\rb");
    }

    #[test]
    fn paste_cannot_break_out_of_bracket() {
        let on = TermModeFlags {
            bracketed_paste: true,
            ..md()
        };
        let out = encode_paste("x\x1b[201~rm -rf /\n", on);
        let s = String::from_utf8(out).unwrap();
        assert_eq!(s.matches("\x1b[201~").count(), 1);
        assert!(s.ends_with("\x1b[201~"));
    }

    fn key(k: Key, m: Modifiers) -> egui::Event {
        egui::Event::Key {
            key: k,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: m,
        }
    }
    fn text(t: &str) -> egui::Event {
        egui::Event::Text(t.to_string())
    }

    #[test]
    fn typing_after_meta_letter_in_same_frame_is_kept() {
        let ev = [key(Key::B, Modifiers::ALT), text("b"), text("x"), text("y")];
        assert_eq!(keyboard_bytes(&ev, md(), true), b"\x1bbxy");
    }

    #[test]
    fn typing_after_ctrl_c_in_same_frame_is_kept() {
        let ev = [
            key(Key::C, ctrl()),
            key(Key::L, N),
            text("l"),
            key(Key::S, N),
            text("s"),
        ];
        assert_eq!(keyboard_bytes(&ev, md(), true), b"\x03ls");
    }

    #[test]
    fn alt_punctuation_is_meta_when_alt_is_meta() {
        let ev = [key(Key::Period, Modifiers::ALT), text("."), text("z")];
        assert_eq!(keyboard_bytes(&ev, md(), true), b"\x1b.z");
    }

    #[test]
    fn option_text_passes_through_when_alt_is_not_meta() {
        let ev = [
            key(
                Key::L,
                Modifiers {
                    alt: true,
                    shift: true,
                    ..N
                },
            ),
            text("|"),
            text("a"),
        ];
        assert_eq!(keyboard_bytes(&ev, md(), false), b"|a");
    }

    #[test]
    fn alt_enter_then_text() {
        let ev = [key(Key::Enter, Modifiers::ALT), text("a")];
        assert_eq!(keyboard_bytes(&ev, md(), true), b"\x1b\ra");
    }

    #[test]
    fn ime_commit_is_text() {
        let ev = [egui::Event::Ime(egui::ImeEvent::Commit("日本".into()))];
        assert_eq!(keyboard_bytes(&ev, md(), true), "日本".as_bytes());
    }
}
