//! Confirm and prompt dialogs (baseline §9.13).

use crate::theme::Tokens;

/// What to do once a dialog is accepted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pending {
    DeleteSession(String),
    DeleteFolder(String),
    NewFolder {
        parent: String,
    },
    RenameFolder(String),
    /// Delete these names in a pane's explorer folder.
    DeleteFiles(facterm_core::layout::PaneId, Vec<String>),
    /// Start the transfers waiting for an overwrite confirmation.
    Overwrite,
    NewWorkspace,
    RenameWorkspace(usize),
    CloseWorkspace(usize),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Modal {
    Confirm {
        title: String,
        message: String,
        ok: String,
        danger: bool,
        then: Pending,
    },
    Prompt {
        title: String,
        label: String,
        value: String,
        then: Pending,
        focus: bool,
    },
}

impl Modal {
    pub fn confirm(title: &str, message: &str, ok: &str, danger: bool, then: Pending) -> Modal {
        Modal::Confirm {
            title: title.into(),
            message: message.into(),
            ok: ok.into(),
            danger,
            then,
        }
    }

    pub fn prompt(title: &str, label: &str, value: &str, then: Pending) -> Modal {
        Modal::Prompt {
            title: title.into(),
            label: label.into(),
            value: value.into(),
            then,
            focus: true,
        }
    }
}

/// Result of a dialog this frame.
pub enum Answer {
    Ok(Pending, Option<String>),
    Cancel,
}

/// Prompt answers: trimmed, `/` replaced (folder names), never blank.
pub fn clean_name(s: &str) -> Option<String> {
    let v = s.trim().replace('/', "-");
    (!v.is_empty()).then_some(v)
}

pub fn show(ctx: &egui::Context, m: &mut Modal, t: &Tokens) -> Option<Answer> {
    let mut answer = None;
    let resp = egui::Modal::new(egui::Id::unique("facterm-dialog"))
        .backdrop_color(egui::Color32::from_black_alpha(128))
        .show(ctx, |ui| {
            ui.set_width(420.0);
            match m {
                Modal::Confirm {
                    title,
                    message,
                    ok,
                    danger,
                    then,
                } => {
                    ui.heading(title.as_str());
                    ui.add_space(6.0);
                    ui.add(egui::Label::new(message.as_str()).wrap());
                    ui.add_space(10.0);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let b = if *danger {
                            crate::ui::kit::danger_button(ui, ok.as_str(), t)
                        } else {
                            crate::ui::kit::primary_button(ui, ok.as_str(), t)
                        };
                        if b.clicked() || ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                            answer = Some(Answer::Ok(then.clone(), None));
                        }
                        if crate::ui::kit::secondary_button(ui, "Cancel", t).clicked() {
                            answer = Some(Answer::Cancel);
                        }
                    });
                }
                Modal::Prompt {
                    title,
                    label,
                    value,
                    then,
                    focus,
                } => {
                    ui.heading(title.as_str());
                    ui.add_space(6.0);
                    ui.label(label.as_str());
                    let r = ui.add_sized(
                        [ui.available_width(), 24.0],
                        egui::TextEdit::singleline(value),
                    );
                    if *focus {
                        r.request_focus();
                        if let Some(mut st) = egui::TextEdit::load_state(ui.ctx(), r.id) {
                            let all = egui::text::CCursorRange::two(
                                egui::text::CCursor::new(0),
                                egui::text::CCursor::new(value.chars().count()),
                            );
                            st.cursor.set_char_range(Some(all));
                            st.store(ui.ctx(), r.id);
                        }
                        *focus = false;
                    }
                    ui.add_space(10.0);
                    let valid = clean_name(value).is_some();
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let ok = ui.add_enabled(valid, egui::Button::new("OK"));
                        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        if valid && (ok.clicked() || enter) {
                            answer = Some(Answer::Ok(then.clone(), clean_name(value)));
                        }
                        if crate::ui::kit::secondary_button(ui, "Cancel", t).clicked() {
                            answer = Some(Answer::Cancel);
                        }
                    });
                }
            }
        });
    if answer.is_none() && resp.should_close() {
        answer = Some(Answer::Cancel);
    }
    answer
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompt_values_are_cleaned() {
        assert_eq!(clean_name("  a/b "), Some("a-b".into()));
        assert_eq!(clean_name("   "), None);
    }
}
