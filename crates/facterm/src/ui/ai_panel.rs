//! AI chat panel (baseline §9.11), its settings dialog and the Run confirm.

use crate::ai::{AiUi, Role, Seg, SettingsForm, segments};
use crate::theme::{RADIUS_M, Tokens};
use crate::ui::{icons, kit, tool_parts as parts};
use facterm_core::ai::{DEFAULT_LOCAL_URL, Provider};

/// Narrowest, first and widest width.
pub const WIDTH: (f32, f32, f32) = (300.0, 384.0, 640.0);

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
        ui.label(icons::rich(icons::SPARKLE, 16.0).color(t.text_dim));
        ui.label(egui::RichText::new("AI assistant").font(kit::semibold(14.0)));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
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
    if !configured {
        parts::empty(
            ui,
            icons::SPARKLE,
            "Ask questions about your sessions. Add your own OpenAI, Anthropic or Gemini key, or point at a local model, to start.",
            t,
            |ui| {
                if kit::primary_button(ui, "Configure AI provider", t).clicked() {
                    out.push(PanelAction::OpenSettings);
                }
            },
        );
        privacy(ui, t);
        return out;
    }
    egui::Panel::bottom("ai-composer")
        .resizable(false)
        .show_separator_line(false)
        .frame(egui::Frame::new().inner_margin(egui::Margin {
            top: 8,
            ..Default::default()
        }))
        .show(ui, |ui| composer(ui, st, model_label, &mut out, t));
    if st.messages.is_empty() && st.pending.is_none() {
        parts::empty(
            ui,
            icons::TERMINAL,
            "Ask about the terminal in front: what an error means, which command to run next.",
            t,
            |_| {},
        );
        privacy(ui, t);
        return out;
    }
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .stick_to_bottom(true)
        .show(ui, |ui| {
            for (i, m) in st.messages.iter().enumerate() {
                match m.role {
                    Role::User => user_bubble(ui, &m.text, t),
                    Role::Error => parts::error(ui, &m.text, t),
                    Role::Assistant => {
                        for (j, seg) in segments(&m.text).into_iter().enumerate() {
                            match seg {
                                Seg::Text(s) => prose(ui, &s, t),
                                Seg::Code { lang, body } => {
                                    code_block(ui, (i, j), &lang, &body, &mut out, t)
                                }
                            }
                        }
                    }
                }
                ui.add_space(8.0);
            }
            if st.pending.is_some() {
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new().size(14.0).color(t.text_dim));
                    ui.label(egui::RichText::new("Thinking…").color(t.text_dim));
                });
            }
        });
    out
}

fn privacy(ui: &mut egui::Ui, t: &Tokens) {
    ui.vertical_centered(|ui| {
        ui.set_max_width(ui.available_width().min(320.0));
        parts::help(
            ui,
            "IP addresses, passwords and keys are removed from the terminal text before it leaves your device.",
            t,
        );
    });
}

fn user_bubble(ui: &mut egui::Ui, text: &str, t: &Tokens) {
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
        let width = ui.available_width() * 0.85;
        egui::Frame::new()
            .fill(t.selected())
            .corner_radius(RADIUS_M)
            .inner_margin(egui::Margin::symmetric(12, 8))
            .show(ui, |ui| {
                ui.set_max_width(width);
                ui.add(egui::Label::new(text).halign(egui::Align::Min).wrap());
            });
    });
}

