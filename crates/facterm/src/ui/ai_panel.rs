//! AI chat panel (baseline §9.11), its settings dialog and the Run confirm.

use crate::ai::{AiUi, Role, Seg, SettingsForm, segments};
use crate::theme::Tokens;
use facterm_core::ai::{DEFAULT_LOCAL_URL, Provider};

pub const WIDTH: f32 = 384.0;

pub enum PanelAction {
    Send(String),
    OpenSettings,
    Close,
    Insert(String),
    Run(String),
    Copy(String),
    NewChat,
}

/// `configured`: settings exist; `model_label`: provider and model.
pub fn show(
    ui: &mut egui::Ui,
    st: &mut AiUi,
    configured: bool,
    model_label: &str,
    t: &Tokens,
) -> Vec<PanelAction> {
    let mut out = Vec::new();
    ui.horizontal(|ui| {
        use crate::ui::{icons, kit};
        ui.label(icons::rich(icons::SPARKLE, 16.0).color(t.accent));
        ui.label(
            egui::RichText::new("AI assistant")
                .size(14.0)
                .family(egui::FontFamily::Name(
                    crate::fonts::FAMILY_UI_SEMIBOLD.into(),
                )),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if kit::icon_button(ui, icons::X, "Close", false, t).clicked() {
                out.push(PanelAction::Close);
            }
            if kit::icon_button(ui, icons::GEAR, "Provider, model and key", false, t).clicked() {
                out.push(PanelAction::OpenSettings);
            }
            if !st.messages.is_empty()
                && kit::icon_button(ui, icons::PENCIL, "New chat", false, t).clicked()
            {
                out.push(PanelAction::NewChat);
            }
        });
    });
    if !model_label.is_empty() {
        ui.label(
            egui::RichText::new(model_label)
                .color(t.text_dim)
                .size(11.0),
        );
    }
    ui.label(
        egui::RichText::new(
            "Terminal context is redacted (IPs, passwords, keys) before it leaves your device.",
        )
        .color(t.text_dim)
        .size(11.0),
    );
    ui.separator();
    if !configured {
        ui.add_space(24.0);
        ui.vertical_centered(|ui| {
            ui.label("Add your own OpenAI, Anthropic, or Gemini key — or point at a local model — to get started.");
            ui.add_space(8.0);
            if crate::ui::kit::primary_button_icon(ui, crate::ui::icons::SPARKLE, "Configure AI provider", t).clicked() {
                out.push(PanelAction::OpenSettings);
            }
        });
        return out;
    }
    let busy = st.pending.is_some();
    let input_h = 86.0;
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .max_height((ui.available_height() - input_h).max(80.0))
        .stick_to_bottom(true)
        .show(ui, |ui| {
            for (i, m) in st.messages.iter().enumerate() {
                match m.role {
                    Role::User => {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                            egui::Frame::new()
                                .fill(t.accent.gamma_multiply(0.15))
                                .corner_radius(6.0)
                                .inner_margin(8.0)
                                .show(ui, |ui| {
                                    ui.set_max_width(WIDTH * 0.8);
                                    ui.add(egui::Label::new(&m.text).wrap());
                                });
                        });
                    }
                    Role::Error => {
                        egui::Frame::new()
                            .fill(t.danger.gamma_multiply(0.15))
                            .corner_radius(6.0)
                            .inner_margin(8.0)
                            .show(ui, |ui| {
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(format!("⚠ {}", m.text))
                                            .color(t.danger),
                                    )
                                    .wrap(),
                                );
                            });
                    }
                    Role::Assistant => {
                        egui::Frame::new()
                            .fill(t.hover)
                            .corner_radius(6.0)
                            .inner_margin(8.0)
                            .show(ui, |ui| {
                                for (j, seg) in segments(&m.text).into_iter().enumerate() {
                                    match seg {
                                        Seg::Text(s) => prose(ui, &s, t),
                                        Seg::Code { body, .. } => {
                                            code_block(ui, (i, j), &body, &mut out, t)
                                        }
                                    }
                                }
                            });
                    }
                }
                ui.add_space(6.0);
            }
            if busy {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(egui::RichText::new("Thinking…").color(t.text_dim));
                });
            }
        });
    ui.separator();
    ui.checkbox(&mut st.include_output, "Include terminal output")
        .on_hover_text("Sends the last 400 lines of the focused pane, redacted");
    ui.horizontal(|ui| {
        let edit = ui.add_enabled(
            !busy,
            egui::TextEdit::multiline(&mut st.input)
                .desired_rows(2)
                .desired_width(ui.available_width() - 56.0)
                .hint_text("Ask about the current session…"),
        );
        let enter =
            edit.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter) && !i.modifiers.shift);
        let send = ui
            .add_enabled(
                !busy && !st.input.trim().is_empty(),
                egui::Button::new("Send"),
            )
            .clicked();
        if (enter || send) && !busy && !st.input.trim().is_empty() {
            let text = std::mem::take(&mut st.input);
            out.push(PanelAction::Send(text.trim().to_string()));
            edit.request_focus();
        }
    });
    if let Some(n) = st.last_context_lines {
        ui.label(
            egui::RichText::new(format!("Sent the last {n} lines (redacted)."))
                .color(t.text_dim)
                .size(11.0),
        );
    }
    out
}

