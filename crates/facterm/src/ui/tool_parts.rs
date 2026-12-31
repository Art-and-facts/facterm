//! Pieces the tool windows share, built on `kit`: form rows and fields,
//! selectable rows and table cells, state and notice lines, empty states.

use crate::theme::{RADIUS_S, SPACE_M, SPACE_S, Tokens};
use crate::ui::{icons, kit};
use egui::{
    Align, Color32, FontId, Layout, Margin, Rect, Response, RichText, Sense, Stroke, StrokeKind,
    TextEdit, Ui, UiBuilder, pos2, vec2,
};

/// The label column of a form.
pub const LABEL: f32 = 112.0;
/// A one-line row, and a row with a second line.
pub const ROW: f32 = 30.0;
pub const ROW_TALL: f32 = 44.0;
const FIELD: f32 = 28.0;

/// A tool window that opens in the middle at `size`, but never larger than the app.
pub fn window<'a>(
    ctx: &egui::Context,
    title: &'a str,
    open: &'a mut bool,
    size: [f32; 2],
) -> egui::Window<'a> {
    // Room for the title bar, the margins and a gap to the app's edges.
    let most = ctx.content_rect().size() - vec2(56.0, 96.0);
    let size = egui::Vec2::from(size).min(most);
    let pos = ctx.content_rect().center() - (size + vec2(32.0, 76.0)) / 2.0;
    let style = ctx.global_style();
    let t = crate::theme::tokens(style.visuals.dark_mode);
    // A step darker than what floats, so cards and controls stand out on it.
    let frame = egui::Frame::window(&style).fill(t.surface);
    egui::Window::new(title)
        .frame(frame)
        .title_frame(frame.inner_margin(Margin::symmetric(16, 10)))
        .open(open)
        .collapsible(false)
        .default_pos(pos)
        .default_size(size)
        .max_size(most)
}

/// The frame of a modal dialog.
pub fn dialog_frame(t: &Tokens) -> egui::Frame {
    kit::sheet_frame(t)
        .fill(t.surface)
        .inner_margin(Margin::same(20))
}

/// Two panes with a hairline between them; the left one is `left` wide.
/// Both take the whole available height, so their content must scroll.
pub fn split(ui: &mut Ui, left: f32, t: &Tokens) -> [Ui; 2] {
    let rect = ui.available_rect_before_wrap();
    ui.allocate_rect(rect, Sense::hover());
    let x = rect.left() + left + SPACE_M;
    ui.painter()
        .vline(x, rect.y_range(), Stroke::new(1.0, t.border));
    let l = Rect::from_min_max(rect.min, pos2(rect.left() + left, rect.bottom()));
    let r = Rect::from_min_max(pos2(x + SPACE_M, rect.top()), rect.max);
    [l, r].map(|rect| {
        let mut child = ui.new_child(
            UiBuilder::new()
                .max_rect(rect)
                .layout(Layout::top_down(Align::Min)),
        );
        // Focus rings reach a little past their control.
        child.shrink_clip_rect(rect.expand(3.0));
        child
    })
}

fn field_frame(ui: &Ui, rect: Rect, resp: &Response, t: &Tokens) {
    let color = if resp.has_focus() { t.ring() } else { t.border };
    kit::hairline(ui.painter(), rect, RADIUS_S, color);
}

/// A one-line text field, `width` wide.
pub fn field(ui: &mut Ui, edit: TextEdit<'_>, width: f32, t: &Tokens) -> Response {
    let resp = ui.add_sized(
        [width, FIELD],
        edit.align(egui::Align2::LEFT_CENTER)
            .desired_width(width)
            .min_size(vec2(width, FIELD))
            .frame(field_fill(t).inner_margin(Margin::symmetric(8, 0))),
    );
    field_frame(ui, resp.rect, &resp, t);
    resp
}

/// A field of several lines, as wide as the room it has.
pub fn text_area(ui: &mut Ui, edit: TextEdit<'_>, t: &Tokens) -> Response {
    let resp = ui.add(
        edit.desired_width(f32::INFINITY)
            .frame(field_fill(t).inner_margin(Margin::symmetric(8, 6))),
    );
    field_frame(ui, resp.rect, &resp, t);
    resp
}

fn field_fill(t: &Tokens) -> egui::Frame {
    egui::Frame::new().fill(t.field).corner_radius(RADIUS_S)
}

/// Names a control for screen readers when no text of its own does it.
pub fn named(resp: Response, name: &str) -> Response {
    resp.ctx
        .accesskit_node_builder(resp.id, |n| n.set_label(name));
    resp
}