/// The question field with its options and the send button.
fn composer(
    ui: &mut egui::Ui,
    st: &mut AiUi,
    model_label: &str,
    out: &mut Vec<PanelAction>,
    t: &Tokens,
) {
    let busy = st.pending.is_some();
    let id = egui::Id::unique("ai-composer-text");
    let focused = ui.memory(|m| m.has_focus(id));
    egui::Frame::new()
        .fill(t.field)
        .stroke(egui::Stroke::new(
            1.0,
            if focused { t.ring() } else { t.border },
        ))
        .corner_radius(RADIUS_M)
        .inner_margin(egui::Margin {
            left: 12,
            right: 6,
            top: 8,
            bottom: 6,
        })
        .show(ui, |ui| {
            // Enter sends, Shift+Enter starts a new line.
            let newline = egui::KeyboardShortcut::new(egui::Modifiers::SHIFT, egui::Key::Enter);
            let edit = egui::ScrollArea::vertical()
                .max_height(120.0)
                .show(ui, |ui| {
                    ui.add(
                        egui::TextEdit::multiline(&mut st.input)
                            .id(id)
                            .desired_rows(2)
                            .desired_width(f32::INFINITY)
                            .frame(egui::Frame::NONE)
                            .return_key(newline)
                            .hint_text("Ask about the current session…"),
                    )
                })
                .inner;
            let edit = parts::named(edit, "Message");
            let enter = edit.has_focus()
                && ui.input(|i| i.key_pressed(egui::Key::Enter) && !i.modifiers.shift);
            let mut send = false;
            ui.horizontal(|ui| {
                parts::check(ui, &mut st.include_output, "Include terminal output", t)
                    .on_hover_text("Sends the last 400 lines of the focused pane, redacted");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    send = send_button(ui, busy, !st.input.trim().is_empty(), t);
                });
            });
            if (enter || send) && !busy && !st.input.trim().is_empty() {
                let text = std::mem::take(&mut st.input);
                out.push(PanelAction::Send(text.trim().to_string()));
                edit.request_focus();
            }
        });
    ui.horizontal(|ui| {
        ui.spacing_mut().interact_size.y = 0.0;
        ui.add_space(4.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if let Some(n) = st.last_context_lines {
                let lines = parts::plural(n, "line");
                ui.label(parts::meta(format!("Sent {lines}, redacted"), t));
            }
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.add(egui::Label::new(parts::meta(model_label, t)).truncate());
            });
        });
    });
}

/// The round send button: working, ready or nothing to send.
fn send_button(ui: &mut egui::Ui, busy: bool, ready: bool, t: &Tokens) -> bool {
    let on = ready && !busy;
    let sense = if on {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(egui::Vec2::splat(28.0), sense);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, on, "Send"));
    if busy {
        ui.place(
            rect.shrink(6.0),
            egui::Spinner::new().size(16.0).color(t.text_dim),
        );
        resp.on_hover_text("Waiting for the answer");
        return false;
    }
    let (fill, ink) = match (on, resp.hovered()) {
        (false, _) => (t.hover, t.text_dim),
        (true, false) => (t.accent, t.on_accent),
        (true, true) => (t.accent_hover, t.on_accent),
    };
    ui.painter().circle_filled(rect.center(), 13.0, fill);
    if resp.has_focus() {
        let ring = egui::Stroke::new(1.5, t.ring());
        ui.painter().circle_stroke(rect.center(), 14.0, ring);
    }
    icons::paint(ui.painter(), rect.center(), icons::ARROW_UP, 15.0, ink);
    resp.on_hover_text(if on { "Send" } else { "Write a question first" })
        .clicked()
}