/// Prose with light Markdown: headings and bullets keep their shape,
/// `inline code` is monospace.
fn prose(ui: &mut egui::Ui, text: &str, t: &Tokens) {
    for line in text.lines() {
        let trimmed = line.trim_start();
        if let Some(h) = trimmed.strip_prefix('#') {
            ui.label(egui::RichText::new(h.trim_start_matches('#').trim()).strong());
            continue;
        }
        let mut job = egui::text::LayoutJob::default();
        let body = egui::TextFormat {
            color: t.text,
            ..Default::default()
        };
        let mono = egui::TextFormat {
            font_id: egui::FontId::monospace(12.0),
            color: t.text,
            background: t.field.gamma_multiply(0.6),
            ..Default::default()
        };
        let bold = egui::TextFormat {
            color: t.text,
            font_id: egui::FontId::proportional(13.0),
            ..Default::default()
        };
        let line = if let Some(rest) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
        {
            job.append("• ", 0.0, body.clone());
            rest
        } else {
            line
        };
        for (k, part) in line.split('`').enumerate() {
            if k % 2 == 1 {
                job.append(part, 0.0, mono.clone());
            } else {
                for (b, piece) in part.split("**").enumerate() {
                    job.append(
                        piece,
                        0.0,
                        if b % 2 == 1 {
                            bold.clone()
                        } else {
                            body.clone()
                        },
                    );
                }
            }
        }
        job.wrap.max_width = ui.available_width();
        ui.label(job);
    }
}

fn code_block(
    ui: &mut egui::Ui,
    id: (usize, usize),
    body: &str,
    out: &mut Vec<PanelAction>,
    t: &Tokens,
) {
    egui::Frame::new()
        .fill(t.window)
        .corner_radius(4.0)
        .inner_margin(6.0)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(
                egui::Label::new(
                    egui::RichText::new(body.trim_end())
                        .monospace()
                        .color(t.text),
                )
                .wrap(),
            );
            ui.horizontal(|ui| {
                ui.push_id(id, |ui| {
                    let t = &crate::ui::kit::tokens(ui);
                    if crate::ui::kit::icon_button_sized(
                        ui,
                        crate::ui::icons::TERMINAL,
                        "Insert: type into the focused terminal without pressing Enter",
                        false,
                        true,
                        24.0,
                        t,
                    )
                    .clicked()
                    {
                        out.push(PanelAction::Insert(body.to_string()));
                    }
                    if crate::ui::kit::icon_button_sized(
                        ui,
                        crate::ui::icons::COPY,
                        "Copy",
                        false,
                        true,
                        24.0,
                        t,
                    )
                    .clicked()
                    {
                        out.push(PanelAction::Copy(body.to_string()));
                    }
                    if crate::ui::kit::icon_button_sized(
                        ui,
                        crate::ui::icons::PLAY,
                        "Run: insert and press Enter (asks first)",
                        false,
                        true,
                        24.0,
                        t,
                    )
                    .clicked()
                    {
                        out.push(PanelAction::Run(body.to_string()));
                    }
                });
            });
        });
}

pub enum SettingsOutcome {
    Save,
    Cancel,
}

