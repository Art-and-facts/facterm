//! Agent connector UI: approval banners, the request queue, the activity
//! log and the Settings section.

use crate::agent::Choice;
use crate::theme::{RADIUS_M, SPACE_S, Tokens};
use crate::ui::kit::{BODY, META};
use crate::ui::settings::{Page, elided, number};
use crate::ui::{icons, kit, tool_parts as parts};
use facterm_mcp::gate::{AuditLog, PendingRequest, Tool, escape_for_banner};

fn describe(p: &PendingRequest) -> String {
    match p.tool {
        Tool::OpenSession => format!("open the session “{}”", p.text),
        Tool::RunCommand => format!("run: {}  (Enter added)", escape_for_banner(&p.text)),
        _ => format!("type: {}", escape_for_banner(&p.text)),
    }
}

/// "12 chars" / "1,234 chars, 40 lines".
pub fn size_note(text: &str) -> String {
    let n = text.chars().count();
    let lines = text.lines().count();
    let mut digits = n.to_string();
    let mut i = digits.len() as isize - 3;
    while i > 0 {
        digits.insert(i as usize, ',');
        i -= 3;
    }
    if lines > 1 {
        format!("{digits} chars, {lines} lines")
    } else {
        format!("{digits} chars")
    }
}

/// The three answers to a request. `main`: this is the request to answer first.
fn buttons(ui: &mut egui::Ui, id: u64, main: bool, t: &Tokens, out: &mut Vec<(u64, Choice)>) {
    ui.horizontal_wrapped(|ui| {
        let allow = if main {
            kit::primary_button(ui, "Allow", t)
        } else {
            kit::secondary_button(ui, "Allow", t)
        };
        if allow.clicked() {
            out.push((id, Choice::Allow));
        }
        if kit::secondary_button(ui, "Deny", t).clicked() {
            out.push((id, Choice::Deny));
        }
        if kit::secondary_button(ui, "Allow all for 10 min", t)
            .on_hover_text("Allow this and every agent request in this workspace for 10 minutes")
            .clicked()
        {
            out.push((id, Choice::AllowAll));
        }
    });
}

/// What the agent wants to send, exactly, on a quiet plate.
fn request_text(ui: &mut egui::Ui, p: &PendingRequest, salt: &str, max: f32, t: &Tokens) {
    parts::code_frame(ui, t, |ui| {
        egui::ScrollArea::vertical()
            .id_salt((salt, p.id))
            .max_height(max)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.add(egui::Label::new(parts::mono(describe(p))).wrap());
            });
    });
}

/// Banners over a pane for its waiting requests.
pub fn banners(
    ctx: &egui::Context,
    pane: u64,
    rect: egui::Rect,
    reqs: &[&PendingRequest],
    t: &Tokens,
    out: &mut Vec<(u64, Choice)>,
) {
    if reqs.is_empty() {
        return;
    }
    egui::Area::new(egui::Id::unique(("agent-banner", pane)))
        .fixed_pos(rect.left_top() + egui::vec2(8.0, 8.0))
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            let width = (rect.width() - 16.0).clamp(200.0, 560.0);
            for (i, p) in reqs.iter().enumerate() {
                kit::sheet_frame(t)
                    .corner_radius(RADIUS_M)
                    .inner_margin(12.0)
                    .show(ui, |ui| {
                        ui.set_width(width - 26.0);
                        ui.horizontal(|ui| {
                            ui.label(icons::rich(icons::ROBOT, kit::ICON).color(t.warning));
                            ui.label(
                                egui::RichText::new("An agent asks to").font(kit::medium(BODY)),
                            );
                            ui.label(parts::meta(size_note(&p.text), t));
                        });
                        // Buttons first, so a long request never hides them.
                        buttons(ui, p.id, i == 0, t, out);
                        ui.add_space(2.0);
                        let max = (rect.height() * 0.4).max(60.0);
                        request_text(ui, p, "agent-banner-text", max, t);
                    });
                ui.add_space(6.0);
            }
        });
}

