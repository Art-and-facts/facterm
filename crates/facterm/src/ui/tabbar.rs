//! The tab strip (32 px).

use crate::theme::Tokens;
use egui::{Align2, FontFamily, FontId, Sense, vec2};

pub enum TabBarAction {
    Select(usize),
    Close(usize),
    New,
    ToggleTheme,
}

pub struct TabInfo {
    pub title: String,
    pub type_label: &'static str,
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
    let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), HEIGHT), Sense::hover());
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
        let fixed = 10.0 + 8.0 + label_w + 6.0 + 16.0 + 8.0;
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
        ui.painter().text(
            rect.left_center() + vec2(10.0, 0.0),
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
    // Theme toggle at the right end.
    let label = if t.dark { "Light" } else { "Dark" };
    let tw = 56.0;
    let theme_rect = egui::Rect::from_min_size(
        egui::pos2(bar.right() - tw - 6.0, bar.top() + 5.0),
        vec2(tw, HEIGHT - 10.0),
    );
    let theme_resp = ui.interact(theme_rect, ui.scope_id().with("theme"), Sense::click());
    if theme_resp.hovered() {
        ui.painter().rect_filled(theme_rect, 4.0, t.accent);
    }
    ui.painter().text(
        theme_rect.center(),
        Align2::CENTER_CENTER,
        label,
        small,
        t.muted_fg,
    );
    if theme_resp
        .on_hover_text(format!("Switch to the {} theme", label.to_lowercase()))
        .clicked()
    {
        action = Some(TabBarAction::ToggleTheme);
    }
    action
}
