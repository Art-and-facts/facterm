//! The egui terminal widget: renders a [`TermModel`] and turns keyboard and
//! mouse input into bytes for the session.

use crate::keys::encode_key;
use crate::model::{Match, TermModel};
use crate::palette;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::color::Colors;
use alacritty_terminal::vte::ansi::{Color, CursorShape, NamedColor};
use egui::{Color32, FontFamily, FontId, Pos2, Rect, Sense, Stroke, Vec2, pos2, vec2};
use facterm_core::transport::TermSize;
use parking_lot::Mutex;
use std::sync::Arc;

pub const FAMILY_MONO: &str = "mono";
pub const FAMILY_MONO_BOLD: &str = "mono-bold";
pub const FAMILY_MONO_ITALIC: &str = "mono-italic";
pub const FAMILY_MONO_BOLD_ITALIC: &str = "mono-bold-italic";

/// Smallest pane area (px, each axis) that is laid out as a terminal.
pub const MIN_AREA_PX: f32 = 20.0;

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

fn dim(c: Color32) -> Color32 {
    let f = |v: u8| (v as f32 * 0.66) as u8;
    Color32::from_rgb(f(c.r()), f(c.g()), f(c.b()))
}

/// Resolve a terminal colour, honouring OSC 4/10/11 overrides in `colors`.
pub fn resolve(color: Color, colors: &Colors) -> Color32 {
    let rgb = |r: alacritty_terminal::vte::ansi::Rgb| Color32::from_rgb(r.r, r.g, r.b);
    match color {
        Color::Spec(r) => rgb(r),
        Color::Indexed(i) => colors[i as usize]
            .map(rgb)
            .unwrap_or_else(|| palette::indexed(i)),
        Color::Named(n) => {
            if let Some(c) = colors[n as usize] {
                return rgb(c);
            }
            let idx = n as usize;
            match n {
                NamedColor::Foreground | NamedColor::BrightForeground => palette::FG,
                NamedColor::Background => palette::BG,
                NamedColor::Cursor => palette::CURSOR,
                NamedColor::DimForeground => dim(palette::FG),
                _ if idx < 16 => palette::ANSI[idx],
                _ => {
                    // Dim variants follow DimBlack in ANSI order.
                    let k = idx.saturating_sub(NamedColor::DimBlack as usize).min(7);
                    dim(palette::ANSI[k])
                }
            }
        }
    }
}

