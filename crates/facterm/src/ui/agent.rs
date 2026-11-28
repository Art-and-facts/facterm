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
    if ui.button("Allow").clicked() {
        out.push((id, Choice::Allow));
    }
    if ui
        .button("Allow all for 10 min")
        .on_hover_text("Allow this and every agent request in this workspace for 10 minutes")
        .clicked()
    {
        out.push((id, Choice::AllowAll));
    }
    if ui.button("Deny").clicked() {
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
                ui.label(egui::RichText::new("Nothing is waiting.").color(t.muted_fg));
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
                ui.label(egui::RichText::new("No agent activity yet.").color(t.muted_fg));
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
                                ui.label(egui::RichText::new(h).color(t.muted_fg).size(11.0));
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
                                    t.destructive
                                } else {
                                    t.foreground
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
    let mut out = Vec::new();
    ui.heading("Agent connector (MCP)");
    ui.checkbox(&mut prefs.enabled, "Let AI agents connect (Claude Code, Cursor…)").on_hover_text(
        "Runs an MCP server on this computer only (127.0.0.1). Agents see only workspaces you share from the workspace menu → Agent access.",
    );
    let status = match (&v.url, v.shared) {
        (Some(u), _) => format!("Running at {u}"),
        (None, 0) if prefs.enabled => {
            "Waiting: no workspace is shared yet (workspace menu → Agent access).".into()
        }
        (None, _) if prefs.enabled => "Not running.".into(),
        _ => "Off.".into(),
    };
    ui.label(egui::RichText::new(status).color(t.muted_fg).size(11.0));
    if let Some(e) = v.error {
        ui.colored_label(t.destructive, e);
    }
    ui.horizontal(|ui| {
        ui.label("Token");
        let shown = if *show_token {
            v.token.to_string()
        } else {
            "•".repeat(16)
        };
        ui.monospace(shown);
        if ui
            .small_button(if *show_token { "Hide" } else { "Show" })
            .clicked()
        {
            *show_token = !*show_token;
        }
        if ui.small_button("Copy").clicked() {
            out.push(SettingsAction::Copy(v.token.to_string()));
        }
        if ui
            .small_button("Regenerate")
            .on_hover_text("Connected agents must be set up again")
            .clicked()
        {
            out.push(SettingsAction::Regenerate);
        }
    });
    ui.horizontal(|ui| {
        ui.label("Approval timeout");
        let mut mins = (prefs.approval_timeout_secs / 60).max(1);
        if ui
            .add(egui::DragValue::new(&mut mins).range(1..=60).suffix(" min"))
            .changed()
        {
            prefs.approval_timeout_secs = mins * 60;
        }
    });
    ui.label(
        egui::RichText::new("Setup for your agent:")
            .size(11.0)
            .color(t.muted_fg),
    );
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
            ui.label(egui::RichText::new(label).strong().size(11.0));
            if ui.small_button("Copy").clicked() {
                let real = crate::agent::snippets(&v.exe, &url, v.token)
                    .into_iter()
                    .find(|(l, _)| *l == label)
                    .map(|(_, t)| t)
                    .unwrap_or_default();
                out.push(SettingsAction::Copy(real));
            }
        });
        ui.add(egui::Label::new(egui::RichText::new(text).monospace().size(11.0)).wrap());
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
