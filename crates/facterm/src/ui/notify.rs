//! Notifications: toasts in the window's top right corner, and the center
//! that keeps them (the bell in the title row opens it).

use crate::theme::{RADIUS_M, SPACE_M, SPACE_S, Tokens};
use crate::ui::{icons, kit};
use egui::text::{LayoutJob, TextFormat, TextWrapping};
use egui::{
    Align2, Color32, CursorIcon, FontId, Galley, Id, Key, Modifiers, Order, Pos2, Rect, Role,
    Sense, Ui, WidgetInfo, pos2, vec2,
};
use facterm_core::layout::PaneId;
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

const TOAST_W: f32 = 340.0;
const CENTER_W: f32 = 380.0;
const MAX_TOASTS: usize = 4;
const MAX_NOTES: usize = 200;
/// Longest body kept: a server can send pages of error text.
const MAX_CHARS: usize = 4000;
const TOAST_ROWS: usize = 4;
const CENTER_ROWS: usize = 8;
/// How far a toast or the center slides while it fades.
const SLIDE: f32 = 24.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Info,
    Success,
    Warning,
    Danger,
}

impl Level {
    /// Seconds a toast stays up; `None` waits for the user.
    fn life(self) -> Option<f64> {
        match self {
            Level::Info | Level::Success => Some(5.0),
            Level::Warning => Some(8.0),
            Level::Danger => None,
        }
    }

