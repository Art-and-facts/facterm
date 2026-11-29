//! The tab strip (32 px).

use crate::theme::Tokens;
use egui::{Align2, FontFamily, FontId, Sense, vec2};

pub enum TabBarAction {
    Select(usize),
    Close(usize),
    New,
    /// A sidebar session dropped on the strip.
    DropSession(String),
    SwitchWorkspace(usize),
    AgentAccess(facterm_core::workspace::AgentAccess),
    ToggleAgentRaw,
    Duplicate(usize),
    Reconnect(usize),
    CloseOthers(usize),
    CloseRight(usize),
    Move {
        from: usize,
        to: usize,
    },
    NewWorkspace,
    RenameWorkspace,
    CloseWorkspace,
}

/// Payload while a tab is dragged (its index).
#[derive(Debug, Clone, Copy)]
pub struct TabDrag(pub usize);

pub struct TabInfo {
    pub title: String,
    pub type_label: &'static str,
    pub status: crate::session::PaneStatus,
    /// Panes beyond the first.
    pub extra: usize,
    pub color: Option<facterm_core::profile::TagColor>,
    /// MultiExec typing reaches a pane in this tab.
    pub multi: bool,
}

pub const HEIGHT: f32 = 32.0;
const MAX_TAB_W: f32 = 260.0;

/// A workspace name with its count of agent requests waiting for approval.
pub fn with_badge(name: &str, pending: usize) -> String {
    if pending == 0 {
        name.to_string()
    } else {
        format!("{name} ●{pending}")
    }
}