/// The "Agent" chip on panes of Full-control workspaces.
pub fn chip(ui: &egui::Ui, rect: egui::Rect, t: &Tokens) {
    let p = ui.ctx().layer_painter(egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::unique("agent-chips"),
    ));
    let galley = p.layout_no_wrap("Agent".into(), kit::medium(11.0), t.text);
    let size = egui::vec2(galley.size().x + 32.0, 20.0);
    let r = egui::Rect::from_min_size(rect.right_top() + egui::vec2(-size.x - 8.0, 6.0), size);
    p.rect_filled(r, 10.0, t.card);
    kit::hairline(&p, r, 10.0, t.border);
    icons::paint(
        &p,
        egui::pos2(r.left() + 14.0, r.center().y),
        icons::ROBOT,
        13.0,
        t.warning,
    );
    p.galley(
        egui::pos2(r.left() + 24.0, r.center().y - galley.size().y / 2.0),
        galley,
        t.text,
    );
}

pub fn queue_window(
    ctx: &egui::Context,
    open: &mut bool,
    reqs: &[PendingRequest],
    names: &dyn Fn(u64) -> String,
    t: &Tokens,
) -> Vec<(u64, Choice)> {
    let mut out = Vec::new();
    parts::window(ctx, "Agent requests", open, [480.0, 320.0]).show(ctx, |ui| {
        if reqs.is_empty() {
            ui.label(egui::RichText::new("Nothing is waiting.").color(t.text_dim));
        }
        egui::ScrollArea::vertical()
            .max_height(480.0)
            .show(ui, |ui| {
                for (i, p) in reqs.iter().enumerate() {
                    kit::card(ui, t, |ui| {
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(names(p.workspace)).font(kit::medium(BODY)),
                            );
                            ui.label(parts::meta(size_note(&p.text), t));
                        });
                        request_text(ui, p, "agent-queue-text", 120.0, t);
                        buttons(ui, p.id, i == 0, t, &mut out);
                        ui.add_space(4.0);
                    });
                    ui.add_space(8.0);
                }
            });
    });
    out
}

/// Columns of the activity log; the text takes what is left.
const COLUMNS: [f32; 5] = [68.0, 112.0, 36.0, 0.0, 120.0];

pub fn activity_window(ctx: &egui::Context, open: &mut bool, log: &AuditLog, t: &Tokens) {
    parts::window(ctx, "Agent activity", open, [720.0, 380.0]).show(ctx, |ui| {
        if log.entries().is_empty() {
            ui.label(egui::RichText::new("No agent activity yet.").color(t.text_dim));
            return;
        }
        ui.spacing_mut().item_spacing.y = 0.0;
        let heads = ["Time (UTC)", "Tool", "Pane", "Text", "Decision"];
        parts::table_header(ui, COLUMNS, heads.map(|h| (h, false)), t);
        kit::card_line(ui, t);
        let entries = log.entries();
        egui::ScrollArea::vertical()
            .stick_to_bottom(true)
            .auto_shrink([false, false])
            .show_rows(ui, 26.0, entries.len(), |ui, range| {
                for e in entries.range(range) {
                    let secs = e.time_ms / 1000;
                    let time = format!(
                        "{:02}:{:02}:{:02}",
                        secs % 86_400 / 3600,
                        secs % 3600 / 60,
                        secs % 60
                    );
                    let pane = e.pane.map(|p| p.to_string()).unwrap_or_default();
                    let refused = e.decision.starts_with("denied") || e.decision == "timed out";
                    let color = if refused { t.danger } else { t.text };
                    let (r, _) = ui.allocate_exact_size(
                        egui::vec2(ui.available_width(), 26.0),
                        egui::Sense::hover(),
                    );
                    let cells = [
                        parts::mono(time).color(t.text_dim),
                        parts::mono(e.tool.name()),
                        parts::mono(pane).color(t.text_dim),
                        parts::mono(escape_for_banner(&e.text)),
                        egui::RichText::new(&e.decision).size(META).color(color),
                    ];
                    let rects = parts::columns(r.shrink2(egui::vec2(SPACE_S, 0.0)), COLUMNS);
                    for (r, text) in rects.into_iter().zip(cells) {
                        parts::cell(ui, r, text, false);
                    }
                }
            });
    });
}

pub enum SettingsAction {
    Regenerate,
    Copy(String),
}

