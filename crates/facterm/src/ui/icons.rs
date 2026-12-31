#![allow(dead_code)] // an icon palette: not every entry is used everywhere
//! Phosphor icons (MIT, v2.1.1), embedded as fonts in icons-only families
//! (`fonts::FAMILY_ICON`, `fonts::FAMILY_ICON_FILL`). Draw them with `paint`,
//! or with `font(size)` / `rich(icon, size)` inside text.

use egui::{Align2, Color32, FontFamily, FontId, Painter, Pos2};
use facterm_core::profile::SessionKind;

pub const HOUSE: char = '\u{e2c2}';
pub const ARROWS_LR: char = '\u{e0a0}';
pub const NETWORK: char = '\u{edde}';
pub const CHART_LINE: char = '\u{e154}';
pub const CODE: char = '\u{e1bc}';
pub const GIT_DIFF: char = '\u{e27c}';
pub const HISTORY: char = '\u{e1a0}';
pub const LOCK: char = '\u{e2fa}';
pub const LOCK_KEY: char = '\u{e2fe}';
pub const STAR: char = '\u{e46a}';
pub const MONITOR: char = '\u{e32e}';
pub const FLOPPY: char = '\u{e248}';
pub const BELL: char = '\u{e0ce}';
pub const CPU: char = '\u{e610}';
pub const IMPORT: char = '\u{e5dc}';
pub const EXPORT: char = '\u{eaf0}';
pub const GAUGE: char = '\u{e628}';
pub const SLIDERS: char = '\u{e434}';
pub const FILE_TEXT: char = '\u{e23a}';
pub const FLOW: char = '\u{e6ec}';
pub const HARD_DRIVES: char = '\u{e2a0}';
pub const HARD_DRIVE: char = '\u{e29e}';
pub const FOLDER: char = '\u{e24a}';
pub const FOLDER_SIMPLE: char = '\u{e25a}';
pub const FOLDER_PLUS: char = '\u{e25e}';
pub const ARROWS_DOWN_UP: char = '\u{e098}';
pub const SPARKLE: char = '\u{e6a2}';
pub const ROBOT: char = '\u{e762}';
pub const GEAR: char = '\u{e272}';
pub const TERMINAL: char = '\u{eae8}';
pub const PLUGS: char = '\u{eb56}';
pub const USB: char = '\u{e956}';
pub const FLASK: char = '\u{e79e}';
pub const SPLIT_H: char = '\u{e870}';
pub const SPLIT_V: char = '\u{e874}';
pub const BROADCAST: char = '\u{e0f2}';
pub const HIGHLIGHTER: char = '\u{ec76}';
pub const SEARCH: char = '\u{e30c}';
pub const ARROWS_OUT: char = '\u{e0a2}';
pub const ARROWS_IN: char = '\u{e09a}';
pub const X: char = '\u{e4f6}';
pub const PLUS: char = '\u{e3d4}';
pub const CARET_DOWN: char = '\u{e136}';
pub const CARET_RIGHT: char = '\u{e13a}';
pub const CARET_UP: char = '\u{e13c}';
pub const GRID: char = '\u{e464}';
pub const LIST: char = '\u{e2f2}';
pub const WARNING: char = '\u{e4e0}';
pub const WARNING_CIRCLE: char = '\u{e4e2}';
pub const CHECK_CIRCLE: char = '\u{e184}';
pub const CIRCLE: char = '\u{e18a}';
pub const DOTS: char = '\u{e1fe}';
pub const KEY: char = '\u{e2d6}';
pub const SHIELD: char = '\u{e40c}';
pub const DOWNLOAD: char = '\u{e20c}';
pub const UPLOAD: char = '\u{e4c0}';
pub const REFRESH: char = '\u{e036}';
pub const COPY: char = '\u{e1ca}';
pub const TRASH: char = '\u{e4a6}';
pub const PENCIL: char = '\u{e3b4}';
pub const INFO: char = '\u{e2ce}';
pub const LIGHTNING: char = '\u{e2de}';
pub const GLOBE: char = '\u{e288}';
pub const DESKTOP: char = '\u{e562}';
pub const ERASER: char = '\u{e21e}';
pub const PLUG: char = '\u{e946}';
pub const SIDEBAR: char = '\u{ec24}';
pub const TAG: char = '\u{e478}';
pub const PALETTE: char = '\u{e6c8}';
pub const EYE: char = '\u{e220}';
pub const EYE_SLASH: char = '\u{e224}';
pub const PLAY: char = '\u{e3d0}';
pub const STOP: char = '\u{e46c}';
pub const PAUSE: char = '\u{e39e}';
pub const ARROW_UP: char = '\u{e08e}';
pub const BELL_RINGING: char = '\u{e5e8}';
pub const CHECK: char = '\u{e182}';
pub const UNDO: char = '\u{e08a}';
pub const CARDS: char = '\u{e0f8}';
pub const SELECTION_ALL: char = '\u{e746}';
pub const CLIPBOARD: char = '\u{e196}';
pub const KEYBOARD: char = '\u{e2d8}';
pub const ARROW_LEFT: char = '\u{e058}';
pub const ARROW_RIGHT: char = '\u{e06c}';
pub const CARET_LEFT: char = '\u{e138}';
pub const TEXT_AA: char = '\u{e6ee}';
pub const STACK: char = '\u{e466}';

