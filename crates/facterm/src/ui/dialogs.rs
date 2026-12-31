//! Confirm and prompt dialogs (baseline §9.13).

use crate::theme::Tokens;
use crate::ui::{kit, tool_parts as parts};
use egui::Color32;
use facterm_core::layout::PaneId;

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
    DeleteFiles(PaneId, Vec<String>),
    /// Start the transfers waiting for an overwrite confirmation.
    Overwrite,
    NewWorkspace,
    RenameWorkspace(usize),
    CloseWorkspace(usize),
    /// An empty answer goes back to the automatic title.
    RenameTab(u64),
    /// Send this text to the panes the question named.
    Paste(Vec<PaneId>, String),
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
    Paste {
        target: String,
        preview: PastePreview,
        never: bool,
        then: Pending,
    },
}

/// Lines shown before a paste, and characters shown of each: enough to read
/// all of what a person pastes, since what is cut could be what matters.
const PREVIEW_LINES: usize = 500;
const PREVIEW_CHARS: usize = 2000;

/// The start of a text about to be pasted, safe to show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PastePreview {
    lines: Vec<String>,
    total: usize,
    ends_with_return: bool,
}

impl PastePreview {
    fn of(text: &str) -> PastePreview {
        let ends_with_return = text.ends_with(['\n', '\r']);
        let mut lines = Vec::new();
        let mut total = 0;
        let mut rest = text;
        while !rest.is_empty() {
            let end = rest.find(['\n', '\r']).unwrap_or(rest.len());
            if total < PREVIEW_LINES {
                lines.push(visible(&rest[..end]));
            }
            total += 1;
            rest = &rest[end..];
            rest = rest
                .strip_prefix("\r\n")
                .or_else(|| rest.strip_prefix(['\n', '\r']))
                .unwrap_or(rest);
        }
        PastePreview {
            lines,
            total,
            ends_with_return,
        }
    }

    /// What pasting does, in words.
    fn outcome(&self, target: &str) -> String {
        match (self.total, self.ends_with_return) {
            (1, true) => format!("It runs in {target} at once."),
            (1, false) => format!("It is typed into {target} and waits for Enter."),
            (_, true) => format!("Each line runs in {target} at once."),
            (_, false) => format!(
                "Each line runs in {target} at once, except the last one, which waits for Enter."
            ),
        }
    }
}

/// One line, cut to [`PREVIEW_CHARS`], with control and invisible characters
/// written out. Backslashes stay single: this is read, not parsed.
fn visible(line: &str) -> String {
    let cut = line
        .char_indices()
        .nth(PREVIEW_CHARS)
        .map_or(line.len(), |(i, _)| i);
    let mut out = String::with_capacity(cut);
    for (i, part) in line[..cut].split('\\').enumerate() {
        if i > 0 {
            out.push('\\');
        }
        out.push_str(&facterm_mcp::gate::escape_for_banner(part));
    }
    if cut < line.len() {
        out.push('…');
    }
    out
}

/// "Paste 12 lines?" with the text and what will happen. `target` is a session
/// name, or "5 sessions" with MultiExec. The answer's value is `Some("never")`
/// when the user does not want to be asked again.
pub fn paste_modal(targets: Vec<PaneId>, target: &str, text: String) -> Modal {
    Modal::Paste {
        target: target.into(),
        preview: PastePreview::of(&text),
        never: false,
        then: Pending::Paste(targets, text),
    }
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

/// What a prompt answers with; `None` while it cannot be accepted. Tab titles
/// are free text, and an empty one means the automatic title.
fn prompt_value(then: &Pending, value: &str) -> Option<String> {
    match then {
        Pending::RenameTab(_) => Some(value.trim().to_string()),
        _ => clean_name(value),
    }
}

/// The dim behind a sheet.
pub fn backdrop(t: &Tokens) -> Color32 {
    Color32::from_black_alpha(if t.dark { 130 } else { 60 })
}

/// The tokens of controls on the cards of a sheet. In the dark those cards are
/// as light as a field, so everything on them goes one step up.
pub fn on_card(t: &Tokens) -> Tokens {
    if !t.dark {
        return *t;
    }
    Tokens {
        field: t.hover,
        hover: t.hover.lerp_to_gamma(t.text, 0.08),
        border: t.hover.lerp_to_gamma(t.text, 0.06),
        ..*t
    }
}

/// A modal sheet over the window. The caller sets the width.
pub fn sheet(id: &str, margin: impl Into<egui::Margin>, t: &Tokens) -> egui::Modal {
    egui::Modal::new(egui::Id::unique(id))
        .frame(kit::sheet_frame(t).inner_margin(margin))
        .backdrop_color(backdrop(t))
}

/// Gives the fields and pickers of `ui` a hairline, and the accent ring to
/// the one being edited.
pub fn field_style(ui: &mut egui::Ui, t: &Tokens) {
    let v = ui.visuals_mut();
    let line = egui::Stroke::new(1.0, t.border);
    for (w, fill) in [
        (&mut v.widgets.inactive, t.field),
        (&mut v.widgets.hovered, t.hover),
        (&mut v.widgets.active, t.hover),
        (&mut v.widgets.open, t.hover),
    ] {
        w.bg_fill = fill;
        w.weak_bg_fill = fill;
    }
    v.widgets.inactive.bg_stroke = line;
    v.widgets.hovered.bg_stroke = line;
    v.widgets.open.bg_stroke = egui::Stroke::new(1.0, t.ring());
    v.selection.stroke = egui::Stroke::new(1.0, t.ring());
}

/// A drop-down list of values. `name` is what screen readers call it.
pub fn pick<T: PartialEq, S: AsRef<str>>(
    ui: &mut egui::Ui,
    name: &str,
    width: f32,
    shown: &str,
    value: &mut T,
    options: impl IntoIterator<Item = (T, S)>,
    t: &Tokens,
) -> bool {
    let mut changed = false;
    let list = egui::ComboBox::from_id_salt(name)
        .width(width)
        .truncate()
        .selected_text(shown)
        .show_ui(ui, |ui| {
            menu_style(ui, t);
            for (v, label) in options {
                changed |= ui.selectable_value(value, v, label.as_ref()).changed();
            }
        });
    list.response
        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, name));
    changed
}