    fn look(self, t: &Tokens) -> (char, Color32) {
        match self {
            Level::Info => (icons::INFO, t.text_dim),
            Level::Success => (icons::CHECK, t.success),
            Level::Warning => (icons::WARNING, t.warning),
            Level::Danger => (icons::WARNING_CIRCLE, t.danger),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Note {
    pub id: u64,
    pub level: Level,
    pub title: String,
    pub body: String,
    pub pane: Option<PaneId>,
    pub at: SystemTime,
    pub read: bool,
    pub count: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Show this pane.
    GoTo(PaneId),
}

struct Toast {
    id: u64,
    /// Seconds left on screen; `None` waits for the user.
    left: Option<f64>,
    /// On screen since the last frame. Its clock only runs while it is.
    shown: bool,
    leaving: bool,
    /// 0 hidden, 1 in place.
    k: f32,
    /// Distance from the top of the area.
    y: f32,
}

#[derive(Default)]
pub struct Center {
    pub open: bool,
    /// Newest first.
    notes: VecDeque<Note>,
    /// Newest first.
    toasts: Vec<Toast>,
    next_id: u64,
    /// `open` as of the last frame.
    was_open: bool,
    /// Notes with a lower id have been drawn in the open center.
    drawn: u64,
    /// Notes that were new when the center closed: they keep their place
    /// while it fades.
    was_new: Vec<u64>,
    /// egui's time at the last frame.
    last: f64,
    /// Whether the toasts' clocks run until the next frame.
    running: bool,
}

/// What the user did to a card.
#[derive(Clone, Copy, PartialEq)]
enum Press {
    Open,
    Close,
}

impl Center {
    /// Adds a note (newest first) and shows it as a toast. The same note,
    /// still unread, only raises its count and comes back up.
    pub fn push(
        &mut self,
        level: Level,
        title: impl Into<String>,
        body: impl Into<String>,
        pane: Option<PaneId>,
    ) {
        let title = clean(&title.into()).replace('\n', " ");
        let body = clean(&body.into());
        let at = SystemTime::now();
        let same = self.notes.iter().position(|n| {
            !n.read && n.level == level && n.pane == pane && n.title == title && n.body == body
        });
        let note = match same.and_then(|i| self.notes.remove(i)) {
            Some(mut n) => {
                n.count += 1;
                n.at = at;
                n
            }
            None => {
                self.next_id += 1;
                Note {
                    id: self.next_id,
                    level,
                    title,
                    body,
                    pane,
                    at,
                    read: false,
                    count: 1,
                }
            }
        };
        let id = note.id;
        let old = self.toasts.iter().position(|x| x.id == id);
        let mut toast = old.map_or(
            Toast {
                id,
                left: None,
                shown: false,
                leaving: false,
                k: 0.0,
                y: 0.0,
            },
            |i| self.toasts.remove(i),
        );
        toast.left = level.life();
        toast.leaving = false;
        self.toasts.insert(0, toast);
        self.notes.push_front(note);
        if self.notes.len() > MAX_NOTES
            && let Some(gone) = self.notes.pop_back()
        {
            self.toasts.retain(|x| x.id != gone.id);
        }
    }

    pub fn unread(&self) -> usize {
        self.notes.iter().filter(|n| !n.read).count()
    }

    #[cfg(test)]
    pub fn notes(&self) -> impl Iterator<Item = &Note> {
        self.notes.iter()
    }

    /// The user is looking at this pane: its notes are read and their
    /// toasts leave.
    pub fn seen(&mut self, pane: PaneId) {
        for n in &mut self.notes {
            if n.pane == Some(pane) && !n.read {
                n.read = true;
                dismiss(&mut self.toasts, n.id);
            }
        }
    }

    /// The pane is gone: its notes stay but can no longer be opened.
    pub fn forget(&mut self, pane: PaneId) {
        for n in &mut self.notes {
            if n.pane == Some(pane) {
                n.pane = None;
            }
        }
    }

    /// Draws toasts (when closed) or the center (when open) at the right of
    /// `area`. Call once per frame, after everything else.
    pub fn show(&mut self, ctx: &egui::Context, area: Rect, t: &Tokens) -> Option<Action> {
        let now = ctx.input(|i| i.time);
        let dt = (now - self.last).max(0.0);
        self.last = now;
        if self.was_open && !self.open {
            self.closed();
        }
        let from_center = self.show_center(ctx, area, t);
        if self.open {
            self.toasts.clear();
        } else if self.was_open {
            self.closed();
        }
        self.was_open = self.open;
        let from_toast = self.show_toasts(ctx, area, dt, t);
        from_center.or(from_toast).map(Action::GoTo)
    }

    /// What the center showed is read once it closes.
    fn closed(&mut self) {
        self.was_open = false;
        for n in &mut self.notes {
            if !n.read && n.id <= self.drawn {
                n.read = true;
                self.was_new.push(n.id);
                dismiss(&mut self.toasts, n.id);
            }
        }
    }

    fn show_toasts(
        &mut self,
        ctx: &egui::Context,
        area: Rect,
        dt: f64,
        t: &Tokens,
    ) -> Option<PaneId> {
        if self.running {
            for toast in self.toasts.iter_mut().filter(|x| x.shown) {
                if let Some(left) = &mut toast.left {
                    *left -= dt;
                    toast.leaving |= *left <= 0.0;
                }
            }
        }
        if self.toasts.is_empty() {
            return None;
        }
        let slide = kit::anim_time(ctx) * 2.0;
        // The first frame after a pause must not skip the whole animation.
        let step = if slide > 0.0 {
            dt.min(0.05) as f32 / slide
        } else {
            1.0
        };
        let width = TOAST_W.min(area.width() - 2.0 * SPACE_M).max(0.0);
        let mut stack = Rect::NOTHING;
        let mut y = SPACE_M;
        let mut up = 0;
        let mut full = false;
        let mut out = None;
        for toast in &mut self.toasts {
            let Some(note) = self.notes.iter_mut().find(|n| n.id == toast.id) else {
                toast.leaving = true;
                toast.k = 0.0;
                continue;
            };
            let mut face = None;
            toast.shown = false;
            if !toast.leaving && !full {
                let f = Face::new(ctx, note, width, TOAST_ROWS, 28.0, t);
                full = up == MAX_TOASTS || (up > 0 && area.top() + y + f.height > area.bottom());
                if !full {
                    toast.shown = true;
                    toast.y = y;
                    y += f.height + SPACE_S;
                    up += 1;
                }
                face = Some(f);
            }
            let goal = if toast.shown { 1.0 } else { 0.0 };
            toast.k = if toast.shown {
                (toast.k + step).min(1.0)
            } else {
                (toast.k - step).max(0.0)
            };
            if toast.k != goal {
                ctx.request_repaint();
            }
            if toast.k == 0.0 {
                continue;
            }
            let face = face.unwrap_or_else(|| Face::new(ctx, note, width, TOAST_ROWS, 28.0, t));
            let id = Id::unique(("toast", toast.id));
            let k = egui::emath::easing::cubic_out(toast.k);
            let top = area.top() + ctx.animate_value_with_time(id.with("y"), toast.y, slide);
            let rect = Rect::from_min_size(
                pos2(area.right() - SPACE_M - width, top),
                vec2(width, face.height),
            );
            if toast.shown {
                stack = stack.union(rect);
            }
            let press = egui::Area::new(id)
                .order(Order::Foreground)
                .fixed_pos(rect.min + vec2(SLIDE * (1.0 - k), 0.0))
                .default_size(rect.size())
                .constrain(false)
                .fade_in(false)
                .interactable(toast.shown)
                .show(ctx, |ui| {
                    ui.set_opacity(k);
                    let (rect, _) = ui.allocate_exact_size(rect.size(), Sense::hover());
                    face.show(ui, rect, note, None, t)
                })
                .inner;
            if let Some(press) = press.filter(|_| toast.shown) {
                note.read = true;
                toast.leaving = true;
                toast.shown = false;
                ctx.request_repaint();
                if press == Press::Open {
                    out = note.pane;
                }
            }
        }
        self.toasts.retain(|x| !x.leaving || x.k > 0.0);
        self.running =
            ctx.input(|i| i.focused && !i.pointer.hover_pos().is_some_and(|p| stack.contains(p)));
        if self.running
            && let Some(next) = self
                .toasts
                .iter()
                .filter(|x| x.shown)
                .filter_map(|x| x.left)
                .reduce(f64::min)
        {
            ctx.request_repaint_after(Duration::from_secs_f64(next.max(0.0)));
        }
        out
    }

    fn show_center(&mut self, ctx: &egui::Context, area: Rect, t: &Tokens) -> Option<PaneId> {
        let id = Id::unique("notify-center");
        let k = ctx.animate_bool_with_time(id, self.open, kit::anim_time(ctx) * 2.0);
        if k == 0.0 && !self.open {
            self.was_new.clear();
            return None;
        }
        let k = egui::emath::easing::cubic_out(k);
        let width = CENTER_W.min(area.width() - 2.0 * SPACE_M).max(0.0);
        let rect = Rect::from_min_max(
            pos2(area.right() - SPACE_M - width, area.top() + SPACE_M),
            pos2(area.right() - SPACE_M, area.bottom() - SPACE_M),
        );
        // The press that opened it is not a press beside it.
        if self.open && self.was_open {
            let beside = ctx.input(|i| {
                i.pointer.any_pressed()
                    && i.pointer
                        .interact_pos()
                        .is_some_and(|p| p.y >= area.top() && !rect.contains(p))
            });
            if beside || ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
                self.open = false;
                ctx.request_repaint();
            }
        }
        if self.open {
            self.was_new.clear();
            self.drawn = self.next_id;
            // Keeps the relative times right.
            ctx.request_repaint_after(Duration::from_secs(30));
        }
        let out = egui::Area::new(id)
            .order(Order::Foreground)
            .fixed_pos(rect.min + vec2(SLIDE * (1.0 - k), 0.0))
            .default_size(rect.size())
            .constrain(false)
            .fade_in(false)
            .interactable(self.open)
            .show(ctx, |ui| {
                ui.set_opacity(k);
                kit::sheet_frame(t)
                    .show(ui, |ui| {
                        // The frame's hairline takes a point on each side.
                        let size = (rect.size() - vec2(2.0, 2.0)).max(vec2(0.0, 0.0));
                        ui.set_min_size(size);
                        ui.set_max_size(size);
                        self.center_ui(ui, t)
                    })
                    .inner
            })
            .inner;
        if out.is_some() {
            self.open = false;
            ctx.request_repaint();
        }
        out
    }

    fn center_ui(&mut self, ui: &mut Ui, t: &Tokens) -> Option<PaneId> {
        ui.spacing_mut().item_spacing.y = 0.0;
        let width = ui.available_width();
        let (head, _) = ui.allocate_exact_size(vec2(width, 52.0), Sense::hover());
        let mut bar = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(head.shrink2(vec2(SPACE_M, 0.0)))
                .layout(egui::Layout::right_to_left(egui::Align::Center)),
        );
        if !self.notes.is_empty() && kit::secondary_button(&mut bar, "Clear all", t).clicked() {
            self.notes.clear();
        }
        bar.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.add_space(4.0);
            ui.add(
                egui::Label::new(egui::RichText::new("Notifications").font(kit::semibold(15.0)))
                    .truncate(),
            );
        });
        if self.notes.is_empty() {
            empty(ui, t);
            return None;
        }
        let now = SystemTime::now();
        let mut pressed = None;
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for (title, new) in [("New", true), ("Earlier", false)] {
                    let mut first = true;
                    for note in &self.notes {
                        if (!note.read || self.was_new.contains(&note.id)) != new {
                            continue;
                        }
                        if first {
                            first = false;
                            heading(ui, title, t);
                        }
                        let outer = ui.available_width();
                        let face =
                            Face::new(ui.ctx(), note, outer - 2.0 * SPACE_M, CENTER_ROWS, 72.0, t);
                        let (rect, _) = ui.allocate_exact_size(
                            vec2(outer, face.height + SPACE_S),
                            Sense::hover(),
                        );
                        if !ui.is_rect_visible(rect) {
                            continue;
                        }
                        let card = Rect::from_min_size(
                            rect.min + vec2(SPACE_M, 0.0),
                            vec2(outer - 2.0 * SPACE_M, face.height),
                        );
                        if let Some(p) = face.show(ui, card, note, Some(now), t) {
                            pressed = Some((note.id, p));
                        }
                    }
                }
                ui.add_space(4.0);
            });
        let (id, press) = pressed?;
        let i = self.notes.iter().position(|n| n.id == id)?;
        match press {
            Press::Open => {
                self.notes[i].read = true;
                self.notes[i].pane
            }
            Press::Close => {
                self.notes.remove(i);
                None
            }
        }
    }
}