/// A form row: the label on the shared column, then its controls.
pub fn form_row<R>(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.horizontal(|ui| {
        kit::field_label(ui, label, LABEL);
        add(ui)
    })
    .inner
}

/// A checkbox whose box shows on every surface.
pub fn check(ui: &mut Ui, on: &mut bool, label: &str, t: &Tokens) -> Response {
    ui.scope(|ui| {
        let w = &mut ui.visuals_mut().widgets;
        for v in [&mut w.inactive, &mut w.hovered, &mut w.active] {
            v.bg_stroke = Stroke::new(1.0, t.text_dim.gamma_multiply(0.6));
            if *on {
                v.bg_fill = t.accent;
                v.bg_stroke.color = t.accent;
                v.fg_stroke = Stroke::new(1.5, t.on_accent);
            }
        }
        let r = ui.checkbox(on, label);
        focus_edge(ui, &r, t);
        r
    })
    .inner
}

/// Reads back a number shown in words: "Every 6 h" is 6, "Never" is 0.
pub fn leading_number(s: &str) -> Option<f64> {
    let digits: String = s.chars().filter(char::is_ascii_digit).collect();
    if digits.is_empty() {
        Some(0.0)
    } else {
        digits.parse().ok()
    }
}

/// The outline of a control that has the keyboard.
pub fn focus_edge(ui: &Ui, resp: &Response, t: &Tokens) {
    if resp.has_focus() {
        ui.painter().rect_stroke(
            resp.rect.expand(1.0),
            RADIUS_S,
            Stroke::new(1.5, t.ring()),
            StrokeKind::Inside,
        );
    }
}

/// A row that takes a click, with the neutral plate when it is hovered or
/// `selected`. `add` draws its content over it.
pub fn row(
    ui: &mut Ui,
    label: &str,
    selected: bool,
    height: f32,
    t: &Tokens,
    add: impl FnOnce(&mut Ui),
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
    let enabled = ui.is_enabled();
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, enabled, selected, label));
    if ui.is_rect_visible(rect) {
        if selected {
            ui.painter().rect_filled(rect, RADIUS_S, t.selected());
        } else if ui.rect_contains_pointer(rect) {
            ui.painter()
                .rect_filled(rect, RADIUS_S, t.selected().gamma_multiply(0.5));
        }
        focus_edge(ui, &resp, t);
    }
    let mut child = ui.new_child(
        UiBuilder::new()
            .max_rect(rect.shrink2(vec2(SPACE_S, 0.0)))
            .layout(Layout::left_to_right(Align::Center)),
    );
    // A selectable label would take the row's click.
    child.style_mut().interaction.selectable_labels = false;
    add(&mut child);
    resp
}

/// Cuts `rect` into columns. A width of 0 shares what the others leave.
pub fn columns<const N: usize>(rect: Rect, widths: [f32; N]) -> [Rect; N] {
    let fixed: f32 = widths.iter().sum::<f32>() + SPACE_M * (N as f32 - 1.0);
    let flex = widths.iter().filter(|w| **w == 0.0).count().max(1) as f32;
    let rest = ((rect.width() - fixed) / flex).max(0.0);
    let mut x = rect.left();
    widths.map(|w| {
        let w = if w == 0.0 { rest } else { w };
        let r = Rect::from_min_size(pos2(x, rect.top()), vec2(w, rect.height()));
        x += w + SPACE_M;
        r
    })
}

/// One line of text in a table cell, cut with an ellipsis when too long.
pub fn cell(ui: &mut Ui, rect: Rect, text: impl Into<RichText>, right: bool) -> Response {
    let layout = if right {
        Layout::right_to_left(Align::Center)
    } else {
        Layout::left_to_right(Align::Center)
    };
    ui.new_child(UiBuilder::new().max_rect(rect).layout(layout))
        .add(egui::Label::new(text.into()).truncate())
}

/// The quiet header line of a table. `true` marks a right-aligned column.
pub fn table_header<const N: usize>(
    ui: &mut Ui,
    widths: [f32; N],
    names: [(&str, bool); N],
    t: &Tokens,
) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
    let cols = columns(rect.shrink2(vec2(SPACE_S, 0.0)), widths);
    for (r, (name, right)) in cols.into_iter().zip(names) {
        cell(ui, r, meta(name, t), right);
    }
}

/// Second-line text: help, captions, table headers.
pub fn meta(text: impl Into<String>, t: &Tokens) -> RichText {
    RichText::new(text).size(kit::META).color(t.text_dim)
}