/// Neutral plates for the chosen entry of a drop-down list.
pub fn menu_style(ui: &mut egui::Ui, t: &Tokens) {
    let v = ui.visuals_mut();
    v.selection.bg_fill = t.selected();
    v.selection.stroke = egui::Stroke::new(1.0, t.text);
}

/// The title of a small sheet, and what it is about.
fn heading(ui: &mut egui::Ui, title: &str, message: &str, t: &Tokens) {
    ui.add(egui::Label::new(egui::RichText::new(title).font(kit::semibold(15.0))).wrap());
    if !message.is_empty() {
        ui.add(egui::Label::new(egui::RichText::new(message).color(t.text_dim)).wrap());
    }
}

/// The buttons at the bottom right of a sheet, the main one first.
fn buttons<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui.add_space(12.0);
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), 30.0),
        egui::Layout::right_to_left(egui::Align::Center),
        add,
    )
    .inner
}

pub fn show(ctx: &egui::Context, m: &mut Modal, t: &Tokens) -> Option<Answer> {
    let t = &on_card(t);
    let mut answer = None;
    let room = ctx.content_rect().size() - egui::vec2(32.0, 32.0);
    let resp = sheet("facterm-dialog", 20, t).show(ctx, |ui| {
        let width = if matches!(m, Modal::Paste { .. }) {
            560.0
        } else {
            420.0
        };
        ui.set_width(f32::min(width, room.x - 42.0));
        field_style(ui, t);
        let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
        match m {
            Modal::Confirm {
                title,
                message,
                ok,
                danger,
                then,
            } => {
                heading(ui, title, message, t);
                buttons(ui, |ui| {
                    let b = if *danger {
                        kit::danger_button(ui, ok, t)
                    } else {
                        kit::primary_button(ui, ok, t)
                    };
                    let cancel = kit::secondary_button(ui, "Cancel", t);
                    if cancel.clicked() {
                        answer = Some(Answer::Cancel);
                    } else if b.clicked() || (enter && !cancel.has_focus()) {
                        answer = Some(Answer::Ok(then.clone(), None));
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
                heading(ui, title, "", t);
                ui.add_space(4.0);
                let label = ui.label(egui::RichText::new(label.as_str()).color(t.text_dim));
                let hint = if matches!(then, Pending::RenameTab(_)) {
                    "Automatic title"
                } else {
                    ""
                };
                let w = ui.available_width();
                let edit = egui::TextEdit::singleline(value)
                    .id(egui::Id::unique("facterm-dialog-value"))
                    .hint_text(hint);
                let r = parts::field(ui, edit, w, t).labelled_by(label.id);
                if *focus {
                    r.request_focus();
                    let mut st = egui::TextEdit::load_state(ui.ctx(), r.id).unwrap_or_default();
                    st.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                        egui::text::CCursor::new(0),
                        egui::text::CCursor::new(value.chars().count()),
                    )));
                    st.store(ui.ctx(), r.id);
                    *focus = false;
                }
                let accepted = prompt_value(then, value);
                buttons(ui, |ui| {
                    let ok = ui
                        .add_enabled_ui(accepted.is_some(), |ui| kit::primary_button(ui, "OK", t))
                        .inner;
                    if kit::secondary_button(ui, "Cancel", t).clicked() {
                        answer = Some(Answer::Cancel);
                    } else if accepted.is_some() && (ok.clicked() || (r.lost_focus() && enter)) {
                        answer = Some(Answer::Ok(then.clone(), accepted));
                    }
                });
            }
            Modal::Paste {
                target,
                preview,
                never,
                then,
            } => {
                let title = format!("Paste {}?", parts::plural(preview.total, "line"));
                heading(ui, &title, &preview.outcome(target), t);
                ui.add_space(6.0);
                parts::code_frame(ui, t, |ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    let left = preview.total - preview.lines.len();
                    egui::ScrollArea::vertical()
                        .max_height((room.y - 220.0).clamp(60.0, 320.0))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            for l in &preview.lines {
                                let text = parts::mono(l);
                                ui.add(egui::Label::new(text).wrap());
                            }
                        });
                    if left > 0 {
                        ui.label(parts::meta(
                            format!("and {}", parts::plural(left, "more line")),
                            t,
                        ));
                    }
                });
                buttons(ui, |ui| {
                    let ok = kit::primary_button(ui, "Paste", t);
                    let cancel = kit::secondary_button(ui, "Cancel", t);
                    let again = ui
                        .with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            parts::check(ui, never, "Do not ask again", t)
                        })
                        .inner;
                    if cancel.clicked() {
                        answer = Some(Answer::Cancel);
                    } else if ok.clicked() || (enter && !cancel.has_focus() && !again.has_focus()) {
                        answer = Some(Answer::Ok(then.clone(), never.then(|| "never".into())));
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
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable as _;

    #[test]
    fn prompt_values_are_cleaned() {
        assert_eq!(clean_name("  a/b "), Some("a-b".into()));
        assert_eq!(clean_name("   "), None);
    }

    /// Shows `m` until it is answered, pressing `keys` one after the other.
    /// `None` when nothing answered, `Some(None)` when it was cancelled.
    fn answer(m: Modal, keys: &[egui::Key]) -> Option<Option<(Pending, Option<String>)>> {
        drive(m, |h| {
            for k in keys {
                h.key_press(*k);
                h.step();
            }
        })
    }

    type Answered = Option<Option<(Pending, Option<String>)>>;

    fn drive(m: Modal, act: impl FnOnce(&mut Harness<'_, (Modal, Answered)>)) -> Answered {
        let mut h = Harness::builder()
            .with_size(egui::vec2(900.0, 560.0))
            .build_ui_state(
                |ui, (m, got): &mut (Modal, Answered)| {
                    crate::fonts::install_fonts(ui.ctx());
                    match show(ui.ctx(), m, &crate::theme::DARK) {
                        Some(Answer::Ok(p, v)) => *got = Some(Some((p, v))),
                        Some(Answer::Cancel) => *got = Some(None),
                        None => {}
                    }
                },
                (m, None),
            );
        h.step();
        h.step();
        act(&mut h);
        h.step();
        h.into_state().1
    }

    #[test]
    fn renaming_a_tab_accepts_slashes_and_nothing() {
        let rename = Pending::RenameTab(2);
        assert_eq!(prompt_value(&rename, " a/b "), Some("a/b".into()));
        assert_eq!(prompt_value(&rename, "  "), Some(String::new()));
        assert_eq!(prompt_value(&Pending::NewWorkspace, "  "), None);

        let m = Modal::prompt("Rename tab", "Title", "old", rename.clone());
        // The old title is selected, so one key clears it.
        assert_eq!(
            answer(m, &[egui::Key::Backspace, egui::Key::Enter]),
            Some(Some((rename, Some(String::new()))))
        );
        let m = Modal::prompt("New workspace", "Name", "old", Pending::NewWorkspace);
        assert_eq!(
            answer(m, &[egui::Key::Backspace, egui::Key::Enter]),
            None,
            "other names cannot be empty"
        );
    }

    #[test]
    fn paste_preview_counts_lines_and_shows_control_characters() {
        let p = PastePreview::of("ls\r\n\x1b[31mrm C:\\tmp\n\tx");
        assert_eq!(p.total, 3);
        assert_eq!(p.lines, ["ls", "\\x1b[31mrm C:\\tmp", "\\tx"]);
        assert!(!p.ends_with_return);
        assert!(p.outcome("rtr").contains("waits for Enter"));

        let p = PastePreview::of("a\rb\r");
        assert_eq!((p.total, p.ends_with_return), (2, true));
        assert!(!p.outcome("rtr").contains("waits for Enter"));
        assert_eq!(PastePreview::of("a\n\n").total, 2, "an empty line counts");

        let long = format!("{}\n", "x".repeat(5000)).repeat(PREVIEW_LINES + 3);
        let p = PastePreview::of(&long);
        assert_eq!((p.total, p.lines.len()), (PREVIEW_LINES + 3, PREVIEW_LINES));
        assert_eq!(p.lines[0].chars().count(), PREVIEW_CHARS + 1);
        assert!(p.lines[0].ends_with('…'));
    }

    #[test]
    fn paste_answers() {
        let pane = PaneId(7);
        let m = || paste_modal(vec![pane], "core-router-1", "a\nb\n".into());
        let then = Pending::Paste(vec![pane], "a\nb\n".into());
        assert_eq!(
            answer(m(), &[egui::Key::Enter]),
            Some(Some((then.clone(), None)))
        );
        assert_eq!(answer(m(), &[egui::Key::Escape]), Some(None));
        let never = drive(m(), |h| {
            h.get_by_label("Do not ask again").click();
            h.step();
            h.step();
            h.get_by_label("Paste").click();
            h.step();
        });
        assert_eq!(never, Some(Some((then, Some("never".into())))));
    }
}
