//! The egui terminal widget: renders a [`TermModel`] and turns keyboard and
//! mouse input into bytes for the session.

use crate::keys::encode_key;
pub use crate::model::CursorStyle;
use crate::model::{Link, Match, TermModel, link_at};
use crate::palette::{Palette, readable};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::color::Colors;
use alacritty_terminal::vte::ansi::{Color, CursorShape, NamedColor};
use egui::{Color32, FontFamily, FontId, Galley, Pos2, Rect, Sense, Stroke, Vec2, pos2, vec2};
use facterm_core::transport::TermSize;
use parking_lot::Mutex;
use std::sync::Arc;

pub const FAMILY_MONO: &str = "mono";
pub const FAMILY_MONO_BOLD: &str = "mono-bold";
pub const FAMILY_MONO_ITALIC: &str = "mono-italic";
pub const FAMILY_MONO_BOLD_ITALIC: &str = "mono-bold-italic";

/// Smallest pane area (px, each axis) that is laid out as a terminal.
pub const MIN_AREA_PX: f32 = 20.0;

/// Text contrast kept on light grounds, where programs' pale colours vanish,
/// and on dark ones, where only near-invisible text is rescued.
const MIN_CONTRAST_LIGHT: f32 = 4.5;
const MIN_CONTRAST_DARK: f32 = 1.6;

/// The scrollbar shows when the pointer is this close to the right edge...
const BAR_NEAR: f32 = 14.0;
/// ... and takes the clicks this close to it.
const BAR_HIT: f32 = 12.0;
const BAR_MIN_THUMB: f32 = 24.0;
/// Seconds the scrollbar stays after a scroll, then takes to fade out.
const BAR_HOLD: f64 = 0.8;
const BAR_FADE: f64 = 0.2;

const PILL_H: f32 = 26.0;
/// Seconds the pill's place keeps swallowing clicks once it is gone, so that
/// a double click on it does not reach the text underneath.
const PILL_LINGER: f64 = 0.5;

/// Terminal size for an area, or `None` when the area is too small to lay out.
pub fn grid_size(avail: Vec2, cell: Vec2) -> Option<TermSize> {
    if avail.x < MIN_AREA_PX || avail.y < MIN_AREA_PX || cell.x <= 0.0 || cell.y <= 0.0 {
        return None;
    }
    let cols = (avail.x / cell.x).floor().min(u16::MAX as f32) as u16;
    let rows = (avail.y / cell.y).floor().min(u16::MAX as f32) as u16;
    Some(
        TermSize {
            cols,
            rows,
            px_w: avail.x.min(u16::MAX as f32) as u16,
            px_h: avail.y.min(u16::MAX as f32) as u16,
        }
        .clamped(),
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseBtn {
    Left,
    Middle,
    Right,
    WheelUp,
    WheelDown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MouseReport {
    pub button: MouseBtn,
    /// 0-based cell coordinates.
    pub col: usize,
    pub row: usize,
    pub pressed: bool,
    pub mods: egui::Modifiers,
}

/// xterm mouse report. `sgr` selects SGR (1006) encoding; otherwise the legacy
/// X10 form, which cannot address columns/rows past 222 (`None`).
pub fn encode_mouse(m: MouseReport, sgr: bool) -> Option<Vec<u8>> {
    let base: u32 = match m.button {
        MouseBtn::Left => 0,
        MouseBtn::Middle => 1,
        MouseBtn::Right => 2,
        MouseBtn::WheelUp => 64,
        MouseBtn::WheelDown => 65,
    };
    let wheel = matches!(m.button, MouseBtn::WheelUp | MouseBtn::WheelDown);
    let mods = 4 * m.mods.shift as u32 + 8 * m.mods.alt as u32 + 16 * m.mods.ctrl as u32;
    if sgr {
        let suffix = if m.pressed || wheel { 'M' } else { 'm' };
        return Some(
            format!(
                "\x1b[<{};{};{}{}",
                base + mods,
                m.col + 1,
                m.row + 1,
                suffix
            )
            .into_bytes(),
        );
    }
    let code = if !m.pressed && !wheel { 3 } else { base } + mods;
    let (x, y) = (32 + m.col + 1, 32 + m.row + 1);
    if x > 255 || y > 255 {
        return None;
    }
    Some(vec![0x1b, b'[', b'M', (32 + code) as u8, x as u8, y as u8])
}

/// `a` moved towards `b` by `k` (0.0 to 1.0).
fn mix(a: Color32, b: Color32, k: f32) -> Color32 {
    let m = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * k).round() as u8;
    Color32::from_rgb(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()))
}

fn dim(c: Color32, palette: &Palette) -> Color32 {
    mix(c, palette.bg, 0.34)
}

/// Resolve a terminal colour, honouring OSC 4/10/11 overrides in `colors`.
pub fn resolve(color: Color, colors: &Colors, palette: &Palette) -> Color32 {
    let rgb = |r: alacritty_terminal::vte::ansi::Rgb| Color32::from_rgb(r.r, r.g, r.b);
    match color {
        Color::Spec(r) => rgb(r),
        Color::Indexed(i) => colors[i as usize]
            .map(rgb)
            .unwrap_or_else(|| palette.indexed(i)),
        Color::Named(n) => {
            if let Some(c) = colors[n as usize] {
                return rgb(c);
            }
            let idx = n as usize;
            match n {
                NamedColor::Foreground | NamedColor::BrightForeground => palette.fg,
                NamedColor::Background => palette.bg,
                NamedColor::Cursor => palette.cursor,
                NamedColor::DimForeground => dim(palette.fg, palette),
                _ if idx < 16 => palette.ansi[idx],
                _ => {
                    // Dim variants follow DimBlack in ANSI order.
                    let k = idx.saturating_sub(NamedColor::DimBlack as usize).min(7);
                    dim(palette.ansi[k], palette)
                }
            }
        }
    }
}

/// Foreground and background for a cell after DIM, INVERSE and HIDDEN.
pub fn cell_colors(
    fg: Color,
    bg: Color,
    flags: Flags,
    colors: &Colors,
    palette: &Palette,
) -> (Color32, Color32) {
    let mut f = resolve(fg, colors, palette);
    let mut b = resolve(bg, colors, palette);
    if flags.contains(Flags::DIM) {
        f = dim(f, palette);
    }
    if flags.contains(Flags::INVERSE) {
        std::mem::swap(&mut f, &mut b);
    }
    if flags.contains(Flags::HIDDEN) {
        f = b;
    }
    (f, b)
}

pub struct TerminalResponse {
    pub response: egui::Response,
    /// Bytes the user typed (keys, IME): the only bytes MultiExec may broadcast.
    pub input: Vec<u8>,
    /// Bytes produced by the mouse (reports, wheel arrows): this pane only.
    pub pointer: Vec<u8>,
    /// New size, when the pane's cell grid changed.
    pub resized: Option<TermSize>,
    pub bell: bool,
    /// Text a program asked to put on the clipboard (OSC 52); the app decides.
    pub clipboard: Option<String>,
    /// Text the mouse just finished selecting (see [`TerminalView::copy_on_select`]).
    pub selected: Option<String>,
    /// Link the user clicked with the command modifier held.
    pub open_link: Option<String>,
}

pub struct TerminalView<'a> {
    model: &'a Arc<Mutex<TermModel>>,
    font_size: f32,
    id: egui::Id,
    active: bool,
    grab_focus: bool,
    auto_focus: bool,
    look: Look<'a>,
    cursor: Option<(CursorStyle, Color32)>,
    copy_on_select: bool,
}

/// What is laid over the program's own colours.
#[derive(Clone, Copy, Default)]
struct Look<'a> {
    find: Option<(&'a [Match], Option<usize>)>,
    highlighter: Option<&'a facterm_core::highlight::Highlighter>,
    fade: f32,
}

/// What a pressed mouse button acts on, until it is released.
#[derive(Clone, Copy, Default, PartialEq)]
enum Grab {
    #[default]
    None,
    /// The text: selection.
    Text,
    /// The program, which was told about the press.
    Program,
    Link,
    Pill,
    /// The scrollbar, held this far below the top of its thumb.
    Bar(f32),
}

