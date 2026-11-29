//! Agent connector UI: approval banners, the request queue, the activity
//! log and the Settings section.

use crate::agent::Choice;
use crate::theme::Tokens;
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

fn buttons(ui: &mut egui::Ui, id: u64, out: &mut Vec<(u64, Choice)>) {
    let t = &crate::ui::kit::tokens(ui);
    if crate::ui::kit::primary_button(ui, "Allow", t).clicked() {
        out.push((id, Choice::Allow));
    }
    if crate::ui::kit::secondary_button(ui, "Allow all for 10 min", t)
        .on_hover_text("Allow this and every agent request in this workspace for 10 minutes")
        .clicked()
    {
        out.push((id, Choice::AllowAll));
    }
    if crate::ui::kit::danger_button(ui, "Deny", t).clicked() {
        out.push((id, Choice::Deny));
    }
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
            ui.set_max_width((rect.width() - 16.0).max(200.0));
            for p in reqs {
                egui::Frame::new()
                    .fill(t.card)
                    .stroke(egui::Stroke::new(1.0, t.warning))
                    .corner_radius(6.0)
                    .inner_margin(8.0)
                    .show(ui, |ui| {
                        ui.label(
                            egui::RichText::new(format!(
                                "An agent asks to ({})",
                                size_note(&p.text)
                            ))
                            .color(t.warning)
                            .size(11.0),
                        );
                        // Buttons first, so a long request never hides them.
                        ui.horizontal(|ui| buttons(ui, p.id, out));
                        egui::ScrollArea::vertical()
                            .id_salt(("agent-banner-text", p.id))
                            .max_height((rect.height() * 0.4).max(60.0))
                            .show(ui, |ui| {
                                ui.add(
                                    egui::Label::new(egui::RichText::new(describe(p)).monospace())
                                        .wrap(),
                                );
                            });
                    });
                ui.add_space(4.0);
            }
        });
}

/// The "AGENT" chip on panes of Full-control workspaces.
pub fn chip(ui: &egui::Ui, rect: egui::Rect, t: &Tokens) {
    let p = ui.ctx().layer_painter(egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::unique("agent-chips"),
    ));
    let font = egui::FontId::proportional(10.0);
    let galley = p.layout_no_wrap("AGENT".into(), font, egui::Color32::WHITE);
    let r = egui::Rect::from_min_size(
        rect.right_top() + egui::vec2(-galley.size().x - 18.0, 6.0),
        galley.size() + egui::vec2(10.0, 4.0),
    );
    p.rect_filled(r, 4.0, t.warning);
    p.galley(r.min + egui::vec2(5.0, 2.0), galley, egui::Color32::WHITE);
}

pub fn queue_window(
    ctx: &egui::Context,
    open: &mut bool,
    reqs: &[PendingRequest],
    names: &dyn Fn(u64) -> String,
    t: &Tokens,
) -> Vec<(u64, Choice)> {
    let mut out = Vec::new();
    egui::Window::new("Agent requests")
        .open(open)
        .default_width(480.0)
        .show(ctx, |ui| {
            if reqs.is_empty() {
                ui.label(egui::RichText::new("Nothing is waiting.").color(t.text_dim));
            }
            egui::ScrollArea::vertical()
                .max_height(480.0)
                .show(ui, |ui| {
                    for p in reqs {
                        ui.label(
                            egui::RichText::new(format!(
                                "{} · {}",
                                names(p.workspace),
                                size_note(&p.text)
                            ))
                            .strong(),
                        );
                        ui.horizontal(|ui| buttons(ui, p.id, &mut out));
                        egui::ScrollArea::vertical()
                            .id_salt(("agent-queue-text", p.id))
                            .max_height(120.0)
                            .show(ui, |ui| {
                                ui.add(
                                    egui::Label::new(egui::RichText::new(describe(p)).monospace())
                                        .wrap(),
                                );
                            });
                        ui.separator();
                    }
                });
        });
    out
}

