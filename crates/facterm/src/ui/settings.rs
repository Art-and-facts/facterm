//! Settings window: appearance, terminal safety, saved passwords, known hosts,
//! and importing from the Electron app.

use crate::settings::{FONT_MAX, FONT_MIN, Settings, ThemePref};
use crate::theme::Tokens;
use facterm_core::known_hosts::HostEntry;
use facterm_core::secrets::StoreKind;

pub enum Action {
    RemoveHost(String, u16),
    Import,
    ImportMobaxterm,
    Agent(crate::ui::agent::SettingsAction),
    OpenLogFolder,
}

#[allow(clippy::too_many_arguments)]
pub fn show(
    ctx: &egui::Context,
    open: &mut bool,
    s: &mut Settings,
    store: StoreKind,
    hosts: &[HostEntry],
    agent: &crate::ui::agent::SettingsView,
    show_token: &mut bool,
    t: &Tokens,
) -> Vec<Action> {
    let mut out = Vec::new();
    egui::Window::new("Settings")
        .open(open)
        .collapsible(false)
        .resizable(true)
        .default_width(560.0)
        .show(ctx, |ui| {
            ui.heading("Appearance");
            ui.horizontal(|ui| {
                ui.label("Theme");
                ui.selectable_value(&mut s.theme, ThemePref::System, "System");
                ui.selectable_value(&mut s.theme, ThemePref::Light, "Light");
                ui.selectable_value(&mut s.theme, ThemePref::Dark, "Dark");
            });
            ui.horizontal(|ui| {
                ui.label("Terminal font size");
                ui.add(egui::Slider::new(&mut s.font_size, FONT_MIN..=FONT_MAX).step_by(1.0).suffix(" px"));
            });
            ui.add_space(8.0);
            ui.heading("Terminal");
            ui.checkbox(&mut s.osc52_clipboard, "Let programs in the terminal set the clipboard (OSC 52)")
                .on_hover_text(
                    "Off by default: a remote host could otherwise replace what you paste next.",
                );
            ui.add_space(8.0);
            ui.heading("Highlighting");
            ui.horizontal(|ui| {
                ui.checkbox(&mut s.highlight, "Colour keywords in output");
                ui.separator();
                use facterm_core::highlight::Scheme;
                ui.selectable_value(&mut s.highlight_scheme, Scheme::Default, "General");
                ui.selectable_value(&mut s.highlight_scheme, Scheme::Network, "Network devices");
            });
            ui.label(
                egui::RichText::new("Your rules (regular expressions) are applied last and win over the built-in ones.")
                    .color(t.muted_fg)
                    .size(11.0),
            );
            let mut remove = None;
            for (i, r) in s.highlight_rules.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    ui.add_sized([90.0, 22.0], egui::TextEdit::singleline(&mut r.name).hint_text("name"));
                    ui.add_sized(
                        [220.0, 22.0],
                        egui::TextEdit::singleline(&mut r.pattern)
                            .hint_text(r"e.g. \bBGP\b")
                            .font(egui::TextStyle::Monospace),
                    );
                    let mut c = egui::Color32::from_rgb(r.color[0], r.color[1], r.color[2]);
                    if ui.color_edit_button_srgba(&mut c).changed() {
                        r.color = [c.r(), c.g(), c.b()];
                    }
                    ui.checkbox(&mut r.case_insensitive, "Aa").on_hover_text("Ignore case");
                    if ui.small_button("×").on_hover_text("Remove rule").clicked() {
                        remove = Some(i);
                    }
                });
                if let Err(e) = facterm_core::highlight::Highlighter::validate(r) {
                    ui.colored_label(t.destructive, e);
                }
            }
            if let Some(i) = remove {
                s.highlight_rules.remove(i);
            }
            if ui.button("Add rule").clicked() {
                s.highlight_rules.push(facterm_core::highlight::Rule {
                    name: String::new(),
                    pattern: String::new(),
                    color: [0xe0, 0x8a, 0x2e],
                    case_insensitive: true,
                });
            }
            ui.add_space(8.0);
            ui.heading("Session logs");
            ui.checkbox(&mut s.log.enabled, "Log every session to a file")
                .on_hover_text("Each session can override this in its settings (Always / Never).");
            ui.horizontal(|ui| {
                ui.label("Folder");
                let mut folder = s.log.folder.clone().unwrap_or_default();
                let hint = s.log.folder_path().to_string_lossy().into_owned();
                if ui
                    .add_sized([300.0, 22.0], egui::TextEdit::singleline(&mut folder).hint_text(hint))
                    .changed()
                {
                    s.log.folder = Some(folder).filter(|f| !f.trim().is_empty());
                }
                if ui.button("Browse…").clicked()
                    && let Some(d) = rfd::FileDialog::new().set_title("Folder for session logs").pick_folder()
                {
                    s.log.folder = Some(d.to_string_lossy().into_owned());
                }
                if ui.button("Open").clicked() {
                    out.push(Action::OpenLogFolder);
                }
            });
            ui.horizontal(|ui| {
                ui.label("File name");
                ui.add_sized([300.0, 22.0], egui::TextEdit::singleline(&mut s.log.template));
            });
            ui.label(
                egui::RichText::new("{session}, {host}, {date} and {time} are replaced.")
                    .color(t.muted_fg)
                    .size(11.0),
            );
            ui.checkbox(&mut s.log.timestamps, "Start each line with the time (UTC)");
            ui.add_space(8.0);
            ui.heading("Saved passwords");
            let (text, color) = match store {
                StoreKind::Keychain => ("Stored in the system keychain.", t.muted_fg),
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
            ui.add_space(8.0);
            ui.heading("Known hosts");
            if hosts.is_empty() {
                ui.label(egui::RichText::new("No host keys saved yet.").color(t.muted_fg));
            } else {
                egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                    egui::Grid::new("known-hosts").striped(true).num_columns(4).show(ui, |ui| {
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
                            ui.monospace(&h.fingerprint).on_hover_text(&h.algorithm);
                            ui.label(h.added.replace('T', " ").trim_end_matches('Z').to_string());
                            if ui
                                .button("Remove")
                                .on_hover_text("Forget this key; the next connection asks the host again")
                                .clicked()
                            {
                                out.push(Action::RemoveHost(h.host.clone(), h.port));
                            }
                            ui.end_row();
                        }
                    });
                });
            }
            ui.add_space(8.0);
            for a in crate::ui::agent::settings_section(ui, &mut s.agent, agent, show_token, t) {
                out.push(Action::Agent(a));
            }
            ui.add_space(8.0);
            ui.heading("Import");
            if ui
                .button("Import from facterm (Electron)…")
                .on_hover_text("Sessions, passwords, known hosts and AI settings from the previous app")
                .clicked()
            {
                out.push(Action::Import);
            }
            if ui
                .button("Import MobaXterm sessions…")
                .on_hover_text("SSH, Telnet and serial sessions with their folders from a .mxtsessions or MobaXterm.ini file. Passwords are not imported.")
                .clicked()
            {
                out.push(Action::ImportMobaxterm);
            }
        });
    out
}
