#![allow(dead_code)] // TEMP: screens adopt the kit in tasks 5-10; removed in task 11
//! Shared components: every screen draws its buttons, fields, switches and
//! menus through these, so the whole app has one look.

use crate::session::PaneStatus;
use crate::theme::{RADIUS_M, RADIUS_S, Tokens};
use crate::ui::icons;
use egui::{
    Align2, Color32, CornerRadius, FontFamily, FontId, Painter, Pos2, Rect, Response, Sense,
    Stroke, StrokeKind, Ui, Vec2, vec2,
};

pub const BODY: f32 = 12.5;
pub const ICON: f32 = 16.0;
const ANIM: f32 = 0.12;

/// The colour of an icon button's glyph.
pub fn icon_color(on: bool, hovered: bool, enabled: bool, t: &Tokens) -> Color32 {
    if !enabled {
        t.text_dim.gamma_multiply(0.4)
    } else if on {
        t.accent
    } else if hovered {
        t.text
    } else {
        t.text_dim
    }
}

/// A 28x28 ghost button showing one icon, with a tooltip.
pub fn icon_button(ui: &mut Ui, icon: char, tip: &str, on: bool, t: &Tokens) -> Response {
    icon_button_sized(ui, icon, tip, on, true, 28.0, t)
}

pub fn icon_button_sized(
    ui: &mut Ui,
    icon: char,
    tip: &str,
    on: bool,
    enabled: bool,
    size: f32,
    t: &Tokens,
) -> Response {
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), sense);
    paint_icon_button(ui, rect, &resp, icon, on, enabled, t);
    resp.on_hover_text(tip)
}

/// Paints an icon button into an already allocated rect.
pub fn paint_icon_button(
    ui: &Ui,
    rect: Rect,
    resp: &Response,
    icon: char,
    on: bool,
    enabled: bool,
    t: &Tokens,
) {
    let hovered = enabled && resp.hovered();
    let k = ui
        .ctx()
        .animate_bool_with_time(resp.id.with("h"), hovered, ANIM);
    if on {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(RADIUS_S), t.selected());
    } else if k > 0.0 {
        ui.painter().rect_filled(
            rect,
            CornerRadius::same(RADIUS_S),
            t.hover.gamma_multiply(k),
        );
    }
    icons::paint(
        ui.painter(),
        rect.center(),
        icon,
        ICON,
        icon_color(on, hovered, enabled, t),
    );
}

fn filled_button(
    ui: &mut Ui,
    icon: Option<char>,
    label: &str,
    fill: Color32,
    fg: Color32,
    hover: Color32,
) -> Response {
    let font = FontId::new(
        BODY,
        FontFamily::Name(crate::fonts::FAMILY_UI_MEDIUM.into()),
    );
    let galley = ui.painter().layout_no_wrap(label.to_string(), font, fg);
    let icon_w = if icon.is_some() { ICON + 6.0 } else { 0.0 };
    let size = vec2(galley.size().x + icon_w + 24.0, 30.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let k = ui
        .ctx()
        .animate_bool_with_time(resp.id.with("h"), resp.hovered(), ANIM);
    let bg = lerp(fill, hover, k);
    ui.painter()
        .rect_filled(rect, CornerRadius::same(RADIUS_S), bg);
    if resp.has_focus() {
        focus_ring(ui.painter(), rect, ui_tokens(ui));
    }
    let mut x = rect.left() + 12.0;
    if let Some(i) = icon {
        icons::paint(
            ui.painter(),
            egui::pos2(x + ICON / 2.0, rect.center().y),
            i,
            ICON,
            fg,
        );
        x += icon_w;
    }
    ui.painter().galley(
        egui::pos2(x, rect.center().y - galley.size().y / 2.0),
        galley,
        fg,
    );
    resp
}

fn ui_tokens(ui: &Ui) -> Tokens {
    crate::theme::tokens(ui.visuals().dark_mode)
}

fn lerp(a: Color32, b: Color32, k: f32) -> Color32 {
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * k).round() as u8;
    Color32::from_rgba_unmultiplied(
        m(a.r(), b.r()),
        m(a.g(), b.g()),
        m(a.b(), b.b()),
        m(a.a(), b.a()),
    )
}

fn focus_ring(p: &Painter, rect: Rect, t: Tokens) {
    p.rect_stroke(
        rect.expand(2.0),
        CornerRadius::same(RADIUS_S + 2),
        Stroke::new(2.0, t.accent.gamma_multiply(0.6)),
        StrokeKind::Outside,
    );
}

/// The main action of a screen or dialog.
pub fn primary_button(ui: &mut Ui, label: &str, t: &Tokens) -> Response {
    filled_button(
        ui,
        None,
        label,
        t.accent,
        Color32::WHITE,
        t.accent.gamma_multiply(0.85),
    )
}