/// Foreground and background for a cell after DIM, INVERSE and HIDDEN.
pub fn cell_colors(fg: Color, bg: Color, flags: Flags, colors: &Colors) -> (Color32, Color32) {
    let mut f = resolve(fg, colors);
    let mut b = resolve(bg, colors);
    if flags.contains(Flags::DIM) {
        f = dim(f);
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
}

pub struct TerminalView<'a> {
    model: &'a Arc<Mutex<TermModel>>,
    font_size: f32,
    id: egui::Id,
    active: bool,
    grab_focus: bool,
    auto_focus: bool,
    find: Option<(&'a [Match], Option<usize>)>,
    highlighter: Option<&'a facterm_core::highlight::Highlighter>,
}

#[derive(Clone, Copy, Default)]
struct ViewState {
    wheel_acc: f32,
    last_size: Option<TermSize>,
}

struct CellPaint {
    col: usize,
    c: char,
    fg: Color32,
    bg: Color32,
    flags: Flags,
    /// The program left this cell in the default colour (highlight may paint it).
    default_fg: bool,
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
            find: None,
            highlighter: None,
        }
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
        self.highlighter = h;
        self
    }

    pub fn find_highlights(mut self, matches: &'a [Match], active: Option<usize>) -> Self {
        self.find = Some((matches, active));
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
        let mut bell = false;

        if self.active
            && self.auto_focus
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
        let focused = response.has_focus();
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
        let offset = model.display_offset() as i32;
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
        let to_point = |col: usize, row: usize| Point::new(Line(row as i32 - offset), Column(col));
        let sgr = model
            .term()
            .mode()
            .contains(alacritty_terminal::term::TermMode::SGR_MOUSE);
        let shift = ui.input(|i| i.modifiers.shift);
        let report_mouse = mode.mouse_reporting && !shift;

        // Mouse: selection, or reports to the application.
        let mut events = Vec::new();
        if response.hovered() || focused {
            events = ui.input(|i| i.events.clone());
        }
        for ev in &events {
            match ev {
                egui::Event::PointerButton {
                    pos,
                    button,
                    pressed,
                    modifiers,
                } if rect.contains(*pos) && report_mouse => {
                    let btn = match button {
                        egui::PointerButton::Primary => MouseBtn::Left,
                        egui::PointerButton::Middle => MouseBtn::Middle,
                        egui::PointerButton::Secondary => MouseBtn::Right,
                        _ => continue,
                    };
                    let (col, row, _) = cell_at(*pos);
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
                        if report_mouse {
                            let pos = ui.input(|i| i.pointer.hover_pos()).unwrap_or(origin);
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

        if !report_mouse {
            if response.double_clicked() || response.triple_clicked() {
                if let Some(p) = response.interact_pointer_pos() {
                    let (col, row, side) = cell_at(p);
                    let ty = if response.triple_clicked() {
                        SelectionType::Lines
                    } else {
                        SelectionType::Semantic
                    };
                    let mut sel = Selection::new(ty, to_point(col, row), side);
                    sel.update(to_point(col, row), side);
                    model.term_mut().selection = Some(sel);
                }
            } else if response.drag_started_by(egui::PointerButton::Primary) {
                if let Some(p) = response.interact_pointer_pos() {
                    let (col, row, side) = cell_at(p);
                    model.term_mut().selection = Some(Selection::new(
                        SelectionType::Simple,
                        to_point(col, row),
                        side,
                    ));
                }
            } else if response.dragged_by(egui::PointerButton::Primary) {
                if let Some(p) = response.interact_pointer_pos() {
                    // Auto-scroll when dragging past the top or bottom edge.
                    if p.y < rect.top() {
                        model.scroll(1);
                    } else if p.y > rect.bottom() {
                        model.scroll(-1);
                    }
                    let (col, row, side) = cell_at(p);
                    let point = to_point(col, row);
                    if let Some(sel) = model.term_mut().selection.as_mut() {
                        sel.update(point, side);
                    }
                }
            } else if response.clicked_by(egui::PointerButton::Primary) {
                model.term_mut().selection = None;
            }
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

        if model.take_bell() {
            bell = true;
        }
        let clipboard = model.take_clipboard();

        self.paint(ui, &model, rect, cell, focused);
        drop(model);
        ui.data_mut(|d| d.insert_temp(self.id, st));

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
        }
    }

    fn paint(&self, ui: &egui::Ui, model: &TermModel, rect: Rect, cell: Vec2, focused: bool) {
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, palette::BG);
        let term = model.term();
        let content = term.renderable_content();
        let offset = content.display_offset as i32;
        let rows = term.grid().screen_lines();
        let colors = content.colors;
        let selection = content.selection;
        let cursor = content.cursor;

        let mut grid: Vec<Vec<CellPaint>> = (0..rows).map(|_| Vec::new()).collect();
        for item in content.display_iter {
            let row = item.point.line.0 + offset;
            if row < 0 || row as usize >= rows {
                continue;
            }
            let c = item.cell;
            if c.flags
                .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
            {
                continue;
            }
            let (mut fg, mut bg) = cell_colors(c.fg, c.bg, c.flags, colors);
            let mut default_fg = matches!(
                c.fg,
                Color::Named(NamedColor::Foreground | NamedColor::BrightForeground)
            ) && !c
                .flags
                .intersects(Flags::INVERSE | Flags::DIM | Flags::HIDDEN);
            if selection.is_some_and(|s| s.contains(item.point)) {
                bg = palette::SELECTION_OPAQUE;
                fg = palette::FG;
                default_fg = false;
            }
            if bg == palette::BG {
                bg = Color32::TRANSPARENT;
            }
            if fg == Color32::TRANSPARENT {
                fg = palette::FG;
            }
            grid[row as usize].push(CellPaint {
                col: item.point.column.0,
                c: c.c,
                fg,
                bg,
                flags: c.flags,
                default_fg,
            });
        }
        if let Some(h) = self.highlighter
            && !model.mode().alt_screen
        {
            for row in grid.iter_mut() {
                apply_highlight(row, h);
            }
        }

        let x_of = |col: usize| rect.left() + col as f32 * cell.x;
        let y_of = |row: usize| rect.top() + row as f32 * cell.y;
        let width_of = |f: Flags| {
            if f.contains(Flags::WIDE_CHAR) {
                2.0
            } else {
                1.0
            }
        };

        // Backgrounds.
        for (row, cells) in grid.iter().enumerate() {
            for cp in cells.iter().filter(|c| c.bg != Color32::TRANSPARENT) {
                let r = Rect::from_min_size(
                    pos2(x_of(cp.col), y_of(row)),
                    vec2(cell.x * width_of(cp.flags) + 0.5, cell.y + 0.5),
                );
                painter.rect_filled(r, 0.0, cp.bg);
            }
        }

        // Find highlights.
        if let Some((matches, active)) = self.find {
            for (i, m) in matches.iter().enumerate() {
                let row = m.line + offset;
                if row < 0 || row as usize >= rows {
                    continue;
                }
                let color = if Some(i) == active {
                    palette::FIND_ACTIVE_BG
                } else {
                    palette::FIND_MATCH_BG
                };
                let r = Rect::from_min_max(
                    pos2(x_of(m.col_start), y_of(row as usize)),
                    pos2(x_of(m.col_end), y_of(row as usize) + cell.y),
                );
                painter.rect_filled(r, 0.0, color);
            }
        }

        // Text: ASCII runs of one style in one call (monospace keeps alignment);
        // every other glyph is placed at its own cell.
        let font_for = |f: Flags| {
            let fam = match (f.contains(Flags::BOLD), f.contains(Flags::ITALIC)) {
                (true, true) => FAMILY_MONO_BOLD_ITALIC,
                (true, false) => FAMILY_MONO_BOLD,
                (false, true) => FAMILY_MONO_ITALIC,
                (false, false) => FAMILY_MONO,
            };
            FontId::new(self.font_size, FontFamily::Name(fam.into()))
        };
        let style_mask = Flags::BOLD | Flags::ITALIC;
        for (row, cells) in grid.iter().enumerate() {
            let y = y_of(row);
            let mut i = 0;
            while i < cells.len() {
                let start = &cells[i];
                if start.c.is_ascii() && !start.c.is_ascii_control() {
                    let mut run = String::new();
                    let mut j = i;
                    while j < cells.len() {
                        let c = &cells[j];
                        let contiguous = c.col == start.col + (j - i);
                        if !(c.c.is_ascii() && !c.c.is_ascii_control())
                            || !contiguous
                            || c.fg != start.fg
                            || (c.flags & style_mask) != (start.flags & style_mask)
                        {
                            break;
                        }
                        run.push(c.c);
                        j += 1;
                    }
                    let trimmed = run.trim_end();
                    if !trimmed.trim_start().is_empty() {
                        painter.text(
                            pos2(x_of(start.col), y),
                            egui::Align2::LEFT_TOP,
                            trimmed,
                            font_for(start.flags),
                            start.fg,
                        );
                    }
                    i = j;
                } else {
                    if !start.c.is_control() && start.c != ' ' {
                        painter.text(
                            pos2(x_of(start.col), y),
                            egui::Align2::LEFT_TOP,
                            start.c.to_string(),
                            font_for(start.flags),
                            start.fg,
                        );
                    }
                    i += 1;
                }
            }
            // Decorations.
            for cp in cells {
                let w = cell.x * width_of(cp.flags);
                let x = x_of(cp.col);
                if cp.flags.intersects(Flags::ALL_UNDERLINES) {
                    let uy = y + cell.y - 1.5;
                    painter.line_segment([pos2(x, uy), pos2(x + w, uy)], Stroke::new(1.0, cp.fg));
                }
                if cp.flags.contains(Flags::STRIKEOUT) {
                    let sy = y + cell.y * 0.55;
                    painter.line_segment([pos2(x, sy), pos2(x + w, sy)], Stroke::new(1.0, cp.fg));
                }
            }
        }

        // Cursor (only when scrolled to the bottom region where it lives).
        let crow = cursor.point.line.0 + offset;
        if cursor.shape != CursorShape::Hidden && crow >= 0 && (crow as usize) < rows {
            let x = x_of(cursor.point.column.0);
            let y = y_of(crow as usize);
            let r = Rect::from_min_size(pos2(x, y), cell);
            match (cursor.shape, focused) {
                (CursorShape::Beam, _) => {
                    painter.rect_filled(
                        Rect::from_min_size(pos2(x, y), vec2(2.0, cell.y)),
                        0.0,
                        palette::CURSOR,
                    );
                }
                (CursorShape::Underline, _) => {
                    painter.rect_filled(
                        Rect::from_min_size(pos2(x, y + cell.y - 2.0), vec2(cell.x, 2.0)),
                        0.0,
                        palette::CURSOR,
                    );
                }
                (_, true) => {
                    painter.rect_filled(r, 0.0, palette::CURSOR);
                    let ch = term.grid()[cursor.point].c;
                    if ch != ' ' && !ch.is_control() {
                        let flags = term.grid()[cursor.point].flags;
                        painter.text(
                            pos2(x, y),
                            egui::Align2::LEFT_TOP,
                            ch.to_string(),
                            font_for(flags),
                            palette::BG,
                        );
                    }
                }
                (_, false) => {
                    painter.rect_stroke(
                        r.shrink(0.5),
                        0.0,
                        Stroke::new(1.0, palette::CURSOR),
                        egui::StrokeKind::Inside,
                    );
                }
            }
        }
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
                fg: palette::FG,
                bg: Color32::TRANSPARENT,
                flags: Flags::empty(),
                default_fg: true,
            })
            .collect();
        let h = facterm_core::highlight::Highlighter::new(
            facterm_core::highlight::Scheme::Default,
            &[],
        )
        .unwrap();
        apply_highlight(&mut row, &h);
        assert_ne!(row[0].fg, palette::FG);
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
            fg: if default_fg {
                palette::FG
            } else {
                Color32::RED
            },
            bg: Color32::TRANSPARENT,
            flags: Flags::empty(),
            default_fg,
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
        assert_eq!(row[0].fg, palette::FG, "outside the match");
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
        assert_eq!(
            resolve(Color::Named(NamedColor::Red), &colors),
            palette::ANSI[1]
        );
        assert_eq!(
            resolve(Color::Named(NamedColor::BrightBlue), &colors),
            palette::ANSI[12]
        );
        assert_eq!(
            resolve(Color::Named(NamedColor::Foreground), &colors),
            palette::FG
        );
        assert_eq!(
            resolve(Color::Named(NamedColor::Background), &colors),
            palette::BG
        );
        assert_eq!(resolve(Color::Indexed(196), &colors), palette::indexed(196));
        assert_eq!(
            resolve(Color::Spec(Rgb { r: 1, g: 2, b: 3 }), &colors),
            egui::Color32::from_rgb(1, 2, 3)
        );
    }

    #[test]
    fn osc4_override_wins() {
        let mut colors = alacritty_terminal::term::color::Colors::default();
        colors[1] = Some(Rgb { r: 9, g: 9, b: 9 });
        assert_eq!(
            resolve(Color::Named(NamedColor::Red), &colors),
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
        );
        assert_eq!((fg, bg), (palette::BG, palette::FG));
        let (dim, _) = cell_colors(
            Color::Named(NamedColor::Foreground),
            Color::Named(NamedColor::Background),
            Flags::DIM,
            &colors,
        );
        assert!(dim.r() < palette::FG.r());
    }
}
