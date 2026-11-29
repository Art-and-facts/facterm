//! The 36 px toolbar (baseline §9.3): sessions, splits, view toggles,
//! quick connect, theme, settings.

use crate::theme::Tokens;
use egui::{Align2, FontFamily, FontId, Sense, vec2};
use facterm_core::library::{QuickTarget, parse_quick_connect};

pub const HEIGHT: f32 = 36.0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    NewSession,
    NewLocal,
    SplitRight,
    SplitDown,
    ToggleZoom,
    ToggleExplorer,
    Find,
    ToggleSidebar,
    Quick(QuickTarget),
    Tftp,
    MultiExec,
    Highlight,
    Ai,
    Settings,
}

#[derive(Default)]
pub struct ToolbarState {
    pub quick: String,
    pub quick_invalid: bool,
    pub focus_quick: bool,
}

pub struct ToolbarView {
    pub has_pane: bool,
    pub panes: usize,
    pub zoomed: bool,
    pub explorer_on: bool,
    pub explorer_ok: bool,
    pub find_on: bool,
    pub sidebar_on: bool,
    pub tftp_on: bool,
    pub multiexec_on: bool,
    pub highlight_on: bool,
    pub ai_on: bool,
}

impl ToolbarState {
    pub fn show(&mut self, ui: &mut egui::Ui, v: &ToolbarView, t: &Tokens) -> Option<Action> {
        let mut action = None;
        let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), HEIGHT), Sense::hover());
        ui.painter().rect_filled(bar, 0.0, t.chrome);
        ui.painter().line_segment(
            [bar.left_bottom(), bar.right_bottom()],
            egui::Stroke::new(1.0, t.border),
        );
        let font = FontId::new(12.0, FontFamily::Proportional);
        let mut x = bar.left() + 8.0;
        let y = bar.center().y;

        let button = |ui: &mut egui::Ui,
                      x: &mut f32,
                      label: &str,
                      tip: &str,
                      enabled: bool,
                      active: bool|
         -> bool {
            let w = ui.fonts_mut(|f| {
                f.layout_no_wrap(label.to_string(), font.clone(), t.foreground)
                    .size()
                    .x
            }) + 16.0;
            let r = egui::Rect::from_min_size(egui::pos2(*x, y - 12.0), vec2(w, 24.0));
            *x += w + 2.0;
            let resp = ui.interact(
                r,
                ui.scope_id().with(("tb", label)),
                if enabled {
                    Sense::click()
                } else {
                    Sense::hover()
                },
            );
            if active {
                ui.painter()
                    .rect_filled(r, 4.0, t.primary.gamma_multiply(0.25));
            } else if enabled && resp.hovered() {
                ui.painter().rect_filled(r, 4.0, t.accent);
            }
            let color = if enabled {
                t.foreground
            } else {
                t.muted_fg.gamma_multiply(0.6)
            };
            ui.painter().text(
                r.center(),
                Align2::CENTER_CENTER,
                label,
                font.clone(),
                color,
            );
            enabled && resp.on_hover_text(tip).clicked()
        };
        let sep = |ui: &mut egui::Ui, x: &mut f32| {
            *x += 4.0;
            ui.painter().line_segment(
                [egui::pos2(*x, y - 9.0), egui::pos2(*x, y + 9.0)],
                egui::Stroke::new(1.0, t.border),
            );
            *x += 6.0;
        };

        if button(
            ui,
            &mut x,
            "Sessions",
            "Show or hide the sessions sidebar",
            true,
            v.sidebar_on,
        ) {
            action = Some(Action::ToggleSidebar);
        }
        if button(ui, &mut x, "+ Session", "New saved session", true, false) {
            action = Some(Action::NewSession);
        }
        if button(ui, &mut x, "Local", "New local terminal", true, false) {
            action = Some(Action::NewLocal);
        }
        sep(ui, &mut x);
        if button(
            ui,
            &mut x,
            "Split right",
            "Split the active pane to the right",
            v.has_pane,
            false,
        ) {
            action = Some(Action::SplitRight);
        }
        if button(
            ui,
            &mut x,
            "Split down",
            "Split the active pane downwards",
            v.has_pane,
            false,
        ) {
            action = Some(Action::SplitDown);
        }
        if button(
            ui,
            &mut x,
            "Maximize",
            "Maximize or restore the active pane",
            v.panes >= 2,
            v.zoomed,
        ) {
            action = Some(Action::ToggleZoom);
        }
        sep(ui, &mut x);
        if button(
            ui,
            &mut x,
            "Files",
            "Show or hide the file explorer",
            v.explorer_ok,
            v.explorer_on,
        ) {
            action = Some(Action::ToggleExplorer);
        }
        if button(
            ui,
            &mut x,
            "Find",
            "Find in the terminal",
            v.has_pane,
            v.find_on,
        ) {
            action = Some(Action::Find);
        }
        if button(
            ui,
            &mut x,
            "Highlight",
            "Colour IPs, errors, interfaces… in terminal output",
            true,
            v.highlight_on,
        ) {
            action = Some(Action::Highlight);
        }
        sep(ui, &mut x);
        if button(
            ui,
            &mut x,
            "TFTP",
            "TFTP server (push configs and firmware)",
            true,
            v.tftp_on,
        ) {
            action = Some(Action::Tftp);
        }
        if button(
            ui,
            &mut x,
            "MultiExec",
            "Type into every pane of this workspace at once",
            v.has_pane,
            v.multiexec_on,
        ) {
            action = Some(Action::MultiExec);
        }
        sep(ui, &mut x);
        if button(
            ui,
            &mut x,
            "AI",
            "AI assistant (sends redacted output to your provider)",
            true,
            v.ai_on,
        ) {
            action = Some(Action::Ai);
        }
        let left_end = x + 8.0;

        // Right side: theme + settings.
        let mut rx = bar.right() - 8.0;
        let mut right = |ui: &mut egui::Ui, label: &str, tip: &str| -> bool {
            let w = ui.fonts_mut(|f| {
                f.layout_no_wrap(label.to_string(), font.clone(), t.foreground)
                    .size()
                    .x
            }) + 16.0;
            rx -= w;
            let r = egui::Rect::from_min_size(egui::pos2(rx, y - 12.0), vec2(w, 24.0));
            rx -= 2.0;
            let resp = ui.interact(r, ui.scope_id().with(("tbr", label)), Sense::click());
            if resp.hovered() {
                ui.painter().rect_filled(r, 4.0, t.accent);
            }
            ui.painter().text(
                r.center(),
                Align2::CENTER_CENTER,
                label,
                font.clone(),
                t.muted_fg,
            );
            resp.on_hover_text(tip).clicked()
        };
        if right(ui, "Settings", "Theme, terminal, known hosts, import") {
            action = Some(Action::Settings);
        }
        let right_start = rx - 8.0;

        // Quick connect in the space between, at most 448 px wide.
        let room = right_start - left_end;
        if room > 140.0 {
            let w = room.min(448.0);
            let qx = left_end + (room - w) / 2.0;
            let r = egui::Rect::from_min_size(egui::pos2(qx, y - 12.0), vec2(w, 24.0));
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(r));
            if self.quick_invalid {
                child.visuals_mut().widgets.inactive.bg_stroke =
                    egui::Stroke::new(1.0, t.destructive);
                child.visuals_mut().widgets.hovered.bg_stroke =
                    egui::Stroke::new(1.0, t.destructive);
                child.visuals_mut().selection.stroke = egui::Stroke::new(1.0, t.destructive);
            }
            let resp = child.add_sized(
                r.size(),
                egui::TextEdit::singleline(&mut self.quick)
                    .id(egui::Id::unique("quick-connect"))
                    .hint_text("Quick connect:  user@host[:port]   (SSH)"),
            );
            if self.focus_quick {
                resp.request_focus();
                self.focus_quick = false;
            }
            if resp.changed() {
                self.quick_invalid = false;
            }
            if resp.lost_focus() {
                let (enter, esc) = ui.input(|i| {
                    (
                        i.key_pressed(egui::Key::Enter),
                        i.key_pressed(egui::Key::Escape),
                    )
                });
                if esc {
                    self.quick.clear();
                    self.quick_invalid = false;
                } else if enter && !self.quick.trim().is_empty() {
                    match parse_quick_connect(&self.quick) {
                        Some(q) => {
                            self.quick.clear();
                            action = Some(Action::Quick(q));
                        }
                        None => self.quick_invalid = true,
                    }
                }
            }
        }
        action
    }
}