pub fn primary_button_icon(ui: &mut Ui, icon: char, label: &str, t: &Tokens) -> Response {
    filled_button(
        ui,
        Some(icon),
        label,
        t.accent,
        Color32::WHITE,
        t.accent.gamma_multiply(0.85),
    )
}

pub fn secondary_button(ui: &mut Ui, label: &str, t: &Tokens) -> Response {
    filled_button(ui, None, label, t.field, t.text, t.hover)
}

pub fn secondary_button_icon(ui: &mut Ui, icon: char, label: &str, t: &Tokens) -> Response {
    filled_button(ui, Some(icon), label, t.field, t.text, t.hover)
}

pub fn danger_button(ui: &mut Ui, label: &str, t: &Tokens) -> Response {
    filled_button(
        ui,
        None,
        label,
        t.danger,
        Color32::WHITE,
        t.danger.gamma_multiply(0.85),
    )
}

/// A filled search field with a leading magnifying glass.
pub fn search_field(
    ui: &mut Ui,
    text: &mut String,
    hint: &str,
    id: egui::Id,
    t: &Tokens,
) -> Response {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(width, 30.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::same(RADIUS_S), t.field);
    icons::paint(
        ui.painter(),
        egui::pos2(rect.left() + 16.0, rect.center().y),
        icons::SEARCH,
        14.0,
        t.text_dim,
    );
    let inner = Rect::from_min_max(
        egui::pos2(rect.left() + 30.0, rect.top()),
        egui::pos2(rect.right() - 8.0, rect.bottom()),
    );
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    let resp = child.add(
        egui::TextEdit::singleline(text)
            .id(id)
            .hint_text(hint)
            .frame(egui::Frame::NONE)
            .desired_width(inner.width())
            .font(FontId::proportional(BODY)),
    );
    if resp.has_focus() {
        focus_ring(ui.painter(), rect, *t);
    }
    resp
}

/// A segmented control. Returns true when the value changed.
pub fn segmented<T: PartialEq + Copy>(
    ui: &mut Ui,
    value: &mut T,
    options: &[(T, Option<char>, &str)],
    t: &Tokens,
) -> bool {
    let font = FontId::proportional(BODY);
    let widths: Vec<f32> = options
        .iter()
        .map(|(_, icon, label)| {
            let w = if label.is_empty() {
                0.0
            } else {
                ui.painter()
                    .layout_no_wrap(label.to_string(), font.clone(), t.text)
                    .size()
                    .x
            };
            w + if icon.is_some() {
                ICON + if label.is_empty() { 0.0 } else { 6.0 }
            } else {
                0.0
            } + 20.0
        })
        .collect();
    let total: f32 = widths.iter().sum::<f32>() + 4.0;
    let (rect, _) = ui.allocate_exact_size(vec2(total, 28.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::same(RADIUS_S), t.field);
    let mut x = rect.left() + 2.0;
    let mut changed = false;
    for (i, ((v, icon, label), w)) in options.iter().zip(&widths).enumerate() {
        let r = Rect::from_min_size(
            egui::pos2(x, rect.top() + 2.0),
            vec2(*w, rect.height() - 4.0),
        );
        let resp = ui.interact(
            r,
            ui.scope_id()
                .with(("seg", i, rect.min.x as i32, rect.min.y as i32)),
            Sense::click(),
        );
        let selected = *value == *v;
        if selected {
            ui.painter().rect_filled(
                r,
                CornerRadius::same(RADIUS_S - 2),
                if t.dark { t.hover } else { t.card },
            );
        } else if resp.hovered() {
            ui.painter().rect_filled(
                r,
                CornerRadius::same(RADIUS_S - 2),
                t.hover.gamma_multiply(0.5),
            );
        }
        let fg = if selected { t.text } else { t.text_dim };
        let lw = if label.is_empty() {
            0.0
        } else {
            w - 20.0 - if icon.is_some() { ICON + 6.0 } else { 0.0 }
        };
        let content_w = lw
            + if icon.is_some() {
                ICON + if label.is_empty() { 0.0 } else { 6.0 }
            } else {
                0.0
            };
        let mut cx = r.center().x - content_w / 2.0;
        if let Some(ic) = icon {
            icons::paint(
                ui.painter(),
                egui::pos2(cx + ICON / 2.0, r.center().y),
                *ic,
                14.0,
                fg,
            );
            cx += ICON + 6.0;
        }
        if !label.is_empty() {
            ui.painter().text(
                egui::pos2(cx, r.center().y),
                Align2::LEFT_CENTER,
                *label,
                font.clone(),
                fg,
            );
        }
        if resp.clicked() && !selected {
            *value = *v;
            changed = true;
        }
        let resp = if label.is_empty() {
            resp
        } else {
            resp.on_hover_text(*label)
        };
        let _ = resp;
        x += w;
    }
    changed
}

/// An iOS-style switch.
pub fn toggle(ui: &mut Ui, on: &mut bool, t: &Tokens) -> Response {
    let (rect, mut resp) = ui.allocate_exact_size(vec2(36.0, 20.0), Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let k = ui.ctx().animate_bool_with_time(resp.id, *on, ANIM);
    let track = lerp(t.hover, t.accent, k);
    ui.painter()
        .rect_filled(rect, CornerRadius::same(10), track);
    let x = egui::lerp((rect.left() + 10.0)..=(rect.right() - 10.0), k);
    ui.painter()
        .circle_filled(egui::pos2(x, rect.center().y), 8.0, Color32::WHITE);
    if resp.has_focus() {
        focus_ring(ui.painter(), rect, *t);
    }
    resp
}

/// A settings row: label (and optional help) on the left, a switch on the right.
pub fn toggle_row(
    ui: &mut Ui,
    on: &mut bool,
    label: &str,
    help: Option<&str>,
    t: &Tokens,
) -> Response {
    let mut out = None;
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.set_max_width((ui.available_width() - 56.0).max(120.0));
            ui.add(egui::Label::new(egui::RichText::new(label).size(BODY)).wrap());
            if let Some(h) = help {
                ui.add(
                    egui::Label::new(egui::RichText::new(h).size(11.0).color(t.text_dim)).wrap(),
                );
            }
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            out = Some(toggle(ui, on, t));
        });
    });
    out.expect("toggle drawn")
}