impl Grab {
    /// On something drawn over the grid.
    fn overlay(self) -> bool {
        matches!(self, Grab::Pill | Grab::Bar(_))
    }
}

#[derive(Clone, Default)]
struct ViewState {
    wheel_acc: f32,
    last_size: Option<TermSize>,
    /// Per button: primary, middle, secondary.
    grab: [Grab; 3],
    pressed_link: Option<String>,
    /// The pill just clicked, and until when its place is kept.
    pill_gone: Option<(f64, Rect)>,
    last_offset: usize,
    /// When the scrollbar was last needed.
    bar_at: Option<f64>,
}

struct CellPaint {
    col: usize,
    c: char,
    fg: Color32,
    bg: Color32,
    flags: Flags,
    /// The program left this cell in the default colour (highlight may paint it).
    default_fg: bool,
    /// Same text and ground colour: meant not to be read.
    hidden: bool,
}

/// `palette::readable` for one paint, remembering the pairs already seen (a
/// screen has a handful).
struct Readable {
    min: f32,
    seen: [(Color32, Color32, Color32); 32],
}

impl Readable {
    fn new(palette: &Palette) -> Readable {
        Readable {
            min: if palette.dark {
                MIN_CONTRAST_DARK
            } else {
                MIN_CONTRAST_LIGHT
            },
            // Never looked up: grounds are opaque.
            seen: [(
                Color32::TRANSPARENT,
                Color32::TRANSPARENT,
                Color32::TRANSPARENT,
            ); 32],
        }
    }

    fn get(&mut self, fg: Color32, bg: Color32) -> Color32 {
        let bits = |c: Color32| u32::from_le_bytes(c.to_array());
        let hash = (bits(fg) ^ bits(bg).rotate_left(13)).wrapping_mul(0x9e37_79b1);
        let slot = &mut self.seen[(hash >> 27) as usize];
        if (slot.0, slot.1) != (fg, bg) {
            *slot = (fg, bg, readable(fg, bg, self.min));
        }
        slot.2
    }
}

/// Glyphs whose colour must match a neighbouring ground exactly: box drawing,
/// blocks, and the private-use area (Powerline separators).
fn is_drawing(c: char) -> bool {
    matches!(c, '\u{2500}'..='\u{259f}' | '\u{e000}'..='\u{f8ff}')
}

/// Recolour the default-coloured cells of one row that match a rule.
fn apply_highlight(row: &mut [CellPaint], h: &facterm_core::highlight::Highlighter) {
    // Trailing blanks are not content (a very wide pane must still highlight).
    let text: String = row
        .iter()
        .map(|c| c.c)
        .collect::<String>()
        .trim_end()
        .to_string();
    for (start, end, [r, g, b]) in h.spans(&text) {
        for cell in row.iter_mut().take(end).skip(start) {
            if cell.default_fg {
                cell.fg = Color32::from_rgb(r, g, b);
            }
        }
    }
}

/// The visible rows with their final colours, one entry per glyph.
fn build_rows(model: &TermModel, look: Look) -> Vec<Vec<CellPaint>> {
    let palette = model.palette();
    let content = model.term().renderable_content();
    let offset = content.display_offset as i32;
    let grid = model.term().grid();
    let ground = ground(model);

    let mut rows: Vec<Vec<CellPaint>> = (0..grid.screen_lines())
        .map(|_| Vec::with_capacity(grid.columns()))
        .collect();
    for item in content.display_iter {
        let c = item.cell;
        if c.flags
            .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
        {
            continue;
        }
        let Some(row) = usize::try_from(item.point.line.0 + offset)
            .ok()
            .and_then(|r| rows.get_mut(r))
        else {
            continue;
        };
        let (mut fg, mut bg) = cell_colors(c.fg, c.bg, c.flags, content.colors, &palette);
        let mut hidden = fg == bg;
        let mut default_fg = matches!(
            c.fg,
            Color::Named(NamedColor::Foreground | NamedColor::BrightForeground)
        ) && !c
            .flags
            .intersects(Flags::INVERSE | Flags::DIM | Flags::HIDDEN);
        if content.selection.is_some_and(|s| s.contains(item.point)) {
            bg = palette.selection;
            fg = palette.fg;
            default_fg = false;
            hidden = false;
        }
        row.push(CellPaint {
            col: item.point.column.0,
            c: c.c,
            fg,
            bg,
            flags: c.flags,
            default_fg,
            hidden,
        });
    }
    if let Some(h) = look.highlighter
        && !model.mode().alt_screen
    {
        for row in rows.iter_mut() {
            apply_highlight(row, h);
        }
    }
    if let Some((matches, active)) = look.find {
        for (i, m) in matches.iter().enumerate() {
            let Some(row) = usize::try_from(m.line + offset)
                .ok()
                .and_then(|r| rows.get_mut(r))
            else {
                continue;
            };
            let bg = if Some(i) == active {
                palette.find_active
            } else {
                palette.find_match
            };
            for cell in row.iter_mut() {
                if (m.col_start..m.col_end).contains(&cell.col) {
                    cell.bg = bg;
                }
            }
        }
    }

    let mut readable = Readable::new(&palette);
    for cell in rows.iter_mut().flatten() {
        if cell.hidden {
            cell.fg = cell.bg;
            continue;
        }
        if !is_drawing(cell.c) {
            cell.fg = readable.get(cell.fg, cell.bg);
        }
        if look.fade > 0.0 {
            cell.fg = mix(cell.fg, ground, look.fade);
        }
    }
    rows
}

/// The colour behind the whole terminal (the program may change it, OSC 11).
fn ground(model: &TermModel) -> Color32 {
    resolve(
        Color::Named(NamedColor::Background),
        model.term().colors(),
        &model.palette(),
    )
}

/// Where and how large a grid is painted.
struct Canvas<'a> {
    painter: &'a egui::Painter,
    origin: Pos2,
    cell: Vec2,
    /// Regular, bold, italic, bold italic.
    fonts: [FontId; 4],
}

impl<'a> Canvas<'a> {
    fn new(painter: &'a egui::Painter, origin: Pos2, cell: Vec2, font_size: f32) -> Self {
        let font = |family: &str| FontId::new(font_size, FontFamily::Name(family.into()));
        Canvas {
            painter,
            origin,
            cell,
            fonts: [
                font(FAMILY_MONO),
                font(FAMILY_MONO_BOLD),
                font(FAMILY_MONO_ITALIC),
                font(FAMILY_MONO_BOLD_ITALIC),
            ],
        }
    }

    fn at(&self, col: usize, row: usize) -> Pos2 {
        self.origin + vec2(col as f32 * self.cell.x, row as f32 * self.cell.y)
    }

    fn width(&self, flags: Flags) -> f32 {
        if flags.contains(Flags::WIDE_CHAR) {
            2.0 * self.cell.x
        } else {
            self.cell.x
        }
    }

    fn text(&self, pos: Pos2, text: String, flags: Flags, color: Color32) {
        let font =
            flags.contains(Flags::BOLD) as usize + 2 * flags.contains(Flags::ITALIC) as usize;
        let galley = self
            .painter
            .layout_no_wrap(text, self.fonts[font].clone(), color);
        self.painter.galley(pos, galley, color);
    }