/// Every icon, by name (the coverage test checks each has a glyph).
pub const ALL: &[(&str, char)] = &[
    ("HOUSE", HOUSE),
    ("HARD_DRIVES", HARD_DRIVES),
    ("HARD_DRIVE", HARD_DRIVE),
    ("FOLDER", FOLDER),
    ("FOLDER_SIMPLE", FOLDER_SIMPLE),
    ("FOLDER_PLUS", FOLDER_PLUS),
    ("ARROWS_DOWN_UP", ARROWS_DOWN_UP),
    ("SPARKLE", SPARKLE),
    ("ROBOT", ROBOT),
    ("GEAR", GEAR),
    ("TERMINAL", TERMINAL),
    ("PLUGS", PLUGS),
    ("USB", USB),
    ("FLASK", FLASK),
    ("SPLIT_H", SPLIT_H),
    ("SPLIT_V", SPLIT_V),
    ("BROADCAST", BROADCAST),
    ("HIGHLIGHTER", HIGHLIGHTER),
    ("SEARCH", SEARCH),
    ("ARROWS_OUT", ARROWS_OUT),
    ("ARROWS_IN", ARROWS_IN),
    ("X", X),
    ("PLUS", PLUS),
    ("CARET_DOWN", CARET_DOWN),
    ("CARET_RIGHT", CARET_RIGHT),
    ("CARET_UP", CARET_UP),
    ("GRID", GRID),
    ("LIST", LIST),
    ("WARNING", WARNING),
    ("WARNING_CIRCLE", WARNING_CIRCLE),
    ("CHECK_CIRCLE", CHECK_CIRCLE),
    ("CIRCLE", CIRCLE),
    ("DOTS", DOTS),
    ("KEY", KEY),
    ("SHIELD", SHIELD),
    ("DOWNLOAD", DOWNLOAD),
    ("UPLOAD", UPLOAD),
    ("REFRESH", REFRESH),
    ("COPY", COPY),
    ("TRASH", TRASH),
    ("PENCIL", PENCIL),
    ("INFO", INFO),
    ("LIGHTNING", LIGHTNING),
    ("GLOBE", GLOBE),
    ("DESKTOP", DESKTOP),
    ("ERASER", ERASER),
    ("PLUG", PLUG),
    ("SIDEBAR", SIDEBAR),
    ("TAG", TAG),
    ("PALETTE", PALETTE),
    ("EYE", EYE),
    ("EYE_SLASH", EYE_SLASH),
    ("PLAY", PLAY),
    ("STOP", STOP),
    ("PAUSE", PAUSE),
    ("ARROW_UP", ARROW_UP),
    ("ARROW_LEFT", ARROW_LEFT),
    ("ARROW_RIGHT", ARROW_RIGHT),
    ("CARET_LEFT", CARET_LEFT),
    ("TEXT_AA", TEXT_AA),
    ("STACK", STACK),
    ("BELL", BELL),
    ("BELL_RINGING", BELL_RINGING),
    ("CHECK", CHECK),
    ("UNDO", UNDO),
    ("CARDS", CARDS),
    ("SELECTION_ALL", SELECTION_ALL),
    ("CLIPBOARD", CLIPBOARD),
    ("KEYBOARD", KEYBOARD),
];

/// The icon for a session's connection type.
pub fn for_kind(kind: &SessionKind) -> char {
    match kind {
        SessionKind::Local { .. } => TERMINAL,
        SessionKind::Ssh(_) => HARD_DRIVE,
        SessionKind::Telnet(_) => PLUGS,
        SessionKind::Serial(_) => USB,
        SessionKind::Sim { .. } => FLASK,
        SessionKind::Rdp(_) | SessionKind::Vnc(_) | SessionKind::Unsupported { .. } => DESKTOP,
        SessionKind::Web(_) => GLOBE,
    }
}

/// The Regular icon font at `size`.
pub fn font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(crate::fonts::FAMILY_ICON.into()))
}

/// An icon as rich text (for buttons and labels).
pub fn rich(icon: char, size: f32) -> egui::RichText {
    egui::RichText::new(icon.to_string()).font(font(size))
}

/// Paints `icon` (Regular weight) centred on `c`.
pub fn paint(p: &Painter, c: Pos2, icon: char, size: f32, color: Color32) {
    p.text(c, Align2::CENTER_CENTER, icon, font(size), color);
}

/// Paints `icon` in the Fill weight centred on `c`.
pub fn paint_fill(p: &Painter, c: Pos2, icon: char, size: f32, color: Color32) {
    let font = FontId::new(
        size,
        FontFamily::Name(crate::fonts::FAMILY_ICON_FILL.into()),
    );
    p.text(c, Align2::CENTER_CENTER, icon, font, color);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons_draw_from_the_icon_families() {
        let fam = |f: egui::FontId| f.family;
        assert_eq!(
            fam(font(14.0)),
            FontFamily::Name(crate::fonts::FAMILY_ICON.into())
        );
    }

    #[test]
    fn names_and_codepoints_are_unique() {
        let mut n: Vec<_> = ALL.iter().map(|(n, _)| *n).collect();
        let mut c: Vec<_> = ALL.iter().map(|(_, c)| *c).collect();
        n.sort();
        n.dedup();
        c.sort();
        c.dedup();
        assert_eq!(n.len(), ALL.len());
        assert_eq!(c.len(), ALL.len());
    }
}