/// A menu entry with an optional icon and shortcut.
pub fn menu_item(
    ui: &mut Ui,
    icon: Option<char>,
    label: &str,
    shortcut: Option<&str>,
    t: &Tokens,
) -> Response {
    let width = ui.available_width().max(180.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 28.0), Sense::click());
    if resp.hovered() {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(RADIUS_S), t.hover);
    }
    let mut x = rect.left() + 8.0;
    if let Some(i) = icon {
        icons::paint(
            ui.painter(),
            egui::pos2(x + 8.0, rect.center().y),
            i,
            15.0,
            t.text_dim,
        );
        x += 24.0;
    }
    ui.painter().text(
        egui::pos2(x, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(BODY),
        t.text,
    );
    if let Some(s) = shortcut {
        ui.painter().text(
            egui::pos2(rect.right() - 8.0, rect.center().y),
            Align2::RIGHT_CENTER,
            s,
            FontId::proportional(11.5),
            t.text_dim,
        );
    }
    if resp.clicked() {
        ui.close();
    }
    resp
}

/// A small rounded label (LOCAL, SIM, MULTI, AGENT…).
pub fn chip(ui: &mut Ui, text: &str, color: Color32) -> Response {
    let font = FontId::new(
        10.0,
        FontFamily::Name(crate::fonts::FAMILY_UI_SEMIBOLD.into()),
    );
    let galley = ui.painter().layout_no_wrap(text.to_string(), font, color);
    let (rect, resp) = ui.allocate_exact_size(galley.size() + vec2(10.0, 4.0), Sense::click());
    paint_chip(ui.painter(), rect, galley, color);
    resp
}

/// Paints a chip at `left_center`; returns its rect.
pub fn chip_at(p: &Painter, left_center: Pos2, text: &str, color: Color32) -> Rect {
    let font = FontId::new(
        10.0,
        FontFamily::Name(crate::fonts::FAMILY_UI_SEMIBOLD.into()),
    );
    let galley = p.layout_no_wrap(text.to_string(), font, color);
    let size = galley.size() + vec2(10.0, 4.0);
    let rect = Rect::from_min_size(left_center - vec2(0.0, size.y / 2.0), size);
    paint_chip(p, rect, galley, color);
    rect
}

fn paint_chip(p: &Painter, rect: Rect, galley: std::sync::Arc<egui::Galley>, color: Color32) {
    p.rect_filled(rect, CornerRadius::same(4), color.gamma_multiply(0.16));
    p.galley(rect.min + vec2(5.0, 2.0), galley, color);
}

/// A round count badge.
pub fn badge(p: &Painter, center: Pos2, n: usize, t: &Tokens) {
    let s = if n > 99 {
        "99+".to_string()
    } else {
        n.to_string()
    };
    let font = FontId::new(
        9.5,
        FontFamily::Name(crate::fonts::FAMILY_UI_SEMIBOLD.into()),
    );
    let galley = p.layout_no_wrap(s, font, Color32::WHITE);
    let w = (galley.size().x + 8.0).max(15.0);
    let r = Rect::from_center_size(center, vec2(w, 15.0));
    p.rect_filled(r, CornerRadius::same(8), t.danger);
    p.galley(r.center() - galley.size() / 2.0, galley, Color32::WHITE);
}