fn dismiss(toasts: &mut [Toast], id: u64) {
    if let Some(x) = toasts.iter_mut().find(|x| x.id == id) {
        x.leaving = true;
        x.shown = false;
    }
}

fn heading(ui: &mut Ui, text: &str, t: &Tokens) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
    ui.painter().text(
        r.left_center() + vec2(SPACE_M + 4.0, -2.0),
        Align2::LEFT_CENTER,
        text,
        kit::semibold(kit::META),
        t.text_dim,
    );
}

fn empty(ui: &mut Ui, t: &Tokens) {
    let (r, resp) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, "Nothing needs you"));
    let c = r.center() - vec2(0.0, 40.0);
    ui.painter()
        .circle_filled(c, 22.0, t.text.gamma_multiply(0.07));
    icons::paint(ui.painter(), c, icons::BELL, 20.0, t.text_dim);
    ui.painter().text(
        c + vec2(0.0, 40.0),
        Align2::CENTER_CENTER,
        "Nothing needs you",
        kit::semibold(kit::BODY),
        t.text,
    );
    ui.painter().text(
        c + vec2(0.0, 60.0),
        Align2::CENTER_CENTER,
        "Messages from your sessions show up here",
        FontId::proportional(kit::META),
        t.text_dim,
    );
}

/// A note's text laid out for a card of a given width.
struct Face {
    title: Arc<Galley>,
    body: Option<Arc<Galley>>,
    height: f32,
}