pub fn activity_window(ctx: &egui::Context, open: &mut bool, log: &AuditLog, t: &Tokens) {
    egui::Window::new("Agent activity")
        .open(open)
        .default_width(640.0)
        .default_height(360.0)
        .show(ctx, |ui| {
            if log.entries().is_empty() {
                ui.label(egui::RichText::new("No agent activity yet.").color(t.text_dim));
                return;
            }
            egui::ScrollArea::vertical()
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    egui::Grid::new("agent-audit")
                        .striped(true)
                        .num_columns(5)
                        .spacing([10.0, 3.0])
                        .show(ui, |ui| {
                            for h in ["Time (UTC)", "Tool", "Pane", "Text", "Decision"] {
                                ui.label(egui::RichText::new(h).color(t.text_dim).size(11.0));
                            }
                            ui.end_row();
                            for e in log.entries() {
                                let secs = e.time_ms / 1000;
                                ui.monospace(format!(
                                    "{:02}:{:02}:{:02}",
                                    secs % 86_400 / 3600,
                                    secs % 3600 / 60,
                                    secs % 60
                                ));
                                ui.monospace(e.tool.name());
                                ui.monospace(e.pane.map(|p| p.to_string()).unwrap_or_default());
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(escape_for_banner(&e.text)).monospace(),
                                    )
                                    .truncate(),
                                );
                                let color = if e.decision.starts_with("denied")
                                    || e.decision == "timed out"
                                {
                                    t.danger
                                } else {
                                    t.text
                                };
                                ui.label(egui::RichText::new(&e.decision).color(color));
                                ui.end_row();
                            }
                        });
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
    prefs: &mut crate::settings::AgentPrefs,
    v: &SettingsView,
    show_token: &mut bool,
    t: &Tokens,
) -> Vec<SettingsAction> {
    use crate::ui::{icons, kit};
    let mut out = Vec::new();
    kit::toggle_row(
        ui,
        &mut prefs.enabled,
        "Let AI agents connect (Claude Code, Cursor…)",
        Some(
            "Runs an MCP server on this computer only (127.0.0.1). Agents see only workspaces you share from the workspace menu → Agent access.",
        ),
        t,
    );
    let (status, color) = match (&v.url, v.shared) {
        (Some(u), _) => (format!("Running at {u}"), t.success),
        (None, 0) if prefs.enabled => (
            "Waiting: no workspace is shared yet (workspace menu → Agent access).".into(),
            t.warning,
        ),
        (None, _) if prefs.enabled => ("Not running.".into(), t.text_dim),
        _ => ("Off.".into(), t.text_dim),
    };
    ui.horizontal(|ui| {
        crate::ui::icons::paint(
            ui.painter(),
            ui.cursor().min + egui::vec2(5.0, 9.0),
            icons::CIRCLE,
            8.0,
            color,
        );
        ui.add_space(14.0);
        ui.label(egui::RichText::new(status).color(color).size(11.5));
    });
    if let Some(e) = v.error {
        ui.colored_label(t.danger, e);
    }
    ui.add_space(10.0);
    kit::section_header(ui, "Access", t);
    ui.horizontal(|ui| {
        kit::field_label(ui, "Token", 150.0);
        let shown = if *show_token {
            v.token.to_string()
        } else {
            "•".repeat(16)
        };
        ui.monospace(shown);
        let (eye, tip) = if *show_token {
            (icons::EYE_SLASH, "Hide")
        } else {
            (icons::EYE, "Show")
        };
        if kit::icon_button(ui, eye, tip, false, t).clicked() {
            *show_token = !*show_token;
        }
        if kit::icon_button(ui, icons::COPY, "Copy", false, t).clicked() {
            out.push(SettingsAction::Copy(v.token.to_string()));
        }
        if kit::icon_button(
            ui,
            icons::REFRESH,
            "Regenerate (connected agents must be set up again)",
            false,
            t,
        )
        .clicked()
        {
            out.push(SettingsAction::Regenerate);
        }
    });
    ui.horizontal(|ui| {
        kit::field_label(ui, "Approval timeout", 150.0);
        let mut mins = (prefs.approval_timeout_secs / 60).max(1);
        if ui
            .add(egui::DragValue::new(&mut mins).range(1..=60).suffix(" min"))
            .changed()
        {
            prefs.approval_timeout_secs = mins * 60;
        }
    });
    ui.add_space(10.0);
    kit::section_header(ui, "Setup for your agent", t);
    let url = v.url.clone().unwrap_or_else(|| {
        format!(
            "http://127.0.0.1:{}/mcp",
            prefs.port.unwrap_or(crate::agent::DEFAULT_PORT)
        )
    });
    for (label, text) in
        crate::agent::snippets(&v.exe, &url, if *show_token { v.token } else { "<token>" })
    {
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(label).strong().size(12.0));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if kit::icon_button(ui, icons::COPY, "Copy", false, t).clicked() {
                    let real = crate::agent::snippets(&v.exe, &url, v.token)
                        .into_iter()
                        .find(|(l, _)| *l == label)
                        .map(|(_, t)| t)
                        .unwrap_or_default();
                    out.push(SettingsAction::Copy(real));
                }
            });
        });
        egui::Frame::new()
            .fill(t.field)
            .corner_radius(crate::theme::RADIUS_S)
            .inner_margin(egui::Margin::same(10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.add(egui::Label::new(egui::RichText::new(text).monospace().size(11.0)).wrap());
            });
        ui.add_space(6.0);
    }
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