    fn rows(&self, rows: &[Vec<CellPaint>], ground: Color32) {
        let clip = self.painter.clip_rect();
        let seen = |row: usize| {
            let y = self.at(0, row).y;
            y < clip.bottom() && y + self.cell.y > clip.top()
        };
        let rows = || rows.iter().enumerate().filter(|(row, _)| seen(*row));

        // All the grounds first: a glyph may stick out of its cell.
        for (row, cells) in rows() {
            for cp in cells.iter().filter(|c| c.bg != ground) {
                let size = vec2(self.width(cp.flags) + 0.5, self.cell.y + 0.5);
                self.painter.rect_filled(
                    Rect::from_min_size(self.at(cp.col, row), size),
                    0.0,
                    cp.bg,
                );
            }
        }

        // ASCII runs of one style in one call (monospace keeps alignment);
        // every other glyph is placed at its own cell.
        let style_mask = Flags::BOLD | Flags::ITALIC;
        let ascii = |c: char| c.is_ascii() && !c.is_ascii_control();
        for (row, cells) in rows() {
            let mut i = 0;
            while i < cells.len() {
                let start = &cells[i];
                if !ascii(start.c) {
                    if !start.c.is_control() {
                        self.text(
                            self.at(start.col, row),
                            start.c.to_string(),
                            start.flags,
                            start.fg,
                        );
                    }
                    i += 1;
                    continue;
                }
                let len = cells[i..]
                    .iter()
                    .enumerate()
                    .take_while(|(k, c)| {
                        ascii(c.c)
                            && c.col == start.col + k
                            && c.fg == start.fg
                            && (c.flags & style_mask) == (start.flags & style_mask)
                    })
                    .count();
                let run = &cells[i..i + len];
                if let Some(last) = run.iter().rposition(|c| c.c != ' ') {
                    self.text(
                        self.at(start.col, row),
                        run[..=last].iter().map(|c| c.c).collect(),
                        start.flags,
                        start.fg,
                    );
                }
                i += len;
            }
            // Decorations.
            for cp in cells {
                let line = |dy: f32| {
                    let from = self.at(cp.col, row) + vec2(0.0, dy);
                    self.painter.line_segment(
                        [from, from + vec2(self.width(cp.flags), 0.0)],
                        Stroke::new(1.0, cp.fg),
                    );
                };
                if cp.flags.intersects(Flags::ALL_UNDERLINES) {
                    line(self.cell.y - 1.5);
                }
                if cp.flags.contains(Flags::STRIKEOUT) {
                    line(self.cell.y * 0.55);
                }
            }
        }
    }

    fn cursor(&self, model: &TermModel, color: Color32, focused: bool) {
        let term = model.term();
        let cursor = term.renderable_content().cursor;
        let row = cursor.point.line.0 + model.display_offset() as i32;
        if cursor.shape == CursorShape::Hidden || row < 0 || row as usize >= term.screen_lines() {
            return;
        }
        let under = &term.grid()[cursor.point];
        let at = self.at(cursor.point.column.0, row as usize);
        let size = vec2(self.width(under.flags), self.cell.y);
        let block = Rect::from_min_size(at, size);
        let faded = if focused {
            color
        } else {
            color.gamma_multiply(0.45)
        };
        match model.cursor_shape() {
            CursorShape::Beam => {
                let bar = Rect::from_min_size(at, vec2(2.0f32.min(size.x), size.y));
                self.painter.rect_filled(bar, 0.0, faded);
            }
            CursorShape::Underline => {
                let line = Rect::from_min_max(pos2(at.x, block.bottom() - 2.0), block.max);
                self.painter.rect_filled(line, 0.0, faded);
            }
            _ if focused => {
                self.painter.rect_filled(block, 0.0, color);
                if under.c != ' ' && !under.c.is_control() && !under.flags.contains(Flags::HIDDEN) {
                    let fg = readable(ground(model), color, MIN_CONTRAST_LIGHT);
                    self.text(at, under.c.to_string(), under.flags, fg);
                }
            }
            _ => {
                self.painter.rect_stroke(
                    block.shrink(0.5),
                    0.0,
                    Stroke::new(1.0, color),
                    egui::StrokeKind::Inside,
                );
            }
        }
    }
}

/// The cursor's colour: the program's (OSC 12), else `user`.
fn cursor_color(model: &TermModel, user: Color32) -> Color32 {
    model.term().colors()[NamedColor::Cursor]
        .map(|c| Color32::from_rgb(c.r, c.g, c.b))
        .unwrap_or(user)
}

/// Paint the visible screen scaled to the width of `rect`, without any
/// interaction. When it is too tall, the part holding the cursor shows.
pub fn paint_preview(painter: &egui::Painter, model: &TermModel, rect: Rect) {
    if !rect.is_finite() || !rect.is_positive() {
        return;
    }
    const LARGEST: f32 = 7.0;
    const SMALLEST: f32 = 1.5;
    let painter = painter.with_clip_rect(painter.clip_rect().intersect(rect));
    let ground = ground(model);
    painter.rect_filled(rect, 0.0, ground);

    let grid = model.term().grid();
    let ctx = painter.ctx();
    let widest = TerminalView::cell_size(ctx, LARGEST).x * grid.columns() as f32;
    let font_size = (LARGEST * rect.width() / widest).clamp(SMALLEST, LARGEST);
    let cell = TerminalView::cell_size(ctx, font_size);

    let rows = build_rows(model, Look::default());
    let cursor = usize::try_from(grid.cursor.point.line.0 + model.display_offset() as i32)
        .ok()
        .filter(|row| *row < rows.len());
    let used = rows
        .iter()
        .rposition(|cells| cells.iter().any(|c| c.c != ' ' || c.bg != ground))
        .max(cursor)
        .map_or(0, |last| last + 1);
    let mut hidden = (used as f32 * cell.y - rect.height()).max(0.0);
    if let Some(row) = cursor {
        hidden = hidden.min(row as f32 * cell.y);
    }
    let canvas = Canvas::new(&painter, rect.min - vec2(0.0, hidden), cell, font_size);
    canvas.rows(&rows, ground);
    canvas.cursor(model, cursor_color(model, model.palette().cursor), true);
}

/// The scrollbar's geometry.
#[derive(Clone, Copy)]
struct Bar {
    track: Rect,
    thumb_h: f32,
    history: usize,
    rows: usize,
}

impl Bar {
    fn new(area: Rect, model: &TermModel) -> Option<Bar> {
        let history = model.term().history_size();
        let track = area.shrink(2.0);
        if history == 0 || model.mode().alt_screen || track.height() < 2.0 * BAR_MIN_THUMB {
            return None;
        }
        let rows = model.term().screen_lines();
        let share = rows as f32 / (history + rows) as f32;
        Some(Bar {
            track,
            thumb_h: (track.height() * share).max(BAR_MIN_THUMB),
            history,
            rows,
        })
    }

    fn thumb_top(&self, offset: usize) -> f32 {
        let above = (self.history - offset.min(self.history)) as f32 / self.history as f32;
        self.track.top() + above * (self.track.height() - self.thumb_h)
    }

    /// The display offset that puts the top of the thumb at `y`.
    fn offset_at(&self, y: f32) -> i32 {
        let above = (y - self.track.top()) / (self.track.height() - self.thumb_h);
        ((1.0 - above.clamp(0.0, 1.0)) * self.history as f32).round() as i32
    }

    fn near(&self, p: Pos2, distance: f32) -> bool {
        p.x >= self.track.right() + 2.0 - distance
    }

    fn paint(
        &self,
        painter: &egui::Painter,
        palette: &Palette,
        offset: usize,
        hot: bool,
        alpha: f32,
    ) {
        let (width, strength) = if hot { (9.0, 0.5) } else { (6.0, 0.3) };
        let thumb = Rect::from_min_size(
            pos2(self.track.right() - width, self.thumb_top(offset)),
            vec2(width, self.thumb_h),
        );
        let color = palette.fg.gamma_multiply(strength * alpha);
        painter.rect_filled(thumb, width / 2.0, color);
    }

    /// Small marks where the find matches are.
    fn paint_ticks(
        &self,
        painter: &egui::Painter,
        palette: &Palette,
        matches: &[Match],
        active: Option<usize>,
    ) {
        let total = (self.history + self.rows) as f32;
        let tick = |m: &Match, color: Color32| {
            let share = ((m.line + self.history as i32) as f32 / total).clamp(0.0, 1.0);
            let y = (self.track.top() + share * (self.track.height() - 2.0)).round();
            let r = Rect::from_min_size(pos2(self.track.right() - 6.0, y), vec2(6.0, 2.0));
            (y, r, color)
        };
        // Matches come in order: one mark per pixel is enough.
        let mut last = f32::NEG_INFINITY;
        for m in matches {
            let (y, r, color) = tick(m, palette.find_active);
            if y - last >= 2.0 {
                painter.rect_filled(r, 1.0, color);
                last = y;
            }
        }
        if let Some(m) = active.and_then(|i| matches.get(i)) {
            let (_, r, color) = tick(m, palette.fg);
            painter.rect_filled(r, 1.0, color);
        }
    }
}