const PAD: egui::Vec2 = vec2(14.0, 12.0);
const DISC: f32 = 28.0;
const TEXT_X: f32 = PAD.x + DISC + 12.0;

impl Face {
    /// `aside` is what the title leaves free at its right.
    fn new(
        ctx: &egui::Context,
        note: &Note,
        width: f32,
        rows: usize,
        aside: f32,
        t: &Tokens,
    ) -> Self {
        let lay = |text: &str, font, color, max_width: f32, rows| {
            let mut job =
                LayoutJob::single_section(text.to_owned(), TextFormat::simple(font, color));
            job.wrap = TextWrapping {
                max_width: max_width.max(0.0),
                max_rows: rows,
                break_anywhere: rows == 1,
                ..Default::default()
            };
            ctx.fonts_mut(|f| f.layout_job(job))
        };
        let text_w = width - TEXT_X - PAD.x;
        let title = lay(
            &note.title,
            kit::semibold(kit::BODY),
            t.text,
            text_w - aside,
            1,
        );
        let body = (!note.body.is_empty()).then(|| {
            lay(
                &note.body,
                FontId::proportional(kit::BODY),
                t.text_dim,
                text_w,
                rows,
            )
        });
        let text_h = title.size().y + body.as_ref().map_or(0.0, |b| b.size().y + 2.0);
        Self {
            title,
            body,
            height: (text_h.max(DISC) + 2.0 * PAD.y).ceil(),
        }
    }

