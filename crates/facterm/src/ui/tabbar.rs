//! The tab strip (32 px).

use crate::theme::Tokens;
use egui::{Align2, FontFamily, FontId, Sense, vec2};

pub enum TabBarAction {
    Select(usize),
    Close(usize),
    New,
    /// A sidebar session dropped on the strip.
    DropSession(String),
}

pub struct TabInfo {
    pub title: String,
    pub type_label: &'static str,
    pub status: crate::session::PaneStatus,
    /// Panes beyond the first.
    pub extra: usize,
    pub color: Option<facterm_core::profile::TagColor>,
}

pub const HEIGHT: f32 = 32.0;
const MAX_TAB_W: f32 = 260.0;

pub fn show(
    ui: &mut egui::Ui,
    tabs: &[TabInfo],
    active: usize,
    t: &Tokens,
    _os: crate::shortcuts::Os,
) -> Option<TabBarAction> {
    let mut action = None;
    let (bar, bar_resp) =
        ui.allocate_exact_size(vec2(ui.available_width(), HEIGHT), Sense::hover());
    if let Some(d) = bar_resp.dnd_release_payload::<crate::ui::sidebar::SessionDrag>() {
        action = Some(TabBarAction::DropSession(d.0.clone()));
    }
    ui.painter().rect_filled(bar, 0.0, t.chrome);
    ui.painter().line_segment(
        [bar.left_bottom(), bar.right_bottom()],
        egui::Stroke::new(1.0, t.border),
    );
    let font = FontId::new(12.5, FontFamily::Proportional);
    let small = FontId::new(10.0, FontFamily::Proportional);
    let mut x = bar.left();
    for (i, tab) in tabs.iter().enumerate() {
        // [10 title 8 LABEL 6 (x) 8]; titles are elided to keep tabs <= MAX_TAB_W.
        let measure = |s: &str, f: &FontId| {
            ui.fonts_mut(|fo| {
                fo.layout_no_wrap(s.to_string(), f.clone(), t.foreground)
                    .size()
                    .x
            })
        };
        let label_w = measure(tab.type_label, &small);
        let extra = if tab.extra > 0 {
            format!("+{}", tab.extra)
        } else {
            String::new()
        };
        let extra_w = if extra.is_empty() {
            0.0
        } else {
            measure(&extra, &small) + 6.0
        };
        let fixed = 22.0 + 8.0 + label_w + extra_w + 6.0 + 16.0 + 8.0;
        let mut title: String = tab.title.clone();
        while measure(&title, &font) > MAX_TAB_W - fixed && title.chars().count() > 2 {
            title.pop();
            while title.ends_with('…') || title.ends_with(' ') {
                title.pop();
            }
            title.push('…');
        }
        let w = (measure(&title, &font) + fixed).clamp(110.0, MAX_TAB_W);
        let rect = egui::Rect::from_min_size(egui::pos2(x, bar.top()), vec2(w, HEIGHT));
        let id = ui.scope_id().with(("tab", i));
        let resp = ui.interact(rect, id, Sense::click());
        let selected = i == active;
        let bg = if selected {
            t.background
        } else if resp.hovered() {
            t.accent
        } else {
            t.chrome
        };
        ui.painter().rect_filled(rect, 0.0, bg);
        if selected {
            ui.painter().rect_filled(
                egui::Rect::from_min_size(rect.left_top(), vec2(w, 2.0)),
                0.0,
                t.primary,
            );
        }
        ui.painter().line_segment(
            [rect.right_top(), rect.right_bottom()],
            egui::Stroke::new(1.0, t.border),
        );
        let fg = if selected { t.foreground } else { t.muted_fg };
        let dot = rect.left_center() + vec2(12.0, 0.0);
        match &tab.status {
            crate::session::PaneStatus::Connected => {
                ui.painter().circle_filled(dot, 3.0, t.success)
            }
            crate::session::PaneStatus::Connecting => {
                ui.painter().circle_filled(dot, 3.0, t.warning)
            }
            crate::session::PaneStatus::Error(_) => {
                ui.painter().circle_filled(dot, 3.0, t.destructive)
            }
            _ => ui
                .painter()
                .circle_stroke(dot, 2.5, egui::Stroke::new(1.0, t.muted_fg)),
        };
        if let Some(c) = tab.color {
            let [r, g, b] = c.rgb();
            ui.painter().rect_filled(
                egui::Rect::from_min_size(rect.left_bottom() - vec2(0.0, 2.0), vec2(w, 2.0)),
                0.0,
                egui::Color32::from_rgb(r, g, b),
            );
        }
        if !extra.is_empty() {
            ui.painter().text(
                rect.right_center() - vec2(30.0 + label_w + 6.0, 0.0),
                Align2::RIGHT_CENTER,
                &extra,
                small.clone(),
                t.muted_fg,
            );
        }
        ui.painter().text(
            rect.left_center() + vec2(22.0, 0.0),
            Align2::LEFT_CENTER,
            &title,
            font.clone(),
            fg,
        );
        ui.painter().text(
            rect.right_center() - vec2(30.0, 0.0),
            Align2::RIGHT_CENTER,
            tab.type_label,
            small.clone(),
            t.muted_fg,
        );
        let close =
            egui::Rect::from_center_size(rect.right_center() - vec2(14.0, 0.0), vec2(16.0, 16.0));
        let close_resp = ui.interact(close, id.with("x"), Sense::click());
        if close_resp.hovered() {
            ui.painter().rect_filled(close, 3.0, t.muted);
        }
        ui.painter().text(
            close.center(),
            Align2::CENTER_CENTER,
            "×",
            small.clone(),
            fg,
        );
        if close_resp.clicked() || resp.middle_clicked() {
            action = Some(TabBarAction::Close(i));
        } else if resp.clicked() {
            action = Some(TabBarAction::Select(i));
        }
        x += w;
    }
    let plus = egui::Rect::from_min_size(egui::pos2(x, bar.top()), vec2(32.0, HEIGHT));
    let plus_resp = ui.interact(plus, ui.scope_id().with("tab-new"), Sense::click());
    if plus_resp.hovered() {
        ui.painter().rect_filled(plus, 0.0, t.accent);
    }
    ui.painter().text(
        plus.center(),
        Align2::CENTER_CENTER,
        "+",
        FontId::new(16.0, FontFamily::Proportional),
        t.muted_fg,
    );
    if plus_resp.on_hover_text("New local terminal").clicked() {
        action = Some(TabBarAction::New);
    }
    action
}