/// Prose with light Markdown: headings and bullets keep their shape,
/// `inline code` is monospace.
fn prose(ui: &mut egui::Ui, text: &str, t: &Tokens) {
    for line in text.lines() {
        let trimmed = line.trim_start();
        if let Some(h) = trimmed.strip_prefix('#') {
            ui.label(
                egui::RichText::new(h.trim_start_matches('#').trim()).font(kit::semibold(14.0)),
            );
            continue;
        }
        let mut job = egui::text::LayoutJob::default();
        let body = egui::TextFormat {
            font_id: egui::FontId::proportional(kit::BODY),
            color: t.text,
            ..Default::default()
        };
        let mono = egui::TextFormat {
            font_id: egui::FontId::monospace(12.0),
            color: t.text,
            background: t.selected(),
            ..Default::default()
        };
        let bold = egui::TextFormat {
            color: t.text,
            font_id: kit::semibold(kit::BODY),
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

/// Icon, tooltip, and what a press asks for with the block's text.
type CodeAction = (char, &'static str, fn(String) -> PanelAction);

/// A command block. Its actions show when the pointer is over it or when one
/// of them has the keyboard.
fn code_block(
    ui: &mut egui::Ui,
    id: (usize, usize),
    lang: &str,
    body: &str,
    out: &mut Vec<PanelAction>,
    t: &Tokens,
) {
    let key = egui::Id::unique(("ai-code", id));
    let was = ui.data(|d| d.get_temp::<bool>(key)).unwrap_or(false);
    let mut focused = false;
    let block = ui.push_id(id, |ui| {
        parts::code_frame(ui, t, |ui| {
            ui.horizontal(|ui| {
                ui.label(parts::meta(lang, t));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    if !was {
                        ui.set_opacity(0.0);
                    }
                    let actions: [CodeAction; 3] = [
                        (
                            icons::PLAY,
                            "Run: insert and press Enter (asks first)",
                            PanelAction::Run,
                        ),
                        (icons::COPY, "Copy", PanelAction::Copy),
                        (
                            icons::TERMINAL,
                            "Insert: type into the focused terminal without pressing Enter",
                            PanelAction::Insert,
                        ),
                    ];
                    for (icon, tip, action) in actions {
                        let r = kit::icon_button_sized(ui, icon, tip, false, true, 24.0, t);
                        parts::focus_edge(ui, &r, t);
                        focused |= r.has_focus();
                        if r.clicked() {
                            out.push(action(body.to_string()));
                        }
                    }
                });
            });
            ui.add(egui::Label::new(parts::mono(body.trim_end())).wrap());
        });
    });
    let shown = focused || ui.rect_contains_pointer(block.response.rect);
    if shown != was {
        ui.data_mut(|d| d.insert_temp(key, shown));
        ui.ctx().request_repaint();
    }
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
    let modal = egui::Modal::new(egui::Id::unique("ai-settings"))
        .frame(parts::dialog_frame(t))
        .show(ctx, |ui| {
            ui.set_width(460.0);
            kit::title(ui, "Bring your own AI");
            parts::help(
                ui,
                "Your API key is stored in the system keychain on this device.",
                t,
            );
            ui.add_space(8.0);
            let mut p = f.provider;
            let picked = parts::form_row(ui, "Provider", |ui| {
                kit::segmented(
                    ui,
                    &mut p,
                    &[
                        (Provider::Anthropic, None, Provider::Anthropic.label()),
                        (Provider::OpenAi, None, Provider::OpenAi.label()),
                        (Provider::Gemini, None, Provider::Gemini.label()),
                        (Provider::Local, None, "Local"),
                    ],
                    t,
                )
            });
            if picked {
                f.provider = p;
                f.model = p.default_model().to_string();
                f.key.clear();
                f.has_key = false;
            }
            if p == Provider::Local {
                form_field(
                    ui,
                    "Base URL",
                    egui::TextEdit::singleline(&mut f.base_url).hint_text(DEFAULT_LOCAL_URL),
                    "Any OpenAI-compatible server: Ollama, LM Studio, llama.cpp, vLLM…",
                    t,
                );
            }
            let hint = match p {
                _ if f.has_key => "•••••• saved (type to replace)",
                Provider::Local => "Leave empty if your server needs none",
                Provider::Gemini => "AIza…",
                _ => "sk-…",
            };
            form_field(
                ui,
                "API key",
                egui::TextEdit::singleline(&mut f.key)
                    .password(true)
                    .hint_text(hint),
                "",
                t,
            );
            let examples = match p {
                Provider::OpenAi => "For example gpt-4o-mini or gpt-4.1",
                Provider::Anthropic => "For example claude-sonnet-5 or claude-haiku-4-5",
                Provider::Gemini => "For example gemini-2.5-flash or gemini-2.5-pro",
                Provider::Local => {
                    "The model name exactly as your server gives it, for example llama3.1"
                }
            };
            form_field(
                ui,
                "Model",
                egui::TextEdit::singleline(&mut f.model).hint_text(p.default_model()),
                examples,
                t,
            );
            ui.add_space(8.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                let why = if p == Provider::Local {
                    "Enter the base URL and the model first"
                } else {
                    "Enter an API key first"
                };
                let save = ui
                    .add_enabled_ui(f.can_save(), |ui| kit::primary_button(ui, "Save", t))
                    .inner
                    .on_disabled_hover_text(why);
                if save.clicked() {
                    out = Some(SettingsOutcome::Save);
                }
                if kit::secondary_button(ui, "Cancel", t).clicked() {
                    out = Some(SettingsOutcome::Cancel);
                }
            });
        });
    if modal.should_close() && out.is_none() {
        out = Some(SettingsOutcome::Cancel);
    }
    out
}

/// A labelled field with its help line on the same column.
fn form_field(ui: &mut egui::Ui, label: &str, edit: egui::TextEdit<'_>, help: &str, t: &Tokens) {
    parts::form_row(ui, label, |ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            let width = ui.available_width();
            parts::named(parts::field(ui, edit, width, t), label);
            if !help.is_empty() {
                parts::help(ui, help, t);
            }
        });
    });
}