pub struct SettingsView<'a> {
    pub url: Option<String>,
    pub token: &'a str,
    pub error: Option<&'a str>,
    pub shared: usize,
    pub exe: String,
}

pub fn settings_section(
    ui: &mut egui::Ui,
    page: &mut Page,
    prefs: &mut crate::settings::AgentPrefs,
    v: &SettingsView,
    show_token: &mut bool,
) -> Vec<SettingsAction> {
    let mut out = Vec::new();
    let t = page.t;
    page.group(ui, "Connection", |page, ui| {
        page.toggle(ui, "agent.enabled", &mut prefs.enabled);
        let (status, note, color) = match (&v.url, v.shared) {
            (Some(u), _) => ("Running", u.as_str(), t.success),
            (None, 0) if prefs.enabled => (
                "Waiting for a workspace",
                "No workspace is shared yet. Share one from the workspace menu, under Agent access.",
                t.warning,
            ),
            (None, _) if prefs.enabled => ("Not running", "", t.text_dim),
            _ => ("Off", "", t.text_dim),
        };
        let (note, note_color) = match v.error {
            Some(e) => (e, t.danger),
            None => (note, t.text_dim),
        };
        page.text_row(ui, "agent.status", "Status", note, note_color, |ui| {
            parts::dot(ui, color);
            ui.label(egui::RichText::new(status).color(t.text_dim));
        });
    });
    page.group(ui, "Access", |page, ui| {
        page.row(ui, "agent.token", |ui| {
            let shown = if *show_token {
                elided(ui, v.token, egui::FontId::monospace(META), t.text, 180.0)
            } else {
                elided(
                    ui,
                    &"•".repeat(16),
                    egui::FontId::monospace(META),
                    t.text_dim,
                    180.0,
                )
            };
            ui.label(shown);
            let (eye, tip) = if *show_token {
                (icons::EYE_SLASH, "Hide")
            } else {
                (icons::EYE, "Show")
            };
            if kit::icon_button(ui, eye, tip, false, t).clicked() {
                *show_token = !*show_token;
            }
            if kit::icon_button(ui, icons::COPY, "Copy the token", false, t).clicked() {
                out.push(SettingsAction::Copy(v.token.to_string()));
            }
            let tip = "New token (connected agents must be set up again)";
            if kit::icon_button(ui, icons::REFRESH, tip, false, t).clicked() {
                out.push(SettingsAction::Regenerate);
            }
        });
        page.row(ui, "agent.approval_timeout_secs", |ui| {
            let mut mins = (prefs.approval_timeout_secs / 60).max(1);
            let minutes = egui::DragValue::new(&mut mins).suffix(" min");
            if number(ui, minutes, 1.0..=60.0, "Approval timeout").changed() {
                prefs.approval_timeout_secs = mins * 60;
            }
        });
    });
    let url = v.url.clone().unwrap_or_else(|| {
        format!(
            "http://127.0.0.1:{}/mcp",
            prefs.port.unwrap_or(crate::agent::DEFAULT_PORT)
        )
    });
    page.group(ui, "Setup", |page, ui| {
        page.row(ui, "agent.setup", |_| {});
        let shown = if *show_token { v.token } else { "<token>" };
        for (i, (label, text)) in crate::agent::snippets(&v.exe, &url, shown)
            .into_iter()
            .enumerate()
        {
            page.text_row(ui, label, label, "", t.text_dim, |ui| {
                let tip = format!("Copy for {label}");
                if kit::icon_button(ui, icons::COPY, &tip, false, t).clicked() {
                    let real = crate::agent::snippets(&v.exe, &url, v.token)
                        .into_iter()
                        .nth(i)
                        .map(|(_, text)| text)
                        .unwrap_or_default();
                    out.push(SettingsAction::Copy(real));
                }
            });
            parts::code_frame(ui, t, |ui| {
                ui.add(egui::Label::new(parts::mono(text)).wrap());
            });
            ui.add_space(12.0);
        }
    });
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn size_notes() {
        assert_eq!(super::size_note("ls\r"), "3 chars");
        assert_eq!(
            super::size_note(&"a\n".repeat(617)),
            "1,234 chars, 617 lines"
        );
    }
}