/// The "back to bottom" pill, while the view is scrolled back.
fn pill(
    painter: &egui::Painter,
    model: &TermModel,
    area: Rect,
    new_lines: usize,
) -> Option<(Rect, Arc<Galley>)> {
    if model.display_offset() == 0 || model.mode().alt_screen {
        return None;
    }
    let text = match new_lines {
        0 => "↓  Back to bottom".to_string(),
        1 => "↓  1 new line".to_string(),
        n => format!("↓  {n} new lines"),
    };
    let galley = painter.layout_no_wrap(text, FontId::proportional(12.0), model.palette().fg);
    let size = vec2(galley.size().x + 24.0, PILL_H);
    if area.width() < size.x + 2.0 * BAR_NEAR || area.height() < 3.0 * PILL_H {
        return None;
    }
    let center = pos2(area.center().x, area.bottom() - 12.0 - PILL_H / 2.0);
    Some((Rect::from_center_size(center, size), galley))
}

impl<'a> TerminalView<'a> {
    /// `id` must be stable per pane. `active` = this is the focused pane of the
    /// visible tab (it then takes keyboard focus).
    pub fn new(
        model: &'a Arc<Mutex<TermModel>>,
        font_size: f32,
        id: egui::Id,
        active: bool,
    ) -> Self {
        TerminalView {
            model,
            font_size,
            id,
            active,
            grab_focus: false,
            auto_focus: true,
            look: Look::default(),
            cursor: None,
            copy_on_select: false,
        }
    }

    /// Move the text (not the grounds) towards the background by `k` (0.0 to
    /// 1.0), for panes that are not in use.
    pub fn fade(mut self, k: f32) -> Self {
        self.look.fade = k.clamp(0.0, 1.0);
        self
    }

    /// The cursor's shape and colour while the program has not set its own.
    pub fn cursor(mut self, style: CursorStyle, color: Color32) -> Self {
        self.cursor = Some((style, color));
        self
    }

    /// Return the text the mouse selects as [`TerminalResponse::selected`].
    pub fn copy_on_select(mut self, on: bool) -> Self {
        self.copy_on_select = on;
        self
    }

    /// Take keyboard focus this frame (e.g. after focus moved here by a shortcut).
    pub fn grab_focus(mut self, grab: bool) -> Self {
        self.grab_focus = grab;
        self
    }

    /// Whether the active pane takes keyboard focus when nothing has it
    /// (false while another list owns the keyboard).
    pub fn auto_focus(mut self, auto: bool) -> Self {
        self.auto_focus = auto;
        self
    }

    /// Colour keywords in default-coloured text (never on the alternate screen).
    pub fn highlighter(mut self, h: Option<&'a facterm_core::highlight::Highlighter>) -> Self {
        self.look.highlighter = h;
        self
    }

    pub fn find_highlights(mut self, matches: &'a [Match], active: Option<usize>) -> Self {
        self.look.find = Some((matches, active));
        self
    }

    pub fn cell_size(ctx: &egui::Context, font_size: f32) -> Vec2 {
        let font = FontId::new(font_size, FontFamily::Name(FAMILY_MONO.into()));
        ctx.fonts_mut(|f| vec2(f.glyph_width(&font, 'M'), f.row_height(&font)))
    }