pub fn mono(text: impl Into<String>) -> RichText {
    RichText::new(text).font(FontId::monospace(kit::META))
}

/// A help line under a control or a group.
pub fn help(ui: &mut Ui, text: &str, t: &Tokens) {
    ui.add(egui::Label::new(meta(text, t)).wrap());
}

pub fn dot(ui: &mut Ui, color: Color32) {
    // As tall as the text beside it, so both sit on one line.
    let (r, _) = ui.allocate_exact_size(vec2(8.0, 16.0), Sense::hover());
    ui.painter().circle_filled(r.center(), 3.5, color);
}

/// A state: its dot and its words.
pub fn status(ui: &mut Ui, color: Color32, text: &str, t: &Tokens) -> Response {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        dot(ui, color);
        ui.add(egui::Label::new(meta(text, t)).truncate())
    })
    .inner
}

/// A message with its icon: an error, a warning, a hint.
pub fn notice(ui: &mut Ui, icon: char, color: Color32, text: &str) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let (r, _) = ui.allocate_exact_size(vec2(16.0, 18.0), Sense::hover());
        icons::paint(ui.painter(), r.center(), icon, 15.0, color);
        ui.add(egui::Label::new(RichText::new(text).size(kit::BODY)).wrap());
    });
}

pub fn error(ui: &mut Ui, text: &str, t: &Tokens) {
    notice(ui, icons::WARNING_CIRCLE, t.danger, text);
}

/// What an empty list says, and the action that fills it.
pub fn empty(ui: &mut Ui, icon: char, text: &str, t: &Tokens, action: impl FnOnce(&mut Ui)) {
    ui.vertical_centered(|ui| {
        ui.add_space(24.0);
        ui.label(icons::rich(icon, 24.0).color(t.text_dim.gamma_multiply(0.7)));
        ui.scope(|ui| {
            ui.set_max_width(ui.available_width().min(380.0));
            ui.add(egui::Label::new(RichText::new(text).size(kit::BODY).color(t.text_dim)).wrap());
        });
        ui.add_space(4.0);
        action(ui);
        ui.add_space(24.0);
    });
}

/// The plate commands and program output are shown on.
pub fn code_frame<R>(ui: &mut Ui, t: &Tokens, add: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Frame::new()
        .fill(t.field)
        .stroke(Stroke::new(1.0, t.border))
        .corner_radius(RADIUS_S + 2)
        .inner_margin(Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

/// `1 forward`, `3 forwards`.
pub fn plural(n: usize, noun: &str) -> String {
    format!("{n} {noun}{}", if n == 1 { "" } else { "s" })
}

/// A headless screen drawn by `draw`, with the app's fonts and theme.
#[cfg(test)]
pub fn harness<'a, S: 'a>(
    state: S,
    draw: impl Fn(&mut Ui, &mut S, &Tokens) + 'a,
) -> egui_kittest::Harness<'a, S> {
    let t = crate::theme::DARK;
    let mut ready = false;
    let mut h = egui_kittest::Harness::builder()
        .with_size(vec2(1000.0, 700.0))
        .build_ui_state(
            move |ui, s| {
                if !std::mem::replace(&mut ready, true) {
                    // New fonts are usable from the next frame on.
                    crate::fonts::install_fonts(ui.ctx());
                    crate::theme::apply(ui.ctx(), &t);
                    return;
                }
                draw(ui, s, &t);
            },
            state,
        );
    h.run_steps(3);
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_share_the_rest_and_never_go_negative() {
        let r = Rect::from_min_size(pos2(10.0, 0.0), vec2(200.0, 20.0));
        let c = columns(r, [0.0, 50.0, 0.0]);
        assert_eq!(c[0].width(), (200.0 - 50.0 - 2.0 * SPACE_M) / 2.0);
        assert_eq!(c[1].left(), c[0].right() + SPACE_M);
        assert_eq!(c[2].right(), 210.0);
        assert_eq!(columns(r, [0.0, 400.0])[0].width(), 0.0);
    }

    #[test]
    fn a_row_takes_clicks_through_its_text() {
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(300.0, 40.0));
        let clicks = crate::ui::test_util::click_at(rect, pos2(14.0, 15.0), |ui| {
            row(ui, "Row", false, ROW, &crate::theme::DARK, |ui| {
                ui.label("Some text");
            })
            .clicked()
        });
        assert!(clicks.into_iter().any(|c| c));
    }
}