    /// Draws the card: a toast, or with `now` a card of the center.
    fn show(
        self,
        ui: &mut Ui,
        rect: Rect,
        note: &Note,
        now: Option<SystemTime>,
        t: &Tokens,
    ) -> Option<Press> {
        let toast = now.is_none();
        let id = Id::unique(("note", toast, note.id));
        let opens = note.pane.is_some();
        // A toast without a pane still takes a click: it puts it away.
        let clickable = opens || toast;
        let sense = if clickable {
            Sense::click()
        } else {
            Sense::hover()
        };
        let mut resp = ui.interact(rect, id, sense);
        let label = if note.body.is_empty() {
            note.title.clone()
        } else {
            format!("{}: {}", note.title, note.body)
        };
        let kind = if clickable { Role::Button } else { Role::Label };
        resp.widget_info(|| WidgetInfo::labeled(kind, true, &label));
        if opens {
            resp = resp.on_hover_cursor(CursorIcon::PointingHand);
        }
        // Over a toast it would hide the ones below; the center has it all.
        if !toast && (self.title.elided || self.body.as_ref().is_some_and(|b| b.elided)) {
            resp = resp.on_hover_text(label);
        }
        let close_rect =
            Rect::from_center_size(rect.right_top() + vec2(-20.0, 20.0), vec2(24.0, 24.0));
        let close = ui.interact(close_rect, id.with("close"), Sense::click());
        close.widget_info(|| {
            WidgetInfo::labeled(Role::Button, true, format!("Dismiss {}", note.title))
        });
        let hovered = ui.rect_contains_pointer(rect);
        let p = ui.painter();

        let fill = match (toast, t.dark) {
            (true, _) => t.card,
            (false, true) => t.text.gamma_multiply(0.035),
            (false, false) => t.surface,
        };
        if toast {
            let shadow = egui::Shadow {
                offset: [0, 6],
                blur: 20,
                spread: 0,
                color: Color32::from_black_alpha(if t.dark { 110 } else { 30 }),
            };
            p.add(shadow.as_shape(rect, RADIUS_M));
        }
        p.rect_filled(rect, RADIUS_M, fill);
        if opens && hovered {
            p.rect_filled(rect, RADIUS_M, t.selected().gamma_multiply(0.5));
        }
        let edge = if resp.has_focus() { t.ring() } else { t.border };
        kit::hairline(p, rect, RADIUS_M, edge);

        let (icon, color) = note.level.look(t);
        // Beside the first lines of a long body, not halfway down.
        let disc_y = rect.center().y.min(rect.top() + 32.0);
        let disc = pos2(rect.left() + PAD.x + DISC / 2.0, disc_y);
        p.circle_filled(disc, DISC / 2.0, color.gamma_multiply(0.16));
        icons::paint(p, disc, icon, 16.0, color);
        if note.count > 1 {
            count(ui, disc + vec2(11.0, -11.0), note.count, t);
        }

        let text_h = self.title.size().y + self.body.as_ref().map_or(0.0, |b| b.size().y + 2.0);
        let at = pos2(rect.left() + TEXT_X, rect.center().y - text_h / 2.0);
        let title_y = at.y + self.title.size().y / 2.0;
        if let Some(b) = self.body {
            let y = at.y + self.title.size().y + 2.0;
            p.galley(pos2(at.x, y), b, t.text_dim);
        }
        p.galley(at, self.title, t.text);

        if hovered || resp.has_focus() || close.has_focus() {
            let c = close_rect.center();
            if close.hovered() || close.has_focus() {
                p.circle_filled(c, 11.0, t.hover);
            }
            let ink = if close.hovered() { t.text } else { t.text_dim };
            icons::paint(p, c, icons::X, 12.0, ink);
        } else if let Some(now) = now {
            p.text(
                pos2(rect.right() - PAD.x, title_y),
                Align2::RIGHT_CENTER,
                ago(note.at, now),
                FontId::proportional(kit::META),
                t.text_dim,
            );
        }

        if close.clicked() {
            Some(Press::Close)
        } else if resp.clicked() {
            Some(Press::Open)
        } else {
            None
        }
    }
}

/// How many times the same note came, on a neutral pill.
fn count(ui: &Ui, center: Pos2, n: usize, t: &Tokens) {
    let text = if n > 99 { "99+".into() } else { n.to_string() };
    let g = ui
        .painter()
        .layout_no_wrap(text, kit::semibold(11.0), t.card);
    let size = vec2((g.size().x + 8.0).max(16.0), 16.0);
    let r = Rect::from_center_size(center, size);
    ui.painter().rect_filled(r, 8.0, t.text_dim);
    ui.painter().galley(r.center() - g.size() / 2.0, g, t.card);
}