    pub fn show(self, ui: &mut egui::Ui) -> TerminalResponse {
        let rect = ui.available_rect_before_wrap();
        let response = ui.interact(rect, self.id, Sense::click_and_drag());
        ui.advance_cursor_after_rect(rect);
        let cell = Self::cell_size(ui.ctx(), self.font_size);
        let mut st: ViewState = ui.data(|d| d.get_temp(self.id)).unwrap_or_default();
        let mut input = Vec::new();
        let mut pointer = Vec::new();
        let mut selected = None;
        let mut open_link = None;

        // Under a modal dialog the keys are for the dialog, even though egui
        // leaves the focus where it was.
        let layer = ui.layer_id();
        let reachable = ui.memory(|m| m.allows_interaction(layer));
        if self.active
            && self.auto_focus
            && reachable
            && !response.has_focus()
            && ui.memory(|m| m.focused().is_none())
        {
            response.request_focus();
        }
        if self.grab_focus
            || response.clicked()
            || response.drag_started()
            || response.secondary_clicked()
        {
            response.request_focus();
        }
        let focused = reachable && response.has_focus();
        if focused {
            ui.memory_mut(|m| {
                m.set_focus_lock_filter(
                    self.id,
                    egui::EventFilter {
                        tab: true,
                        horizontal_arrows: true,
                        vertical_arrows: true,
                        escape: true,
                    },
                )
            });
        }

        let mut model = self.model.lock();
        if let Some((style, _)) = self.cursor {
            model.set_cursor_style(style);
        }

        // Resize to the area.
        let resized = grid_size(rect.size(), cell).filter(|s| {
            let changed = st
                .last_size
                .map(|l| (l.cols, l.rows) != (s.cols, s.rows))
                .unwrap_or(true);
            changed || model.size().cols != s.cols || model.size().rows != s.rows
        });
        if let Some(s) = resized {
            model.resize(s);
            st.last_size = Some(s);
        }

        let mode = model.mode();
        let cols = model.term().grid().columns();
        let rows = model.term().grid().screen_lines();
        let origin = rect.min;
        let cell_at = |p: Pos2| -> (usize, usize, Side) {
            let x = ((p.x - origin.x) / cell.x).max(0.0);
            let y = ((p.y - origin.y) / cell.y).max(0.0);
            let col = (x.floor() as usize).min(cols.saturating_sub(1));
            let row = (y.floor() as usize).min(rows.saturating_sub(1));
            let side = if x.fract() < 0.5 {
                Side::Left
            } else {
                Side::Right
            };
            (col, row, side)
        };
        let to_point = |model: &TermModel, col: usize, row: usize| {
            Point::new(
                Line(row as i32 - model.display_offset() as i32),
                Column(col),
            )
        };
        let sgr = model
            .term()
            .mode()
            .contains(alacritty_terminal::term::TermMode::SGR_MOUSE);
        let shift = ui.input(|i| i.modifiers.shift);
        let report_mouse = mode.mouse_reporting && !shift;
        let (now, primary_down) = ui.input(|i| (i.time, i.pointer.primary_down()));

        let new_lines = if mode.alt_screen {
            0
        } else {
            model.unseen_lines()
        };

        // What is drawn over the grid takes the pointer first.
        let painter = ui.painter_at(rect);
        let bar = Bar::new(rect, &model);
        let pill_rect = pill(&painter, &model, rect, new_lines).map(|(r, _)| r);
        st.pill_gone = st.pill_gone.filter(|(until, _)| now < *until);
        let pill_gone = st.pill_gone.map(|(_, r)| r);
        let overlay_at = |p: Pos2, offset: usize| {
            if pill_rect.or(pill_gone).is_some_and(|r| r.contains(p)) {
                return Grab::Pill;
            }
            match bar.filter(|b| b.near(p, BAR_HIT)) {
                Some(b) => {
                    let held = p.y - b.thumb_top(offset);
                    if (0.0..=b.thumb_h).contains(&held) {
                        Grab::Bar(held)
                    } else {
                        Grab::Bar(b.thumb_h / 2.0)
                    }
                }
                None => Grab::None,
            }
        };
        let drag_bar = |model: &mut TermModel, y: f32, held: f32| {
            if let Some(b) = bar {
                model.scroll(b.offset_at(y - held) - model.display_offset() as i32);
            }
        };

        // Mouse: selection, or reports to the application.
        let on_us = response.contains_pointer() || response.is_pointer_button_down_on();
        let mut events = Vec::new();
        if on_us || focused {
            events = ui.input(|i| i.events.clone());
        }
        for ev in &events {
            match ev {
                egui::Event::PointerMoved(pos) if primary_down => {
                    if let Grab::Bar(held) = st.grab[0] {
                        drag_bar(&mut model, pos.y, held);
                    }
                }
                egui::Event::PointerButton {
                    pos,
                    button,
                    pressed,
                    modifiers,
                } => {
                    let (index, btn) = match button {
                        egui::PointerButton::Primary => (0, MouseBtn::Left),
                        egui::PointerButton::Middle => (1, MouseBtn::Middle),
                        egui::PointerButton::Secondary => (2, MouseBtn::Right),
                        _ => continue,
                    };
                    let (col, row, _) = cell_at(*pos);
                    if *pressed {
                        let link = (index == 0 && modifiers.command)
                            .then(|| link_at(&model, col, row))
                            .flatten();
                        st.grab[index] = if !on_us || !rect.contains(*pos) {
                            Grab::None
                        } else {
                            match overlay_at(*pos, model.display_offset()) {
                                Grab::None if link.is_some() => Grab::Link,
                                Grab::None if report_mouse => Grab::Program,
                                Grab::None => Grab::Text,
                                over => over,
                            }
                        };
                        match st.grab[index] {
                            Grab::Link => st.pressed_link = link.map(|l| l.url),
                            Grab::Bar(held) if index == 0 => {
                                drag_bar(&mut model, pos.y, held);
                            }
                            _ => {}
                        }
                    }
                    // The program hears about a release only if it knows of
                    // the press, and still listens: after it ended, the
                    // report would be typed into the shell.
                    if st.grab[index] != Grab::Program || !mode.mouse_reporting {
                        continue;
                    }
                    if let Some(b) = encode_mouse(
                        MouseReport {
                            button: btn,
                            col,
                            row,
                            pressed: *pressed,
                            mods: *modifiers,
                        },
                        sgr,
                    ) {
                        pointer.extend(b);
                    }
                }
                egui::Event::MouseWheel { unit, delta, .. } if response.hovered() => {
                    let lines = match unit {
                        egui::MouseWheelUnit::Line => delta.y,
                        egui::MouseWheelUnit::Point => delta.y / cell.y,
                        egui::MouseWheelUnit::Page => delta.y * rows as f32,
                    };
                    st.wheel_acc += lines;
                    let whole = st.wheel_acc.trunc() as i32;
                    st.wheel_acc -= whole as f32;
                    if whole != 0 {
                        let pos = ui.input(|i| i.pointer.hover_pos()).unwrap_or(origin);
                        if overlay_at(pos, model.display_offset()).overlay() {
                            model.scroll(whole);
                        } else if report_mouse {
                            let (col, row, _) = cell_at(pos);
                            let button = if whole > 0 {
                                MouseBtn::WheelUp
                            } else {
                                MouseBtn::WheelDown
                            };
                            for _ in 0..whole.unsigned_abs().min(10) {
                                if let Some(b) = encode_mouse(
                                    MouseReport {
                                        button,
                                        col,
                                        row,
                                        pressed: true,
                                        mods: Default::default(),
                                    },
                                    sgr,
                                ) {
                                    pointer.extend(b);
                                }
                            }
                        } else if mode.alt_screen {
                            let key = if whole > 0 {
                                egui::Key::ArrowUp
                            } else {
                                egui::Key::ArrowDown
                            };
                            for _ in 0..whole.unsigned_abs().min(10) {
                                pointer.extend(
                                    encode_key(key, egui::Modifiers::NONE, mode)
                                        .unwrap_or_default(),
                                );
                            }
                        } else {
                            model.scroll(whole);
                        }
                    }
                }
                _ => {}
            }
        }

        let clicked = response.clicked_by(egui::PointerButton::Primary);
        let repeated = response.double_clicked() || response.triple_clicked();
        match st.grab[0] {
            Grab::Pill if clicked => {
                model.scroll_to_bottom();
                st.pill_gone = pill_rect.map(|r| (now + PILL_LINGER, r)).or(st.pill_gone);
            }
            Grab::Link if clicked && !repeated => open_link = st.pressed_link.take(),
            _ => {}
        }
        // A press this view did not see counts as one on the text.
        let on_text = match st.grab[0] {
            Grab::Text => true,
            Grab::None => !report_mouse,
            _ => false,
        };
        if on_text {
            let started = response.drag_started_by(egui::PointerButton::Primary);
            let stopped = response.drag_stopped_by(egui::PointerButton::Primary);
            if repeated {
                if let Some(p) = response.interact_pointer_pos() {
                    let (col, row, side) = cell_at(p);
                    let ty = if response.triple_clicked() {
                        SelectionType::Lines
                    } else {
                        SelectionType::Semantic
                    };
                    let point = to_point(&model, col, row);
                    let mut sel = Selection::new(ty, point, side);
                    sel.update(point, side);
                    model.term_mut().selection = Some(sel);
                }
            } else if started || stopped || response.dragged_by(egui::PointerButton::Primary) {
                let pos = response.interact_pointer_pos();
                // The drag is only known once the pointer has moved: start
                // from where the button went down.
                if started && let Some(p) = ui.input(|i| i.pointer.press_origin()).or(pos) {
                    let (col, row, side) = cell_at(p);
                    let point = to_point(&model, col, row);
                    model.term_mut().selection =
                        Some(Selection::new(SelectionType::Simple, point, side));
                }
                if let Some(p) = pos {
                    // Auto-scroll when dragging past the top or bottom edge.
                    if p.y < rect.top() {
                        model.scroll(1);
                    } else if p.y > rect.bottom() {
                        model.scroll(-1);
                    }
                    let (col, row, side) = cell_at(p);
                    let point = to_point(&model, col, row);
                    if let Some(sel) = model.term_mut().selection.as_mut() {
                        sel.update(point, side);
                    }
                }
            } else if clicked {
                model.term_mut().selection = None;
            }
            if self.copy_on_select && (repeated || stopped) {
                selected = selection_text(&model);
            }
        }
        let dragging_bar = primary_down && matches!(st.grab[0], Grab::Bar(_));
        let selecting = primary_down && st.grab[0] == Grab::Text;
        if !primary_down {
            st.grab[0] = Grab::None;
        }

        // Keyboard.
        if focused {
            let typed = crate::keys::keyboard_bytes(&events, mode, crate::keys::ALT_IS_META);
            let typed_any = !typed.is_empty();
            input.extend(typed);
            if typed_any {
                model.scroll_to_bottom();
                model.term_mut().selection = None;
            }
        }

        let bell = model.take_bell();
        let clipboard = model.take_clipboard();

        // What the pointer is over.
        let offset = model.display_offset();
        let hover = response.hover_pos();
        let over = hover.map_or(Grab::None, |p| overlay_at(p, offset));
        let command = ui.input(|i| i.modifiers.command);
        let link = hover
            .filter(|_| !over.overlay() && !selecting && !dragging_bar)
            .and_then(|p| {
                let (col, row, _) = cell_at(p);
                let declared = model.term().grid()[to_point(&model, col, row)].hyperlink();
                (command || declared.is_some())
                    .then(|| link_at(&model, col, row))
                    .flatten()
            });

        self.paint(&painter, &model, rect, cell, focused);
        if command && let Some(link) = &link {
            underline(&painter, &model, link, origin, cell);
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }

        let palette = model.palette();
        if let Some(bar) = bar {
            let hot = dragging_bar || matches!(over, Grab::Bar(_));
            let find = self.look.find.filter(|(m, _)| !m.is_empty());
            let moved = dragging_bar || offset != 0 || offset != st.last_offset;
            let near = find.is_some() || hover.is_some_and(|p| bar.near(p, BAR_NEAR));
            if moved {
                st.bar_at = Some(now);
            } else if near {
                // Shown for as long as this lasts, not after.
                let faded_from = now - BAR_HOLD;
                st.bar_at = Some(st.bar_at.map_or(faded_from, |t| t.max(faded_from)));
            }
            let idle = st.bar_at.map_or(f64::INFINITY, |t| now - t - BAR_HOLD);
            let alpha = if near {
                1.0
            } else {
                1.0 - (idle.max(0.0) / BAR_FADE).min(1.0) as f32
            };
            if alpha > 0.0 {
                bar.paint(&painter, &palette, offset, hot, alpha);
            }
            // Wake up for the fade only: at rest nothing is repainted.
            if alpha > 0.0 && !near && !dragging_bar && offset == 0 {
                let wait = std::time::Duration::from_secs_f64((-idle).max(0.0));
                ui.ctx().request_repaint_after(wait);
            }
            if let Some((matches, active)) = find {
                bar.paint_ticks(&painter, &palette, matches, active);
            }
        }
        st.last_offset = offset;

        if let Some((r, galley)) = pill(&painter, &model, rect, new_lines) {
            let hot = over == Grab::Pill;
            let ground = mix(palette.bg, palette.fg, if hot { 0.2 } else { 0.1 });
            let edge = Stroke::new(1.0, mix(palette.bg, palette.fg, 0.25));
            painter.rect(r, PILL_H / 2.0, ground, edge, egui::StrokeKind::Inside);
            painter.galley(r.center() - galley.size() / 2.0, galley, palette.fg);
            if hot {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
        }
        drop(model);
        ui.data_mut(|d| d.insert_temp(self.id, st));

        let response = match link {
            Some(l) if l.declared => response.on_hover_text_at_pointer(l.url),
            _ => response,
        };

        if focused {
            let cursor_rect = Rect::from_min_size(rect.min, cell);
            ui.ctx().output_mut(|o| {
                o.ime = Some(egui::output::IMEOutput {
                    rect,
                    cursor_rect,
                    purpose: Default::default(),
                    should_interrupt_composition: false,
                });
            });
        }

        TerminalResponse {
            response,
            input,
            pointer,
            resized,
            bell,
            clipboard,
            selected,
            open_link,
        }
    }

    fn paint(
        &self,
        painter: &egui::Painter,
        model: &TermModel,
        rect: Rect,
        cell: Vec2,
        focused: bool,
    ) {
        let ground = ground(model);
        painter.rect_filled(rect, 0.0, ground);
        let canvas = Canvas::new(painter, rect.min, cell, self.font_size);
        canvas.rows(&build_rows(model, self.look), ground);
        let user = self.cursor.map_or(model.palette().cursor, |(_, c)| c);
        canvas.cursor(model, cursor_color(model, user), focused);
    }
}

fn underline(painter: &egui::Painter, model: &TermModel, link: &Link, origin: Pos2, cell: Vec2) {
    let offset = model.display_offset() as i32;
    let stroke = Stroke::new(1.0, model.palette().fg);
    for s in &link.spans {
        let y = origin.y + (s.line + offset + 1) as f32 * cell.y - 1.5;
        let x = |col: usize| origin.x + col as f32 * cell.x;
        painter.line_segment([pos2(x(s.col_start), y), pos2(x(s.col_end), y)], stroke);
    }
}

/// The selected text of a model, if any.
pub fn selection_text(model: &TermModel) -> Option<String> {
    model.term().selection_to_string().filter(|s| !s.is_empty())
}

/// Select the whole buffer.
pub fn select_all(model: &mut TermModel) {
    let g = model.term().grid();
    let (top, bottom, last) = (g.topmost_line(), g.bottommost_line(), g.last_column());
    let mut sel = Selection::new(
        SelectionType::Simple,
        Point::new(top, Column(0)),
        Side::Left,
    );
    sel.update(Point::new(bottom, last), Side::Right);
    model.term_mut().selection = Some(sel);
}

/// Clear the scrollback and the screen above the cursor line, keeping the
/// cursor line (usually the prompt) at the top. In full-screen apps only the
/// screen is cleared.
pub fn clear(model: &mut TermModel) {
    if model.mode().alt_screen {
        model.feed(b"\x1b[H\x1b[2J");
        return;
    }
    model.scroll_to_bottom();
    let row = model.term().grid().cursor.point.line.0;
    if row > 0 {
        // Scroll the cursor line to the top (content moves into history), move
        // the cursor up with it, then drop the history.
        model.feed(format!("\x1b[{row}S\x1b[{row}A").as_bytes());
    }
    model.feed(b"\x1b[3J");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::SCROLLBACK;
    use crate::palette::{DARK, LIGHT, contrast};
    use alacritty_terminal::term::cell::Flags;
    use alacritty_terminal::vte::ansi::{Color, NamedColor, Rgb};
    use egui::vec2;

    fn focused_after_frame(auto: bool) -> bool {
        let ctx = egui::Context::default();
        let model = Arc::new(Mutex::new(TermModel::new(TermSize::new(80, 24))));
        let id = egui::Id::unique("term-focus-test");
        for _ in 0..2 {
            let mut out = ctx.run_ui(Default::default(), |ui| {
                TerminalView::new(&model, 13.0, id, true)
                    .auto_focus(auto)
                    .show(ui);
            });
            out.textures_delta.clear();
        }
        ctx.memory(|m| m.focused()) == Some(id)
    }

    #[test]
    fn wide_rows_are_still_highlighted() {
        // A 450-column pane: the trailing blanks must not count as line length.
        let mut row: Vec<CellPaint> = format!("error{}", " ".repeat(445))
            .chars()
            .map(|c| CellPaint {
                col: 0,
                c,
                fg: DARK.fg,
                bg: DARK.bg,
                flags: Flags::empty(),
                default_fg: true,
                hidden: false,
            })
            .collect();
        let h = facterm_core::highlight::Highlighter::new(
            facterm_core::highlight::Scheme::Default,
            &[],
        )
        .unwrap();
        apply_highlight(&mut row, &h);
        assert_ne!(row[0].fg, DARK.fg);
    }

    #[test]
    fn wheel_arrows_are_pointer_bytes_not_typed_input() {
        // In the alternate screen (less, man) the wheel becomes arrow keys.
        // Those must never look like typing (MultiExec would broadcast them).
        let ctx = egui::Context::default();
        let model = Arc::new(Mutex::new(TermModel::new(TermSize::new(80, 24))));
        model.lock().feed(b"\x1b[?1049h");
        let id = egui::Id::unique("term-wheel-test");
        let mut last = None;
        for frame in 0..3 {
            let mut raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800.0, 600.0),
                )),
                ..Default::default()
            };
            raw.events
                .push(egui::Event::PointerMoved(egui::pos2(100.0, 100.0)));
            if frame == 2 {
                raw.events.push(egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Line,
                    delta: egui::vec2(0.0, 3.0),
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Wheel,
                    modifiers: egui::Modifiers::NONE,
                });
            }
            let mut out = ctx.run_ui(raw, |ui| {
                last = Some(TerminalView::new(&model, 13.0, id, true).show(ui));
            });
            out.textures_delta.clear();
        }
        let r = last.unwrap();
        assert!(r.input.is_empty(), "typed input: {:?}", r.input);
        assert_eq!(r.pointer, b"\x1b[A\x1b[A\x1b[A".to_vec());
    }

    #[test]
    fn active_terminal_takes_free_focus_unless_told_not_to() {
        assert!(focused_after_frame(true));
        // While a sidebar or explorer list owns the keyboard, the terminal
        // must not grab focus back.
        assert!(!focused_after_frame(false));
    }

    #[test]
    fn highlight_skips_coloured_cells() {
        let mk = |c: char, default_fg: bool| CellPaint {
            col: 0,
            c,
            fg: if default_fg { DARK.fg } else { Color32::RED },
            bg: DARK.bg,
            flags: Flags::empty(),
            default_fg,
            hidden: false,
        };
        // "error" where the 2nd letter already has a colour from the program.
        let mut row: Vec<CellPaint> = "x error"
            .chars()
            .enumerate()
            .map(|(i, c)| mk(c, i != 3))
            .collect();
        let h = facterm_core::highlight::Highlighter::new(
            facterm_core::highlight::Scheme::Default,
            &[],
        )
        .unwrap();
        apply_highlight(&mut row, &h);
        let red = Color32::from_rgb(0xe5, 0x76, 0x6d);
        assert_eq!(row[0].fg, DARK.fg, "outside the match");
        assert_eq!(row[2].fg, red);
        assert_eq!(row[3].fg, Color32::RED, "program colour wins");
        assert_eq!(row[6].fg, red);
    }

    #[test]
    fn grid_size_from_pixels() {
        let s = grid_size(vec2(800.0, 400.0), vec2(8.0, 16.0)).unwrap();
        assert_eq!((s.cols, s.rows), (100, 25));
        assert_eq!((s.px_w, s.px_h), (800, 400));
    }

    #[test]
    fn grid_size_skips_tiny_areas() {
        assert!(grid_size(vec2(19.0, 400.0), vec2(8.0, 16.0)).is_none());
        assert!(grid_size(vec2(400.0, 0.0), vec2(8.0, 16.0)).is_none());
        assert!(grid_size(vec2(400.0, 400.0), vec2(0.0, 16.0)).is_none());
    }

    #[test]
    fn grid_size_never_below_minimum() {
        let s = grid_size(vec2(20.0, 20.0), vec2(16.0, 32.0)).unwrap();
        assert!(s.cols >= 2 && s.rows >= 1);
    }

    #[test]
    fn mouse_sgr_encoding() {
        let m = MouseReport {
            button: MouseBtn::Left,
            col: 4,
            row: 9,
            pressed: true,
            mods: Default::default(),
        };
        assert_eq!(encode_mouse(m, true).unwrap(), b"\x1b[<0;5;10M");
        let up = MouseReport {
            pressed: false,
            ..m
        };
        assert_eq!(encode_mouse(up, true).unwrap(), b"\x1b[<0;5;10m");
        let wheel = MouseReport {
            button: MouseBtn::WheelDown,
            ..m
        };
        assert_eq!(encode_mouse(wheel, true).unwrap(), b"\x1b[<65;5;10M");
    }

    #[test]
    fn mouse_x10_encoding_and_limit() {
        let m = MouseReport {
            button: MouseBtn::Right,
            col: 0,
            row: 0,
            pressed: true,
            mods: Default::default(),
        };
        assert_eq!(
            encode_mouse(m, false).unwrap(),
            vec![0x1b, b'[', b'M', 32 + 2, 33, 33]
        );
        let release = MouseReport {
            pressed: false,
            ..m
        };
        assert_eq!(
            encode_mouse(release, false).unwrap(),
            vec![0x1b, b'[', b'M', 32 + 3, 33, 33]
        );
        let far = MouseReport { col: 300, ..m };
        assert!(encode_mouse(far, false).is_none());
    }

    #[test]
    fn colours_resolve() {
        let colors = alacritty_terminal::term::color::Colors::default();
        for p in [DARK, LIGHT] {
            let is = |c: Color, want: Color32| assert_eq!(resolve(c, &colors, &p), want);
            is(Color::Named(NamedColor::Red), p.ansi[1]);
            is(Color::Named(NamedColor::BrightBlue), p.ansi[12]);
            is(Color::Named(NamedColor::Foreground), p.fg);
            is(Color::Named(NamedColor::Background), p.bg);
            is(Color::Indexed(196), p.indexed(196));
            is(
                Color::Spec(Rgb { r: 1, g: 2, b: 3 }),
                Color32::from_rgb(1, 2, 3),
            );
        }
    }

    #[test]
    fn osc4_override_wins() {
        let mut colors = alacritty_terminal::term::color::Colors::default();
        colors[1] = Some(Rgb { r: 9, g: 9, b: 9 });
        assert_eq!(
            resolve(Color::Named(NamedColor::Red), &colors, &DARK),
            egui::Color32::from_rgb(9, 9, 9)
        );
    }

    #[test]
    fn clear_keeps_cursor_line_and_drops_history() {
        let mut m = TermModel::new(TermSize::new(40, 10));
        let mut s = String::new();
        for i in 0..30 {
            s.push_str(&format!("old {i}\r\n"));
        }
        s.push_str("prompt$ ");
        m.feed(s.as_bytes());
        clear(&mut m);
        assert_eq!(m.screen_text(), "prompt$\n");
        assert_eq!(m.lines_text(), "prompt$\n");
        // Typing continues on the same line, at the top.
        m.feed(b"ls");
        assert_eq!(m.screen_text(), "prompt$ ls\n");
    }

    #[test]
    fn clear_in_alt_screen_only_clears_screen() {
        let mut m = TermModel::new(TermSize::new(40, 10));
        m.feed(b"\x1b[?1049hfull screen app");
        clear(&mut m);
        assert_eq!(m.screen_text(), "\n");
    }

    #[test]
    fn cell_colours_apply_inverse_and_dim() {
        let colors = alacritty_terminal::term::color::Colors::default();
        let (fg, bg) = cell_colors(
            Color::Named(NamedColor::Foreground),
            Color::Named(NamedColor::Background),
            Flags::INVERSE,
            &colors,
            &DARK,
        );
        assert_eq!((fg, bg), (DARK.bg, DARK.fg));
        let (dim, _) = cell_colors(
            Color::Named(NamedColor::Foreground),
            Color::Named(NamedColor::Background),
            Flags::DIM,
            &colors,
            &DARK,
        );
        assert!(dim.r() < DARK.fg.r());
    }

    #[test]
    fn pale_text_is_made_readable_but_drawings_and_hidden_text_stay() {
        let mut m = TermModel::new(TermSize::new(20, 2));
        m.set_palette(LIGHT);
        // Pale yellow text, Powerline separator, box line, then hidden text.
        m.feed("\x1b[38;2;255;255;85mA\u{e0b0}\u{2500}\x1b[0m\x1b[8mB".as_bytes());
        let pale = Color32::from_rgb(255, 255, 85);
        for fade in [0.0, 0.5] {
            let look = Look {
                fade,
                ..Look::default()
            };
            let row = &build_rows(&m, look)[0];
            assert_eq!(row[1].fg, mix(pale, LIGHT.bg, fade));
            assert_eq!(row[2].fg, mix(pale, LIGHT.bg, fade));
            assert_eq!(row[3].fg, row[3].bg);
            assert_eq!(contrast(row[0].fg, LIGHT.bg) >= 3.0, fade == 0.0);
        }
        // On a dark ground the program's colour is already fine.
        m.set_palette(DARK);
        assert_eq!(build_rows(&m, Look::default())[0][0].fg, pale);
    }

    /// A context whose terminal fonts exist, so that cells have a size.
    fn context() -> egui::Context {
        let mut fonts = egui::FontDefinitions::default();
        let mono = fonts.families[&FontFamily::Monospace].clone();
        for name in [
            FAMILY_MONO,
            FAMILY_MONO_BOLD,
            FAMILY_MONO_ITALIC,
            FAMILY_MONO_BOLD_ITALIC,
        ] {
            let family = FontFamily::Name(name.into());
            fonts.families.insert(family, mono.clone());
        }
        let ctx = egui::Context::default();
        ctx.set_fonts(fonts);
        ctx
    }

    /// Runs a view on a fixed area, one call per frame.
    struct Rig {
        ctx: egui::Context,
        model: Arc<Mutex<TermModel>>,
        time: f64,
        command: bool,
        command_sent: bool,
        repaint: std::time::Duration,
        painted: Vec<egui::epaint::ClippedShape>,
    }

    impl Rig {
        fn new(text: &str) -> Rig {
            let model = Arc::new(Mutex::new(TermModel::new(TermSize::new(80, 24))));
            let mut rig = Rig {
                ctx: context(),
                model,
                time: 10.0,
                command: false,
                command_sent: false,
                repaint: std::time::Duration::MAX,
                painted: Vec::new(),
            };
            // Lay out first, so that the text wraps at the final width.
            rig.frame(vec![]);
            rig.model.lock().feed(text.as_bytes());
            rig.frame(vec![]);
            rig
        }

        fn scrolled() -> Rig {
            let mut text = String::new();
            for i in 0..300 {
                text.push_str(&format!("line {i}\r\n"));
            }
            Rig::new(&text)
        }

        fn frame(&mut self, mut events: Vec<egui::Event>) -> TerminalResponse {
            self.time += 0.02;
            if self.command != self.command_sent {
                self.command_sent = self.command;
                events.insert(0, egui::Event::ModifiersChanged(self.modifiers()));
            }
            let raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0))),
                time: Some(self.time),
                events,
                ..Default::default()
            };
            let mut last = None;
            let model = self.model.clone();
            let mut out = self.ctx.run_ui(raw, |ui| {
                let id = egui::Id::unique("term-rig");
                let view = TerminalView::new(&model, 13.0, id, true).copy_on_select(true);
                last = Some(view.show(ui));
            });
            out.textures_delta.clear();
            self.repaint = out.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
            self.painted = out.shapes;
            last.unwrap()
        }

        fn modifiers(&self) -> egui::Modifiers {
            if self.command {
                egui::Modifiers::COMMAND
            } else {
                egui::Modifiers::NONE
            }
        }

        fn button(&mut self, pos: Pos2, pressed: bool) -> TerminalResponse {
            let modifiers = self.modifiers();
            self.frame(vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers,
            }])
        }

        fn moved(&mut self, pos: Pos2) -> TerminalResponse {
            self.frame(vec![egui::Event::PointerMoved(pos)])
        }

        fn click(&mut self, pos: Pos2) -> TerminalResponse {
            self.moved(pos);
            self.button(pos, true);
            self.button(pos, false)
        }

        fn cell(&mut self, col: usize, row: usize) -> Pos2 {
            let rect = self.frame(vec![]).response.rect;
            let cell = TerminalView::cell_size(&self.ctx, 13.0);
            rect.min + vec2((col as f32 + 0.25) * cell.x, (row as f32 + 0.5) * cell.y)
        }

        fn offset(&self) -> usize {
            self.model.lock().display_offset()
        }

        fn selection(&self) -> Option<String> {
            selection_text(&self.model.lock())
        }

        fn shows(&self, text: &str) -> bool {
            self.painted
                .iter()
                .any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text().contains(text)))
        }
    }

    #[test]
    fn links_open_with_the_command_modifier_only() {
        let mut rig = Rig::new("go https://a.io/x now\r\nplain");
        select_all(&mut rig.model.lock());
        let kept = rig.selection();
        let on_link = rig.cell(6, 0);

        rig.command = true;
        let r = rig.click(on_link);
        assert_eq!(r.open_link.as_deref(), Some("https://a.io/x"));
        assert_eq!(rig.selection(), kept, "selection untouched");
        // Nor is the program told, but it is about clicks beside the link.
        rig.time += 1.0;
        rig.model.lock().feed(b"\x1b[?1000h\x1b[?1006h");
        rig.moved(on_link);
        assert!(rig.button(on_link, true).pointer.is_empty());
        let r = rig.button(on_link, false);
        assert!(r.pointer.is_empty() && r.open_link.is_some());
        let beside = rig.cell(1, 1);
        rig.moved(beside);
        assert!(!rig.button(beside, true).pointer.is_empty());
        assert!(!rig.button(beside, false).pointer.is_empty());
        // A program that ends between the two leaves a shell that would
        // take the release for typing.
        assert!(!rig.button(beside, true).pointer.is_empty());
        rig.model.lock().feed(b"\x1b[?1000l");
        assert!(rig.button(beside, false).pointer.is_empty());

        rig.command = false;
        rig.time += 1.0;
        let r = rig.click(on_link);
        assert_eq!(r.open_link, None);
        assert_eq!(rig.selection(), None, "a plain click clears it");
    }

    #[test]
    fn selecting_with_the_mouse_returns_the_text() {
        let mut rig = Rig::new("alpha beta gamma");
        let (from, to) = (rig.cell(0, 0), rig.cell(10, 0));
        rig.moved(from);
        rig.button(from, true);
        assert_eq!(rig.moved(to).selected, None, "still dragging");
        assert_eq!(
            rig.button(to, false).selected.as_deref(),
            Some("alpha beta")
        );
        assert_eq!(rig.frame(vec![]).selected, None, "once");

        rig.time += 1.0;
        let word = rig.cell(7, 0);
        assert_eq!(rig.click(word).selected, None);
        assert_eq!(rig.click(word).selected.as_deref(), Some("beta"));
    }

    #[test]
    fn scrollbar_scrolls_without_selecting_or_reporting() {
        let mut rig = Rig::scrolled();
        rig.model.lock().feed(b"\x1b[?1000h\x1b[?1006h");
        let rect = rig.frame(vec![]).response.rect;
        let history = rig.model.lock().term().history_size();
        let x = rect.right() - 5.0;
        let bottom = pos2(x, rect.bottom() - 6.0);

        rig.moved(bottom);
        let mut reported = rig.button(bottom, true).pointer;
        assert_eq!(rig.offset(), 0, "holding the thumb does not move it");
        reported.extend(rig.moved(pos2(x, rect.center().y)).pointer);
        let half = rig.offset();
        assert!(half > history / 4 && half < history * 3 / 4, "{half}");
        // Leaving the bar sideways keeps hold of it.
        let top = pos2(rect.center().x, rect.top());
        reported.extend(rig.moved(top).pointer);
        assert_eq!(rig.offset(), history);
        reported.extend(rig.button(top, false).pointer);
        reported.extend(rig.moved(rect.center()).pointer);
        assert_eq!(rig.offset(), history, "released");

        rig.time += 1.0;
        reported.extend(rig.click(pos2(x, rect.center().y)).pointer);
        assert!(rig.offset() < history, "a click on the track jumps");
        assert!(reported.is_empty(), "{reported:?}");
        assert_eq!(rig.selection(), None);
    }

    #[test]
    fn scrollbar_leaves_the_app_at_rest() {
        let mut rig = Rig::scrolled();
        let middle = rig.cell(10, 5);
        rig.moved(middle);
        rig.model.lock().scroll(5);
        rig.frame(vec![]);
        rig.model.lock().scroll_to_bottom();
        rig.frame(vec![]);
        rig.frame(vec![]);
        assert!(rig.repaint <= std::time::Duration::from_secs_f64(BAR_HOLD));
        rig.time += BAR_HOLD + BAR_FADE;
        rig.frame(vec![]);
        rig.frame(vec![]);
        assert_eq!(rig.repaint, std::time::Duration::MAX);
        // Nor while the pointer rests on the bar.
        let rect = rig.frame(vec![]).response.rect;
        rig.moved(rect.right_center() - vec2(4.0, 0.0));
        rig.time += 1.0;
        rig.frame(vec![]);
        rig.frame(vec![]);
        assert_eq!(rig.repaint, std::time::Duration::MAX);
    }

    #[test]
    fn pill_counts_new_lines_and_goes_back_down() {
        let mut rig = Rig::scrolled();
        assert!(!rig.shows("↓"));
        rig.model.lock().scroll(20);
        let rect = rig.frame(vec![]).response.rect;
        assert!(rig.shows("↓  Back to bottom"));
        rig.model.lock().feed(b"a\r\nb\r\nc\r\n");
        rig.frame(vec![]);
        assert!(rig.shows("↓  3 new lines"));
        // Also once the history is full.
        let many = "x\r\n".repeat(SCROLLBACK + 100);
        rig.model.lock().scroll(-10_000);
        rig.model.lock().feed(many.as_bytes());
        rig.frame(vec![]);
        rig.model.lock().scroll(20);
        rig.model.lock().feed(b"a\r\nb\r\n");
        rig.frame(vec![]);
        assert!(rig.shows("↓  2 new lines"));

        let on_pill = pos2(rect.center().x, rect.bottom() - 12.0 - PILL_H / 2.0);
        rig.click(on_pill);
        assert_eq!(rig.offset(), 0);
        assert!(!rig.shows("↓"));
        // The second half of a double click selects nothing.
        assert_eq!(rig.click(on_pill).selected, None);
        assert_eq!(rig.selection(), None);
    }

    #[test]
    fn preview_fits_any_rect() {
        let mut m = TermModel::new(TermSize::new(80, 24));
        for i in 0..40 {
            m.feed(format!("\r\nrow {i} \x1b[41mred\x1b[0m é").as_bytes());
        }
        let ctx = context();
        let shown = |rect: Rect| {
            let mut out = ctx.run_ui(Default::default(), |ui| {
                paint_preview(ui.painter(), &m, rect);
            });
            out.textures_delta.clear();
            let texts: Vec<(f32, String)> = out
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(t) => Some((t.pos.y, t.galley.text().to_string())),
                    _ => None,
                })
                .collect();
            texts
        };
        for (w, h) in [(0.0, 0.0), (0.4, 0.4), (3.0, 200.0), (200.0, 1.0)] {
            shown(Rect::from_min_size(pos2(5.0, 5.0), vec2(w, h)));
        }
        shown(Rect::NOTHING);
        // Too short for the 24 rows: the last ones, next to the cursor.
        let rect = Rect::from_min_size(pos2(5.0, 5.0), vec2(300.0, 40.0));
        let texts = shown(rect);
        assert!(texts.iter().any(|(_, t)| t.contains("row 39")));
        assert!(!texts.iter().any(|(_, t)| t.contains("row 16")));
        assert!(texts.iter().all(|(y, _)| *y < rect.bottom()));
    }
}
