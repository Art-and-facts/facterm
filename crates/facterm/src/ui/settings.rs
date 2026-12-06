//! Settings: a sheet with a list of sections on the left and the selected
//! section's controls on the right.

use crate::settings::{FONT_MAX, FONT_MIN, Settings, ThemePref};
use crate::theme::Tokens;
use crate::ui::{icons, kit};
use facterm_core::known_hosts::HostEntry;
use facterm_core::secrets::StoreKind;

pub enum Action {
    RemoveHost(String, u16),
    Import,
    ImportMobaxterm,
    Agent(crate::ui::agent::SettingsAction),
    OpenLogFolder,
    AiSettings,
    ExportBackup,
    RestoreBackup,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Section {
    #[default]
    General,
    Appearance,
    Terminal,
    Ssh,
    Logging,
    Ai,
    Agent,
    Import,
}

pub const SECTIONS: &[(Section, char, &str)] = &[
    (Section::General, icons::GEAR, "General"),
    (Section::Appearance, icons::PALETTE, "Appearance"),
    (Section::Terminal, icons::TERMINAL, "Terminal"),
    (Section::Ssh, icons::KEY, "SSH and known hosts"),
    (Section::Logging, icons::LIST, "Logging"),
    (Section::Ai, icons::SPARKLE, "AI assistant"),
    (Section::Agent, icons::ROBOT, "Agent connector"),
    (Section::Import, icons::DOWNLOAD, "Import"),
];

/// Which section shows each setting.
#[cfg(test)]
pub const SECTION_FIELDS: &[(&str, Section)] = &[
    ("store", Section::General),
    ("theme", Section::Appearance),
    ("tint", Section::Appearance),
    ("ui_scale", Section::Appearance),
    ("font_size", Section::Appearance),
    ("osc52_clipboard", Section::Terminal),
    ("highlight", Section::Terminal),
    ("highlight_scheme", Section::Terminal),
    ("highlight_rules", Section::Terminal),
    ("known_hosts", Section::Ssh),
    ("host_key_policy", Section::Ssh),
    ("log.enabled", Section::Logging),
    ("log.folder", Section::Logging),
    ("log.template", Section::Logging),
    ("log.timestamps", Section::Logging),
    ("ai_provider", Section::Ai),
    ("agent", Section::Agent),
    ("import", Section::Import),
];

fn help(ui: &mut egui::Ui, text: &str, t: &Tokens) {
    ui.add(egui::Label::new(egui::RichText::new(text).color(t.text_dim).size(11.5)).wrap());
}

fn row(ui: &mut egui::Ui, label: &str, add: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal(|ui| {
        kit::field_label(ui, label, 150.0);
        add(ui);
    });
}

#[allow(clippy::too_many_arguments)]
pub fn show(
    ctx: &egui::Context,
    open: &mut bool,
    section: &mut Section,
    s: &mut Settings,
    store: StoreKind,
    hosts: &[HostEntry],
    agent: &crate::ui::agent::SettingsView,
    show_token: &mut bool,
    t: &Tokens,
) -> Vec<Action> {
    let mut out = Vec::new();
    let mut close = false;
    let modal = egui::Modal::new(egui::Id::unique("settings-modal"))
        .frame(egui::Frame::window(&ctx.global_style()).inner_margin(egui::Margin::ZERO))
        .show(ctx, |ui| {
            ui.set_width(780.0);
            ui.set_height(540.0);
            ui.horizontal_top(|ui| {
                // Section list.
                let (list, _) =
                    ui.allocate_exact_size(egui::vec2(200.0, 540.0), egui::Sense::hover());
                ui.painter().rect_filled(
                    list,
                    egui::CornerRadius {
                        nw: crate::theme::RADIUS_L,
                        ne: 0,
                        sw: crate::theme::RADIUS_L,
                        se: 0,
                    },
                    t.surface,
                );
                let mut y = list.top() + 12.0;
                for (sec, icon, label) in SECTIONS {
                    let r = egui::Rect::from_min_size(
                        egui::pos2(list.left() + 10.0, y),
                        egui::vec2(180.0, 32.0),
                    );
                    let resp =
                        ui.interact(r, ui.scope_id().with(("sec", label)), egui::Sense::click());
                    let selected = section == sec;
                    if selected {
                        ui.painter()
                            .rect_filled(r, crate::theme::RADIUS_S, t.selected());
                    } else if resp.hovered() {
                        ui.painter().rect_filled(r, crate::theme::RADIUS_S, t.hover);
                    }
                    let fg = if selected { t.accent } else { t.text_dim };
                    if selected {
                        icons::paint_fill(
                            ui.painter(),
                            r.left_center() + egui::vec2(16.0, 0.0),
                            *icon,
                            15.0,
                            fg,
                        );
                    } else {
                        icons::paint(
                            ui.painter(),
                            r.left_center() + egui::vec2(16.0, 0.0),
                            *icon,
                            15.0,
                            fg,
                        );
                    }
                    ui.painter().text(
                        r.left_center() + egui::vec2(34.0, 0.0),
                        egui::Align2::LEFT_CENTER,
                        *label,
                        egui::FontId::proportional(12.5),
                        if selected { t.text } else { t.text_dim },
                    );
                    if resp.clicked() {
                        *section = *sec;
                    }
                    y += 34.0;
                }
                // Selected section.
                ui.vertical(|ui| {
                    ui.set_width(560.0);
                    ui.add_space(18.0);
                    let title = SECTIONS
                        .iter()
                        .find(|(x, _, _)| x == section)
                        .map(|x| x.2)
                        .unwrap_or("");
                    ui.horizontal(|ui| {
                        ui.add_space(4.0);
                        kit::title(ui, title);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.add_space(12.0);
                            if kit::icon_button(ui, icons::X, "Close", false, t).clicked() {
                                close = true;
                            }
                        });
                    });
                    ui.add_space(10.0);
                    egui::ScrollArea::vertical()
                        .id_salt("settings-body")
                        .max_height(480.0)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.set_width(540.0);
                            section_body(
                                ui, *section, s, store, hosts, agent, show_token, t, &mut out,
                            );
                            ui.add_space(16.0);
                        });
                });
            });
        });
    if close || modal.should_close() {
        *open = false;
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn section_body(
    ui: &mut egui::Ui,
    section: Section,
    s: &mut Settings,
    store: StoreKind,
    hosts: &[HostEntry],
    agent: &crate::ui::agent::SettingsView,
    show_token: &mut bool,
    t: &Tokens,
    out: &mut Vec<Action>,
) {
    match section {
        Section::General => {
            kit::section_header(ui, "Saved passwords", t);
            let (text, color) = match store {
                StoreKind::Keychain => ("Stored in the system keychain.", t.text_dim),
                StoreKind::EncryptedFile => (
                    "No system keychain was found, so passwords are stored in an encrypted file next to the settings. This is weaker: anyone who can read your files can decrypt them.",
                    t.warning,
                ),
                StoreKind::Memory => (
                    "Passwords cannot be saved right now; they are kept only until facterm quits.",
                    t.warning,
                ),
            };
            ui.add(egui::Label::new(egui::RichText::new(text).color(color)).wrap());
        }
        Section::Appearance => {
            row(ui, "Theme", |ui| {
                kit::segmented(
                    ui,
                    &mut s.theme,
                    &[
                        (ThemePref::System, Some(icons::DESKTOP), "System"),
                        (ThemePref::Light, None, "Light"),
                        (ThemePref::Dark, None, "Dark"),
                    ],
                    t,
                );
            });
            row(ui, "Neutral tint", |ui| {
                let opts: Vec<(crate::theme::Tint, Option<char>, &str)> = crate::theme::Tint::ALL
                    .iter()
                    .map(|t| (*t, None, t.label()))
                    .collect();
                kit::segmented(ui, &mut s.tint, &opts, t);
            });
            help(
                ui,
                "Graphite is pure grey, Stone is warmer, Carbon is darker with more contrast. Status colours (green, orange, red) only mark states.",
                t,
            );
            row(ui, "Interface size", |ui| {
                ui.add(
                    egui::Slider::new(&mut s.ui_scale, 0.8..=1.5)
                        .step_by(0.05)
                        .custom_formatter(|v, _| format!("{:.0} %", v * 100.0)),
                );
            });
            row(ui, "Terminal font size", |ui| {
                ui.add(
                    egui::Slider::new(&mut s.font_size, FONT_MIN..=FONT_MAX)
                        .step_by(1.0)
                        .suffix(" px"),
                );
            });
        }
        Section::Terminal => {
            kit::toggle_row(
                ui,
                &mut s.osc52_clipboard,
                "Let programs in the terminal set the clipboard (OSC 52)",
                Some("Off by default: a remote host could otherwise replace what you paste next."),
                t,
            );
            ui.add_space(10.0);
            kit::section_header(ui, "Highlighting", t);
            kit::toggle_row(ui, &mut s.highlight, "Colour keywords in output", None, t);
            row(ui, "Scheme", |ui| {
                use facterm_core::highlight::Scheme;
                kit::segmented(
                    ui,
                    &mut s.highlight_scheme,
                    &[
                        (Scheme::Default, None, "General"),
                        (Scheme::Network, None, "Network devices"),
                    ],
                    t,
                );
            });
            help(
                ui,
                "Your rules (regular expressions) are applied last and win over the built-in ones.",
                t,
            );
            let mut remove = None;
            for (i, r) in s.highlight_rules.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    ui.add_sized(
                        [100.0, 26.0],
                        egui::TextEdit::singleline(&mut r.name).hint_text("name"),
                    );
                    ui.add_sized(
                        [230.0, 26.0],
                        egui::TextEdit::singleline(&mut r.pattern)
                            .hint_text(r"e.g. \bBGP\b")
                            .font(egui::TextStyle::Monospace),
                    );
                    let mut c = egui::Color32::from_rgb(r.color[0], r.color[1], r.color[2]);
                    if ui.color_edit_button_srgba(&mut c).changed() {
                        r.color = [c.r(), c.g(), c.b()];
                    }
                    ui.checkbox(&mut r.case_insensitive, "Aa")
                        .on_hover_text("Ignore case");
                    if kit::icon_button(ui, icons::TRASH, "Remove rule", false, t).clicked() {
                        remove = Some(i);
                    }
                });
                if let Err(e) = facterm_core::highlight::Highlighter::validate(r) {
                    ui.colored_label(t.danger, e);
                }
            }
            if let Some(i) = remove {
                s.highlight_rules.remove(i);
            }
            if kit::secondary_button_icon(ui, icons::PLUS, "Add rule", t).clicked() {
                s.highlight_rules.push(facterm_core::highlight::Rule {
                    name: String::new(),
                    pattern: String::new(),
                    color: [0xe0, 0x8a, 0x2e],
                    case_insensitive: true,
                });
            }
        }
        Section::Ssh => {
            kit::section_header(ui, "Host key checking", t);
            row(ui, "Unknown host keys", |ui| {
                use facterm_core::known_hosts::HostKeyPolicy as P;
                kit::segmented(
                    ui,
                    &mut s.host_key_policy,
                    &[
                        (P::Ask, None, P::Ask.label()),
                        (P::AcceptNew, None, P::AcceptNew.label()),
                        (P::Strict, None, P::Strict.label()),
                    ],
                    t,
                );
            });
            help(
                ui,
                "Ask shows the fingerprint before any password or key is sent (protects against man-in-the-middle). Strict refuses every host not listed below. A changed key is always refused.",
                t,
            );
            ui.add_space(8.0);
            kit::section_header(ui, "Known hosts", t);
            ui.add_space(4.0);
            if hosts.is_empty() {
                ui.label(egui::RichText::new("No host keys saved yet.").color(t.text_dim));
            } else {
                egui::Grid::new("known-hosts")
                    .striped(true)
                    .num_columns(4)
                    .spacing([12.0, 6.0])
                    .show(ui, |ui| {
                        ui.strong("Host");
                        ui.strong("Key");
                        ui.strong("Added (UTC)");
                        ui.label("");
                        ui.end_row();
                        for h in hosts {
                            let host = if h.host.contains(':') {
                                format!("[{}]:{}", h.host, h.port)
                            } else {
                                format!("{}:{}", h.host, h.port)
                            };
                            ui.monospace(host);
                            let fp: String = h.fingerprint.chars().take(24).collect();
                            ui.monospace(fp)
                                .on_hover_text(format!("{}\n{}", h.algorithm, h.fingerprint));
                            ui.label(h.added.replace('T', " ").trim_end_matches('Z').to_string());
                            if kit::icon_button(
                                ui,
                                icons::TRASH,
                                "Forget this key; the next connection asks the host again",
                                false,
                                t,
                            )
                            .clicked()
                            {
                                out.push(Action::RemoveHost(h.host.clone(), h.port));
                            }
                            ui.end_row();
                        }
                    });
            }
        }
        Section::Logging => {
            kit::toggle_row(
                ui,
                &mut s.log.enabled,
                "Log every session to a file",
                Some("Each session can override this in its settings (Always / Never)."),
                t,
            );
            ui.add_space(6.0);
            row(ui, "Folder", |ui| {
                let mut folder = s.log.folder.clone().unwrap_or_default();
                let hint = s.log.folder_path().to_string_lossy().into_owned();
                if ui
                    .add_sized(
                        [230.0, 26.0],
                        egui::TextEdit::singleline(&mut folder).hint_text(hint),
                    )
                    .changed()
                {
                    s.log.folder = Some(folder).filter(|f| !f.trim().is_empty());
                }
                if kit::icon_button(ui, icons::FOLDER_SIMPLE, "Browse…", false, t).clicked()
                    && let Some(d) = rfd::FileDialog::new()
                        .set_title("Folder for session logs")
                        .pick_folder()
                {
                    s.log.folder = Some(d.to_string_lossy().into_owned());
                }
                if kit::secondary_button(ui, "Open", t).clicked() {
                    out.push(Action::OpenLogFolder);
                }
            });
            row(ui, "File name", |ui| {
                ui.add_sized(
                    [300.0, 26.0],
                    egui::TextEdit::singleline(&mut s.log.template),
                );
            });
            help(ui, "{session}, {host}, {date} and {time} are replaced.", t);
            ui.add_space(6.0);
            kit::toggle_row(
                ui,
                &mut s.log.timestamps,
                "Start each line with the time (UTC)",
                None,
                t,
            );
        }
        Section::Ai => {
            help(
                ui,
                "Bring your own key: Anthropic, OpenAI, Gemini, or a local OpenAI-compatible server. Terminal text is redacted before it leaves your computer.",
                t,
            );
            ui.add_space(8.0);
            if kit::primary_button_icon(ui, icons::SPARKLE, "AI provider settings…", t).clicked()
            {
                out.push(Action::AiSettings);
            }
        }
        Section::Agent => {
            for a in crate::ui::agent::settings_section(ui, &mut s.agent, agent, show_token, t) {
                out.push(Action::Agent(a));
            }
        }
        Section::Import => {
            help(
                ui,
                "Sessions, passwords, known hosts and AI settings from the previous facterm (Electron) app.",
                t,
            );
            if kit::secondary_button_icon(ui, icons::DOWNLOAD, "Import from facterm (Electron)…", t)
                .clicked()
            {
                out.push(Action::Import);
            }
            ui.add_space(12.0);
            kit::section_header(ui, "Other clients", t);
            help(
                ui,
                "MobaXterm (.mxtsessions / MobaXterm.ini), Remmina (.remmina profiles), Royal TS / Royal TSX exports and OpenSSH (~/.ssh/config), with a preview before anything is saved.",
                t,
            );
            if kit::primary_button_icon(ui, icons::IMPORT, "Import sessions…", t).clicked() {
                out.push(Action::ImportMobaxterm);
            }
            ui.add_space(12.0);
            kit::section_header(ui, "Export", t);
            help(
                ui,
                "An encrypted copy of your sessions (and, if you choose, their passwords), protected by a passphrase. Restore it here on another computer.",
                t,
            );
            ui.horizontal(|ui| {
                if kit::secondary_button_icon(ui, icons::EXPORT, "Export encrypted backup…", t)
                    .clicked()
                {
                    out.push(Action::ExportBackup);
                }
                if kit::secondary_button_icon(ui, icons::DOWNLOAD, "Restore a backup…", t).clicked()
                {
                    out.push(Action::RestoreBackup);
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every setting this window edits today (before the sections existed).
    const EDITED: &[&str] = &[
        "theme",
        "font_size",
        "osc52_clipboard",
        "highlight",
        "highlight_scheme",
        "highlight_rules",
        "log.enabled",
        "log.folder",
        "log.template",
        "log.timestamps",
        "store",
        "known_hosts",
        "host_key_policy",
        "tint",
        "ui_scale",
        "agent",
        "import",
    ];

    #[test]
    fn every_setting_is_in_a_section() {
        for f in EDITED {
            let n = SECTION_FIELDS.iter().filter(|(name, _)| name == f).count();
            assert_eq!(n, 1, "{f} must be in exactly one section");
        }
        assert_eq!(
            SECTION_FIELDS.len(),
            EDITED.len() + 1,
            "plus the AI provider link"
        );
    }

    #[test]
    fn sections_have_icons() {
        assert_eq!(SECTIONS.len(), 8);
        for (s, icon, label) in SECTIONS {
            assert!(!label.is_empty());
            assert!(
                crate::ui::icons::ALL.iter().any(|(_, c)| c == icon),
                "{s:?}"
            );
            assert!(
                SECTION_FIELDS.iter().any(|(_, sec)| sec == s),
                "{s:?} is empty"
            );
        }
    }
}