pub fn settings_dialog(
    ctx: &egui::Context,
    f: &mut SettingsForm,
    t: &Tokens,
) -> Option<SettingsOutcome> {
    let mut out = None;
    let modal = egui::Modal::new(egui::Id::unique("ai-settings")).show(ctx, |ui| {
        ui.set_width(440.0);
        ui.heading("Bring your own AI");
        ui.label(
            egui::RichText::new("Your API key is stored in the system keychain on this device.")
                .color(t.text_dim)
                .size(11.0),
        );
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            for p in [
                Provider::Anthropic,
                Provider::OpenAi,
                Provider::Gemini,
                Provider::Local,
            ] {
                if ui.selectable_label(f.provider == p, p.label()).clicked() && f.provider != p {
                    f.provider = p;
                    f.model = p.default_model().to_string();
                    f.key.clear();
                    f.has_key = false;
                }
            }
        });
        ui.add_space(6.0);
        egui::Grid::new("ai-form")
            .num_columns(2)
            .spacing([10.0, 6.0])
            .show(ui, |ui| {
                if f.provider == Provider::Local {
                    ui.label("Base URL");
                    ui.add_sized(
                        [300.0, 24.0],
                        egui::TextEdit::singleline(&mut f.base_url).hint_text(DEFAULT_LOCAL_URL),
                    );
                    ui.end_row();
                    ui.label("");
                    ui.label(
                        egui::RichText::new(
                            "Any OpenAI-compatible server: Ollama, LM Studio, llama.cpp, vLLM…",
                        )
                        .color(t.text_dim)
                        .size(11.0),
                    );
                    ui.end_row();
                }
                ui.label(if f.provider == Provider::Local {
                    "API key (optional)"
                } else {
                    "API key"
                });
                let hint = match f.provider {
                    Provider::Local => "Leave blank if your server needs none",
                    Provider::Gemini => "AIza…",
                    _ => "sk-…",
                };
                let hint = if f.has_key {
                    "•••••• saved (type to replace)"
                } else {
                    hint
                };
                ui.add_sized(
                    [300.0, 24.0],
                    egui::TextEdit::singleline(&mut f.key)
                        .password(true)
                        .hint_text(hint),
                );
                ui.end_row();
                ui.label("Model");
                ui.add_sized(
                    [300.0, 24.0],
                    egui::TextEdit::singleline(&mut f.model).hint_text(f.provider.default_model()),
                );
                ui.end_row();
                ui.label("");
                let examples = match f.provider {
                    Provider::OpenAi => "e.g. gpt-4o-mini, gpt-4.1",
                    Provider::Anthropic => "e.g. claude-sonnet-5, claude-haiku-4-5",
                    Provider::Gemini => "e.g. gemini-2.5-flash, gemini-2.5-pro",
                    Provider::Local => {
                        "The model name exactly as your server exposes it, e.g. llama3.1"
                    }
                };
                ui.label(egui::RichText::new(examples).color(t.text_dim).size(11.0));
                ui.end_row();
            });
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui
                .add_enabled(f.can_save(), egui::Button::new("Save"))
                .clicked()
            {
                out = Some(SettingsOutcome::Save);
            }
            if crate::ui::kit::secondary_button(ui, "Cancel", &crate::ui::kit::tokens(ui)).clicked()
            {
                out = Some(SettingsOutcome::Cancel);
            }
        });
    });
    if modal.should_close() && out.is_none() {
        out = Some(SettingsOutcome::Cancel);
    }
    out
}

/// "Run these commands?" Returns `Some(true)` to run, `Some(false)` to cancel.
pub fn confirm_run(ctx: &egui::Context, session: &str, text: &str, t: &Tokens) -> Option<bool> {
    let mut out = None;
    let modal = egui::Modal::new(egui::Id::unique("ai-run-confirm")).show(ctx, |ui| {
        ui.set_width(440.0);
        ui.heading("Run in the terminal?");
        ui.label(format!(
            "These lines will be typed into “{session}” and run with Enter:"
        ));
        egui::Frame::new()
            .fill(t.window)
            .inner_margin(6.0)
            .corner_radius(4.0)
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .max_height(200.0)
                    .show(ui, |ui| {
                        ui.add(
                            egui::Label::new(egui::RichText::new(text.trim_end()).monospace())
                                .wrap(),
                        );
                    });
            });
        ui.label(
            egui::RichText::new("AI suggestions can be wrong. Read them before running.")
                .color(t.warning)
                .size(11.0),
        );
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if crate::ui::kit::primary_button_icon(
                ui,
                crate::ui::icons::PLAY,
                "Run",
                &crate::ui::kit::tokens(ui),
            )
            .clicked()
            {
                out = Some(true);
            }
            if crate::ui::kit::secondary_button(ui, "Cancel", &crate::ui::kit::tokens(ui)).clicked()
            {
                out = Some(false);
            }
        });
    });
    if modal.should_close() && out.is_none() {
        out = Some(false);
    }
    out
}