/// The connection-state dot used in lists, tabs and cards.
pub fn status_dot(p: &Painter, center: Pos2, s: Option<&PaneStatus>, t: &Tokens) {
    match s {
        Some(PaneStatus::Connected) => p.circle_filled(center, 3.5, t.success),
        Some(PaneStatus::Connecting) => p.circle_filled(center, 3.5, t.warning),
        Some(PaneStatus::Error(_)) => p.circle_filled(center, 3.5, t.danger),
        _ => p.circle_stroke(
            center,
            3.0,
            Stroke::new(1.0, t.text_dim.gamma_multiply(0.7)),
        ),
    };
}

/// The frame of a card (host card, settings group).
pub fn card_frame(t: &Tokens) -> egui::Frame {
    egui::Frame::new()
        .fill(t.card)
        .corner_radius(CornerRadius::same(RADIUS_M))
        .stroke(if t.dark {
            Stroke::NONE
        } else {
            Stroke::new(1.0, t.border)
        })
        .inner_margin(egui::Margin::same(12))
}

/// A small uppercase section title.
pub fn section_header(ui: &mut Ui, text: &str, t: &Tokens) {
    ui.add_space(4.0);
    ui.label(
        egui::RichText::new(text.to_uppercase())
            .size(10.5)
            .family(FontFamily::Name(crate::fonts::FAMILY_UI_SEMIBOLD.into()))
            .color(t.text_dim),
    );
    ui.add_space(2.0);
}

/// A screen or dialog title.
pub fn title(ui: &mut Ui, text: &str) {
    ui.label(
        egui::RichText::new(text)
            .size(20.0)
            .family(FontFamily::Name(crate::fonts::FAMILY_UI_SEMIBOLD.into())),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::DARK;
    use egui::{Event, PointerButton, Pos2, RawInput};

    /// Runs `f` for three frames, clicking at the centre of the rect `f`
    /// reports on the first frame. Returns what `f` returned on the last.
    fn click_through<R>(mut f: impl FnMut(&mut egui::Ui) -> (egui::Rect, R)) -> R {
        let ctx = egui::Context::default();
        let mut target = Pos2::ZERO;
        let mut last = None;
        for frame in 0..4 {
            let mut input = RawInput::default();
            match frame {
                1 => input.events.push(Event::PointerMoved(target)),
                2 => input.events.push(Event::PointerButton {
                    pos: target,
                    button: PointerButton::Primary,
                    pressed: true,
                    modifiers: Default::default(),
                }),
                3 => input.events.push(Event::PointerButton {
                    pos: target,
                    button: PointerButton::Primary,
                    pressed: false,
                    modifiers: Default::default(),
                }),
                _ => {}
            }
            let mut out = ctx.run_ui(input, |ui| {
                let (rect, r) = f(ui);
                target = rect.center();
                last = Some(r);
            });
            out.textures_delta.clear();
        }
        last.unwrap()
    }

    #[test]
    fn icon_color_states() {
        let t = DARK;
        assert_eq!(
            icon_color(false, false, false, &t),
            t.text_dim.gamma_multiply(0.4)
        );
        assert_eq!(icon_color(false, false, true, &t), t.text_dim);
        assert_eq!(icon_color(false, true, true, &t), t.text);
        assert_eq!(icon_color(true, false, true, &t), t.accent);
        assert_eq!(icon_color(true, true, true, &t), t.accent);
    }

    #[derive(Clone, Copy, PartialEq, Debug)]
    enum V {
        A,
        B,
    }

    #[test]
    fn segmented_reports_change() {
        let mut v = V::A;
        let mut changed = false;
        click_through(|ui| {
            let t = DARK;
            // Click the second option: report its rect.
            let before = ui.cursor().min;
            changed |= segmented(
                ui,
                &mut v,
                &[(V::A, None, "Aaaa"), (V::B, None, "Bbbb")],
                &t,
            );
            let r = ui.min_rect();
            let second = egui::Rect::from_min_max(
                egui::pos2(before.x + r.width() * 0.75 - 1.0, r.top()),
                egui::pos2(before.x + r.width() * 0.75 + 1.0, r.bottom()),
            );
            (second, ())
        });
        assert!(changed);
        assert_eq!(v, V::B);
    }

    #[test]
    fn toggle_flips() {
        let mut on = false;
        click_through(|ui| {
            let r = toggle(ui, &mut on, &DARK);
            (r.rect, ())
        });
        assert!(on);
    }
}