/// "Run these commands?" Returns `Some(true)` to run, `Some(false)` to cancel.
pub fn confirm_run(ctx: &egui::Context, session: &str, text: &str, t: &Tokens) -> Option<bool> {
    let mut out = None;
    let modal = egui::Modal::new(egui::Id::unique("ai-run-confirm"))
        .frame(parts::dialog_frame(t))
        .show(ctx, |ui| {
            ui.set_width(440.0);
            kit::title(ui, "Run in the terminal?");
            ui.label(format!(
                "These lines will be typed into “{session}” and run with Enter:"
            ));
            parts::code_frame(ui, t, |ui| {
                egui::ScrollArea::vertical()
                    .max_height(200.0)
                    .show(ui, |ui| {
                        ui.add(egui::Label::new(parts::mono(text.trim_end())).wrap());
                    });
            });
            parts::notice(
                ui,
                icons::WARNING,
                t.warning,
                "AI suggestions can be wrong. Read them before running.",
            );
            ui.add_space(8.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                if kit::primary_button_icon(ui, icons::PLAY, "Run", t).clicked() {
                    out = Some(true);
                }
                if kit::secondary_button(ui, "Cancel", t).clicked() {
                    out = Some(false);
                }
            });
        });
    if modal.should_close() && out.is_none() {
        out = Some(false);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::Message;
    use egui_kittest::kittest::Queryable;

    fn panel(st: AiUi) -> egui_kittest::Harness<'static, (AiUi, Vec<PanelAction>)> {
        parts::harness((st, Vec::new()), |ui, (st, out), t| {
            out.extend(show(ui, st, true, "Local model · llama3.1", t));
        })
    }

    #[test]
    fn enter_sends_and_shift_enter_starts_a_line() {
        let mut h = panel(AiUi::new());
        h.get_by_label("Message").focus();
        h.run_steps(2);
        h.key_press(egui::Key::Enter);
        h.run_steps(2);
        assert!(h.state().1.is_empty(), "an empty question is not sent");
        h.get_by_label("Message").type_text("why");
        h.run_steps(2);
        h.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::Enter);
        h.run_steps(2);
        assert_eq!(h.state().0.input, "why\n");
        h.key_press(egui::Key::Enter);
        h.run_steps(2);
        let (st, out) = h.state();
        assert!(matches!(&out[..], [PanelAction::Send(q)] if q == "why"));
        assert!(st.input.is_empty());
    }

    #[test]
    fn code_actions_work_from_the_keyboard() {
        let mut st = AiUi::new();
        st.messages.push(Message {
            role: Role::Assistant,
            text: "```sh\nuptime\n```".into(),
        });
        let mut h = panel(st);
        h.get_by_label("Copy").focus();
        h.run_steps(2);
        h.key_press(egui::Key::Enter);
        h.run_steps(2);
        assert!(matches!(&h.state().1[..], [PanelAction::Copy(c)] if c == "uptime\n"));
    }
}