#[allow(clippy::too_many_arguments)]
pub fn show(
    ui: &mut egui::Ui,
    tabs: &[TabInfo],
    active: usize,
    workspaces: &[String],
    active_ws: usize,
    agent: (facterm_core::workspace::AgentAccess, bool),
    // Agent requests waiting for approval, per workspace.
    pending: &[usize],
    t: &Tokens,
    _os: crate::shortcuts::Os,
) -> Option<TabBarAction> {
    let mut action = None;
    let (bar, bar_resp) =
        ui.allocate_exact_size(vec2(ui.available_width(), HEIGHT), Sense::hover());
    ui.painter().rect_filled(bar, 0.0, t.chrome);
    ui.painter().line_segment(
        [bar.left_bottom(), bar.right_bottom()],
        egui::Stroke::new(1.0, t.border),
    );
    // Workspace switcher at the left end.
    let ws_name = with_badge(
        &workspaces.get(active_ws).cloned().unwrap_or_default(),
        pending.iter().sum(),
    );
    let ws_font = FontId::new(
        12.0,
        FontFamily::Name(crate::fonts::FAMILY_UI_MEDIUM.into()),
    );
    let ws_w = ui.fonts_mut(|f| {
        f.layout_no_wrap(ws_name.clone(), ws_font.clone(), t.foreground)
            .size()
            .x
    }) + 30.0;
    let ws_rect = egui::Rect::from_min_size(bar.left_top(), vec2(ws_w.min(200.0), HEIGHT));
    let ws_resp = ui.interact(ws_rect, ui.scope_id().with("ws-switch"), Sense::click());
    ui.painter().rect_filled(
        ws_rect,
        0.0,
        if ws_resp.hovered() {
            t.accent
        } else {
            t.chrome
        },
    );
    ui.painter().text(
        ws_rect.left_center() + vec2(10.0, 0.0),
        Align2::LEFT_CENTER,
        crate::ui::sidebar::elide(ui, &ws_name, &ws_font, ws_rect.width() - 28.0),
        ws_font,
        t.foreground,
    );
    crate::ui::icons::chevron(
        ui.painter(),
        ws_rect.right_center() - vec2(10.0, 0.0),
        true,
        t.muted_fg,
    );
    ui.painter().line_segment(
        [ws_rect.right_top(), ws_rect.right_bottom()],
        egui::Stroke::new(1.0, t.border),
    );
    egui::Popup::menu(&ws_resp).show(|ui| {
        ui.set_min_width(200.0);
        for (i, name) in workspaces.iter().enumerate() {
            let label = with_badge(name, pending.get(i).copied().unwrap_or(0));
            if ui.selectable_label(i == active_ws, label).clicked() {
                action = Some(TabBarAction::SwitchWorkspace(i));
            }
        }
        ui.separator();
        if ui.button("New workspace…").clicked() {
            action = Some(TabBarAction::NewWorkspace);
        }
        if ui.button("Rename…").clicked() {
            action = Some(TabBarAction::RenameWorkspace);
        }
        ui.menu_button("Agent access", |ui| {
            use facterm_core::workspace::AgentAccess as A;
            for (l, label, tip) in [
                (A::Off, "Off", "Agents cannot see this workspace"),
                (
                    A::ReadOnly,
                    "Read-only",
                    "Agents can list panes and read output",
                ),
                (
                    A::Approve,
                    "Approve each command",
                    "Agents ask; you Allow or Deny in the pane",
                ),
                (
                    A::Full,
                    "Full control",
                    "Agents type without asking (logged)",
                ),
            ] {
                if ui
                    .selectable_label(agent.0 == l, label)
                    .on_hover_text(tip)
                    .clicked()
                {
                    action = Some(TabBarAction::AgentAccess(l));
                    ui.close();
                }
            }
            ui.separator();
            let mut raw = agent.1;
            if ui
                .checkbox(&mut raw, "Send raw output to agents")
                .on_hover_text("Off: agents read output redacted like the AI panel (IPs, secrets)")
                .clicked()
            {
                action = Some(TabBarAction::ToggleAgentRaw);
            }
        });
        if ui
            .button(egui::RichText::new("Close workspace…").color(t.destructive))
            .clicked()
        {
            action = Some(TabBarAction::CloseWorkspace);
        }
    });
    let ws_resp = ws_resp
        .on_hover_text("Workspace: a named set of tabs. Sessions keep running when you switch.");
    let _ = ws_resp;
    if let Some(d) = bar_resp.dnd_release_payload::<crate::ui::sidebar::SessionDrag>() {
        action = Some(TabBarAction::DropSession(d.0.clone()));
    }
    let font = FontId::new(12.5, FontFamily::Proportional);
    let small = FontId::new(10.0, FontFamily::Proportional);
    let mut x = ws_rect.right();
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
        let resp = ui.interact(rect, id, Sense::click_and_drag());
        let resp = if tab.multi {
            resp.on_hover_text("MultiExec: typing reaches panes in this tab")
        } else {
            resp
        };
        resp.dnd_set_drag_payload(TabDrag(i));
        if let Some(d) = resp.dnd_hover_payload::<TabDrag>()
            && d.0 != i
        {
            ui.painter().rect_filled(
                egui::Rect::from_min_size(rect.left_top(), vec2(2.0, HEIGHT)),
                0.0,
                t.primary,
            );
        }
        if let Some(d) = resp.dnd_release_payload::<TabDrag>()
            && d.0 != i
        {
            action = Some(TabBarAction::Move { from: d.0, to: i });
        }
        let n = tabs.len();
        resp.context_menu(|ui| {
            if ui.button("Duplicate in new tab").clicked() {
                action = Some(TabBarAction::Duplicate(i));
                ui.close();
            }
            if ui.button("Reconnect").clicked() {
                action = Some(TabBarAction::Reconnect(i));
                ui.close();
            }
            ui.separator();
            if ui.button("Close tab").clicked() {
                action = Some(TabBarAction::Close(i));
                ui.close();
            }
            if ui
                .add_enabled(n > 1, egui::Button::new("Close other tabs"))
                .clicked()
            {
                action = Some(TabBarAction::CloseOthers(i));
                ui.close();
            }
            if ui
                .add_enabled(i + 1 < n, egui::Button::new("Close tabs to the right"))
                .clicked()
            {
                action = Some(TabBarAction::CloseRight(i));
                ui.close();
            }
        });
        let selected = i == active;
        let bg = if selected {
            t.background
        } else if resp.hovered() {
            t.accent
        } else {
            t.chrome
        };
        ui.painter().rect_filled(rect, 0.0, bg);
        if tab.multi {
            ui.painter().rect_filled(
                egui::Rect::from_min_size(rect.left_top(), vec2(w, 3.0)),
                0.0,
                crate::theme::MULTIEXEC,
            );
        } else if selected {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_badge() {
        assert_eq!(with_badge("Lab", 0), "Lab");
        assert_eq!(with_badge("Lab", 2), "Lab ●2");
    }
}