fn ago(at: SystemTime, now: SystemTime) -> String {
    let s = now.duration_since(at).map_or(0, |d| d.as_secs());
    match s {
        0..60 => "just now".into(),
        60..3600 => format!("{} min ago", s / 60),
        3600..86400 => format!("{} h ago", s / 3600),
        _ => format!("{} d ago", s / 86400),
    }
}

/// Plain text from anything a server sent: no escape sequences, no control
/// or direction-override characters, line breaks kept.
fn clean(s: &str) -> String {
    let mut out = String::new();
    let mut left = MAX_CHARS;
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        let c = match c {
            '\u{1b}' => {
                match it.next() {
                    // CSI: parameters, then one final byte.
                    Some('[') => {
                        it.find(|c| ('@'..='~').contains(c));
                    }
                    // OSC: ends with BEL or ESC \.
                    Some(']') => {
                        let end = it.find(|c| matches!(c, '\u{7}' | '\u{1b}'));
                        if end == Some('\u{1b}') {
                            it.next_if_eq(&'\\');
                        }
                    }
                    _ => {}
                }
                continue;
            }
            '\t' => ' ',
            '\r' if it.peek() == Some(&'\n') => continue,
            '\n' | '\r' => '\n',
            '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => continue,
            c if c.is_control() => continue,
            c => c,
        };
        if left == 0 {
            out.push('…');
            break;
        }
        left -= 1;
        out.push(c);
    }
    out.trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::DARK;
    use egui::{Event, PointerButton, RawInput};

    const AREA: Rect = Rect::from_min_max(pos2(0.0, 40.0), pos2(1000.0, 800.0));
    const PANE: PaneId = PaneId(7);
    /// On the first toast, off its close button.
    const TOAST: Pos2 = pos2(800.0, 70.0);

    /// A center on a window whose clock the test moves.
    struct Stage {
        ctx: egui::Context,
        c: Center,
        time: f64,
        focused: bool,
        wake: Duration,
    }

    impl Stage {
        fn new() -> Self {
            let ctx = egui::Context::default();
            crate::fonts::install_fonts(&ctx);
            crate::theme::apply(&ctx, &DARK);
            ctx.global_style_mut(|s| s.animation_time = 0.0);
            let mut s = Self {
                ctx,
                c: Center::default(),
                time: 0.0,
                focused: true,
                wake: Duration::MAX,
            };
            s.frame(vec![]);
            s
        }

        fn frame(&mut self, events: Vec<Event>) -> Option<Action> {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 800.0))),
                time: Some(self.time),
                focused: self.focused,
                events,
                ..Default::default()
            };
            let mut out = None;
            let mut o = self.ctx.run_ui(input, |ui| {
                out = out.or(self.c.show(ui.ctx(), AREA, &DARK));
            });
            o.textures_delta.clear();
            self.wake = o.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
            out
        }

        /// Lets new toasts appear, then moves the clock.
        fn pass(&mut self, secs: f64) {
            for _ in 0..3 {
                self.frame(vec![]);
            }
            self.time += secs;
            self.frame(vec![]);
        }

        fn hover(&mut self, at: Pos2) {
            self.frame(vec![Event::PointerMoved(at)]);
        }

        fn click(&mut self, at: Pos2) -> Option<Action> {
            self.pass(0.0);
            self.hover(at);
            let button = |pressed| Event::PointerButton {
                pos: at,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            let a = self.frame(vec![button(true)]);
            a.or(self.frame(vec![button(false)]))
        }

        fn toasts(&self) -> Vec<&str> {
            let shown = self.c.toasts.iter().filter(|x| x.shown);
            shown
                .map(|x| &self.c.notes.iter().find(|n| n.id == x.id).unwrap().title[..])
                .collect()
        }
    }

    #[test]
    fn a_repeated_unread_note_is_counted_and_comes_back_up() {
        let mut c = Center::default();
        c.push(Level::Warning, "Lost", "r1", None);
        c.push(Level::Info, "Other", "", None);
        c.push(Level::Warning, "Lost", "r1", None);
        let n: Vec<_> = c.notes().map(|n| (&n.title[..], n.count)).collect();
        assert_eq!(n, [("Lost", 2), ("Other", 1)]);
        assert_eq!(c.unread(), 2);
        // Another pane, or a note already read, is a new note.
        c.push(Level::Warning, "Lost", "r1", Some(PANE));
        c.seen(PANE);
        c.push(Level::Warning, "Lost", "r1", Some(PANE));
        assert_eq!(c.notes().count(), 4);
        assert_eq!(c.unread(), 3);
    }

    #[test]
    fn seen_reads_the_pane_and_forget_keeps_its_notes() {
        let mut s = Stage::new();
        s.c.push(Level::Danger, "a", "", Some(PANE));
        s.c.push(Level::Danger, "b", "", Some(PaneId(8)));
        s.pass(0.0);
        s.c.seen(PANE);
        s.pass(0.0);
        assert_eq!(s.toasts(), ["b"]);
        assert_eq!(s.c.unread(), 1);
        s.c.forget(PaneId(8));
        assert_eq!(s.c.notes().count(), 2);
        assert_eq!(s.click(TOAST), None);
    }

    #[test]
    fn toasts_leave_after_their_level_and_stay_unread() {
        let mut s = Stage::new();
        for (l, n) in [
            (Level::Info, "info"),
            (Level::Success, "success"),
            (Level::Warning, "warning"),
            (Level::Danger, "danger"),
        ] {
            s.c.push(l, n, "", None);
        }
        s.pass(4.9);
        assert_eq!(s.toasts().len(), 4);
        s.pass(0.2);
        assert_eq!(s.toasts(), ["danger", "warning"]);
        s.pass(3.0);
        assert_eq!(s.toasts(), ["danger"]);
        s.pass(3600.0);
        assert_eq!(s.toasts(), ["danger"]);
        assert_eq!(s.c.unread(), 4);
    }

    #[test]
    fn it_sleeps_until_the_next_toast_leaves() {
        let mut s = Stage::new();
        s.c.push(Level::Info, "a", "", None);
        s.pass(1.0);
        s.pass(0.0);
        assert!(s.wake > Duration::from_secs(3), "{:?}", s.wake);
        assert!(s.wake <= Duration::from_secs(4), "{:?}", s.wake);
        s.pass(5.0);
        s.pass(0.0);
        assert!(s.wake > Duration::from_secs(3600), "{:?}", s.wake);
    }

    #[test]
    fn the_clock_stops_under_the_pointer_and_without_focus() {
        let mut s = Stage::new();
        s.c.push(Level::Info, "a", "", None);
        s.pass(0.0);
        s.hover(TOAST);
        s.pass(60.0);
        assert_eq!(s.toasts(), ["a"]);
        s.hover(pos2(10.0, 700.0));
        s.focused = false;
        s.pass(60.0);
        assert_eq!(s.toasts(), ["a"]);
        s.focused = true;
        s.pass(4.0);
        assert_eq!(s.toasts(), ["a"]);
        s.pass(1.1);
        assert!(s.toasts().is_empty());
    }

    #[test]
    fn four_show_and_the_rest_wait_with_their_clock_stopped() {
        let mut s = Stage::new();
        for n in ["1", "2", "3", "4", "5"] {
            s.c.push(Level::Info, n, "", None);
        }
        s.pass(5.1);
        s.pass(4.0);
        assert_eq!(s.toasts(), ["1"]);
        s.pass(1.1);
        assert!(s.toasts().is_empty());
    }

    #[test]
    fn animations_come_to_rest() {
        let mut s = Stage::new();
        s.ctx.global_style_mut(|s| s.animation_time = 0.1);
        let settle = |s: &mut Stage| {
            for _ in 0..30 {
                s.time += 0.02;
                s.frame(vec![]);
            }
        };
        s.c.push(Level::Info, "a", "", None);
        settle(&mut s);
        assert_eq!(s.c.toasts[0].k, 1.0);
        assert!(s.wake > Duration::from_secs(1), "{:?}", s.wake);
        s.time += 5.0;
        settle(&mut s);
        assert!(s.c.toasts.is_empty());
        s.c.open = true;
        settle(&mut s);
        s.c.open = false;
        settle(&mut s);
        assert!(s.c.was_new.is_empty());
        assert!(s.wake > Duration::from_secs(3600), "{:?}", s.wake);
    }

    #[test]
    fn only_the_newest_notes_are_kept() {
        let mut c = Center::default();
        for i in 0..MAX_NOTES + 5 {
            c.push(Level::Danger, i.to_string(), "", None);
        }
        assert_eq!(c.notes().count(), MAX_NOTES);
        assert_eq!(c.notes().last().unwrap().title, "5");
        assert_eq!(c.toasts.len(), MAX_NOTES);
    }

    #[test]
    fn clicking_a_toast_goes_to_its_pane() {
        let mut s = Stage::new();
        s.c.push(Level::Danger, "a", "body", Some(PANE));
        assert_eq!(s.click(TOAST), Some(Action::GoTo(PANE)));
        s.pass(0.0);
        assert!(s.toasts().is_empty());
        assert_eq!(s.c.unread(), 0);
    }

    #[test]
    fn the_close_button_puts_a_toast_away_without_opening_it() {
        let mut s = Stage::new();
        s.c.push(Level::Danger, "a", "body", Some(PANE));
        assert_eq!(s.click(pos2(1000.0 - 12.0 - 20.0, 52.0 + 20.0)), None);
        s.pass(0.0);
        assert!(s.toasts().is_empty());
        assert_eq!((s.c.unread(), s.c.notes().count()), (0, 1));
    }

    #[test]
    fn the_center_reads_what_it_showed_when_it_closes() {
        let mut s = Stage::new();
        s.c.push(Level::Danger, "a", "", None);
        s.c.open = true;
        s.pass(0.0);
        assert!(s.toasts().is_empty());
        assert_eq!(s.c.unread(), 1);
        // Came in after the last frame: nobody saw it.
        s.c.push(Level::Danger, "late", "", None);
        s.c.open = false;
        s.pass(0.0);
        assert_eq!(s.c.unread(), 1);
        assert_eq!(s.toasts(), ["late"]);
    }

    #[test]
    fn esc_and_a_click_beside_close_the_center() {
        let mut s = Stage::new();
        s.c.open = true;
        s.click(pos2(500.0, 20.0));
        assert!(s.c.open, "the title row is not beside it");
        s.click(pos2(900.0, 600.0));
        assert!(s.c.open, "a click inside");
        s.click(pos2(100.0, 400.0));
        assert!(!s.c.open);
        s.c.open = true;
        s.pass(0.0);
        s.frame(vec![Event::Key {
            key: Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }]);
        assert!(!s.c.open);
    }

    #[test]
    fn a_card_in_the_center_opens_its_pane_or_is_removed() {
        let mut s = Stage::new();
        s.c.push(Level::Danger, "a", "", Some(PANE));
        s.c.open = true;
        // Under the 52 pt header and the 28 pt heading.
        let card = pos2(700.0, 52.0 + 1.0 + 52.0 + 28.0 + 24.0);
        assert_eq!(s.click(card), Some(Action::GoTo(PANE)));
        assert!(!s.c.open);
        assert_eq!(s.c.unread(), 0);
        s.c.open = true;
        let close = pos2(
            1000.0 - 12.0 - 1.0 - 12.0 - 20.0,
            52.0 + 1.0 + 52.0 + 28.0 + 20.0,
        );
        assert_eq!(s.click(close), None);
        assert_eq!(s.c.notes().count(), 0);
        assert!(s.c.open);
    }

    #[test]
    fn relative_times() {
        let now = SystemTime::now();
        for (secs, want) in [
            (0, "just now"),
            (59, "just now"),
            (300, "5 min ago"),
            (7300, "2 h ago"),
            (3 * 86400 + 5, "3 d ago"),
        ] {
            assert_eq!(ago(now - Duration::from_secs(secs), now), want);
        }
        assert_eq!(ago(now + Duration::from_secs(90), now), "just now");
    }

    #[test]
    fn bodies_become_plain_text() {
        assert_eq!(
            clean("\u{1b}[31mdenied\u{1b}[0m\r\nby\tacl\u{7}\u{202e}\n"),
            "denied\nby acl"
        );
        assert_eq!(clean("\u{1b}]0;title\u{7}ok\u{1b}]8;;x\u{1b}\\!"), "ok!");
        assert_eq!(clean("\u{1b}]0;title\u{7}\\\\nas"), "\\\\nas");
        assert_eq!(
            clean(&"é".repeat(MAX_CHARS + 9)).chars().count(),
            MAX_CHARS + 1
        );
    }
}
