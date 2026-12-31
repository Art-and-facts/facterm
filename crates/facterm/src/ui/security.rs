//! The security center: how secrets, hosts and agents are guarded, the app
//! lock, and the audit log.

use crate::theme::Tokens;
use crate::ui::{icons, kit, tool_parts as parts};
use facterm_core::known_hosts::HostKeyPolicy;
use facterm_core::secrets::StoreKind;
use facterm_core::security::AuditEntry;

/// The new lock password being typed.
#[derive(Default)]
pub struct State {
    pw: String,
    pw2: String,
    error: Option<String>,
}

pub struct View<'a> {
    pub store: StoreKind,
    pub policy: HostKeyPolicy,
    pub known_hosts: usize,
    pub agent_on: bool,
    pub osc52: bool,
    pub locked_by_password: bool,
    pub audit: &'a [AuditEntry],
    pub audit_path: &'a std::path::Path,
}

pub enum Action {
    /// A new password hash, or `None` to remove the lock.
    SetLock(Option<String>),
    LockNow,
    OpenAuditFolder,
}

fn state_row(ui: &mut egui::Ui, label: &str, good: bool, text: &str, t: &Tokens) {
    ui.horizontal(|ui| {
        kit::field_label(ui, label, 150.0);
        let color = if good { t.success } else { t.warning };
        parts::status(ui, color, text, t);
    });
}

pub fn show(
    ctx: &egui::Context,
    open: &mut bool,
    st: &mut State,
    lock_after_mins: &mut u32,
    v: &View,
    t: &Tokens,
) -> Vec<Action> {
    let mut out = Vec::new();
    parts::window(ctx, "Security center", open, [720.0, 560.0]).show(ctx, |ui| {
        kit::section_header(ui, "Status", t);
        kit::card(ui, t, |ui| {
            state_row(
                ui,
                "Saved passwords",
                v.store == StoreKind::Keychain,
                match v.store {
                    StoreKind::Keychain => "In the system keychain",
                    StoreKind::EncryptedFile => {
                        "In an encrypted file: no system keychain was found (weaker)"
                    }
                    StoreKind::Memory => "Kept only until facterm quits",
                },
                t,
            );
            kit::card_line(ui, t);
            state_row(
                ui,
                "Unknown host keys",
                v.policy != HostKeyPolicy::AcceptNew,
                v.policy.label(),
                t,
            );
            kit::card_line(ui, t);
            let hosts = format!(
                "{}; a changed key is always refused",
                parts::plural(v.known_hosts, "known host")
            );
            state_row(ui, "Known hosts", true, &hosts, t);
            kit::card_line(ui, t);
            state_row(
                ui,
                "AI agent connector",
                !v.agent_on,
                if v.agent_on {
                    "On, for this computer only, with a token and per workspace"
                } else {
                    "Off"
                },
                t,
            );
            kit::card_line(ui, t);
            state_row(
                ui,
                "Clipboard (OSC 52)",
                !v.osc52,
                if v.osc52 {
                    "Programs in a terminal can set it"
                } else {
                    "Programs in a terminal cannot set it"
                },
                t,
            );
        });

        ui.add_space(8.0);
        kit::section_header(ui, "App lock", t);
        kit::card(ui, t, |ui| {
            ui.horizontal(|ui| {
                kit::field_label(ui, "Lock password", 150.0);
                let color = if v.locked_by_password {
                    t.success
                } else {
                    t.warning
                };
                let text = if v.locked_by_password {
                    "Set"
                } else {
                    "Not set"
                };
                parts::status(ui, color, text, t);
                if v.locked_by_password {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if kit::secondary_button_icon(ui, icons::LOCK, "Lock now", t).clicked() {
                            out.push(Action::LockNow);
                        }
                        if kit::secondary_button(ui, "Remove", t).clicked() {
                            out.push(Action::SetLock(None));
                        }
                    });
                }
            });
            kit::card_line(ui, t);
            ui.horizontal(|ui| {
                kit::field_label(
                    ui,
                    if v.locked_by_password {
                        "Change it"
                    } else {
                        "New password"
                    },
                    150.0,
                );
                for (text, hint) in [(&mut st.pw, "New password"), (&mut st.pw2, "Repeat it")] {
                    let edit = egui::TextEdit::singleline(text)
                        .password(true)
                        .hint_text(hint);
                    parts::field(ui, edit, 160.0, t);
                }
                if kit::secondary_button(ui, "Set password", t).clicked() {
                    st.error = if st.pw != st.pw2 {
                        Some("The passwords differ.".into())
                    } else {
                        match facterm_core::security::hash_password(&st.pw) {
                            Ok(h) => {
                                out.push(Action::SetLock(Some(h)));
                                None
                            }
                            Err(e) => Some(e),
                        }
                    };
                    st.pw.clear();
                    st.pw2.clear();
                }
            });
            if let Some(e) = &st.error {
                parts::error(ui, e, t);
            }
            kit::card_line(ui, t);
            ui.horizontal(|ui| {
                kit::field_label(ui, "Lock when idle", 150.0);
                ui.add(
                    egui::DragValue::new(lock_after_mins)
                        .range(0..=480)
                        .custom_formatter(|n, _| match n as u32 {
                            0 => "Never".into(),
                            n => format!("After {n} min"),
                        })
                        .custom_parser(parts::leading_number),
                );
                parts::help(ui, "Sessions and tunnels keep running while locked.", t);
            });
        });

        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.label(parts::meta("Audit log", t).font(kit::semibold(kit::META)));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if kit::icon_button(ui, icons::FOLDER_SIMPLE, "Open its folder", false, t).clicked()
                {
                    out.push(Action::OpenAuditFolder);
                }
                let path = v.audit_path.display().to_string();
                ui.add(egui::Label::new(parts::meta(path, t)).truncate());
            });
        });
        if v.audit.is_empty() {
            parts::help(ui, "Nothing recorded yet.", t);
        }
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show_rows(ui, 17.0, v.audit.len(), |ui, range| {
                for e in &v.audit[range] {
                    let line = format!("{}  {:<10}  {}", e.at, e.kind, e.message);
                    ui.add(egui::Label::new(parts::mono(line)).truncate());
                }
            });
    });
    out
}
