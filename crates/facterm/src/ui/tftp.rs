//! TFTP server window: folder, address, port, uploads switch, start/stop, log.

use crate::settings::{TftpPrefs, low_port_hint};
use crate::theme::Tokens;
use facterm_core::files::format_size;
use facterm_tftp::{TftpEvent, TftpState};

pub enum Action {
    Start,
    Stop,
}

pub struct View<'a> {
    pub running: Option<std::net::SocketAddr>,
    pub error: Option<&'a str>,
    pub log: &'a [TftpEvent],
    pub lan_ip: Option<std::net::IpAddr>,
}

/// The address devices should use, e.g. `tftp://192.168.1.10:6969/`.
pub fn url_hint(running: std::net::SocketAddr, lan_ip: Option<std::net::IpAddr>) -> String {
    let ip = if running.ip().is_unspecified() {
        lan_ip.unwrap_or(running.ip())
    } else {
        running.ip()
    };
    if running.port() == 69 {
        format!("tftp://{ip}/")
    } else {
        format!("tftp://{ip}:{}/", running.port())
    }
}

pub fn show(
    ctx: &egui::Context,
    open: &mut bool,
    p: &mut TftpPrefs,
    v: &View,
    t: &Tokens,
) -> Option<Action> {
    use crate::ui::{icons, kit};
    let mut action = None;
    let mut close = false;
    egui::Window::new("TFTP server")
        .open(open)
        .title_bar(false)
        .collapsible(false)
        .resizable(false)
        .default_width(580.0)
        .show(ctx, |ui| {
            ui.set_width(560.0);
            // Header: title, status pill, close.
            ui.horizontal(|ui| {
                kit::title(ui, "TFTP server");
                ui.add_space(6.0);
                let (text, color) = if v.running.is_some() {
                    ("RUNNING", t.success)
                } else {
                    ("STOPPED", t.text_dim)
                };
                kit::chip(ui, text, color);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if kit::icon_button(ui, icons::X, "Close", false, t).clicked() {
                        close = true;
                    }
                });
            });
            ui.add_space(10.0);
            let editable = v.running.is_none();
            ui.add_enabled_ui(editable, |ui| {
                ui.horizontal(|ui| {
                    kit::field_label(ui, "Folder", 100.0);
                    let mut root = p.root.clone().unwrap_or_default();
                    if ui
                        .add_sized(
                            [360.0, 28.0],
                            egui::TextEdit::singleline(&mut root).hint_text("folder to serve"),
                        )
                        .changed()
                    {
                        p.root = Some(root).filter(|r| !r.trim().is_empty());
                    }
                    if kit::icon_button(ui, icons::FOLDER_SIMPLE, "Browse…", false, t).clicked()
                        && let Some(dir) = rfd::FileDialog::new()
                            .set_title("Folder to serve over TFTP")
                            .pick_folder()
                    {
                        p.root = Some(dir.to_string_lossy().into_owned());
                    }
                });
                ui.horizontal(|ui| {
                    kit::field_label(ui, "Listen on", 100.0);
                    ui.add_sized([150.0, 28.0], egui::TextEdit::singleline(&mut p.bind))
                        .on_hover_text("0.0.0.0 = every network interface");
                    ui.label("port");
                    let mut port = p.port.to_string();
                    if ui
                        .add_sized([64.0, 28.0], egui::TextEdit::singleline(&mut port))
                        .changed()
                        && let Ok(n) = port.trim().parse::<u16>()
                    {
                        p.port = n;
                    }
                });
                kit::toggle_row(
                    ui,
                    &mut p.allow_write,
                    "Allow uploads",
                    Some("Devices can write files into the folder."),
                    t,
                );
            });
            if editable && let Some(h) = low_port_hint(p.port) {
                ui.colored_label(t.warning, h);
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| match v.running {
                Some(addr) => {
                    if kit::danger_button(ui, "Stop", t).clicked() {
                        action = Some(Action::Stop);
                    }
                    ui.add_space(6.0);
                    ui.label(
                        egui::RichText::new(url_hint(addr, v.lan_ip))
                            .monospace()
                            .color(t.success),
                    );
                }
                None => {
                    let ready = p.root.is_some();
                    let r = ui.add_enabled_ui(ready, |ui| {
                        kit::primary_button_icon(ui, icons::PLAY, "Start", t)
                    });
                    if r.inner
                        .on_disabled_hover_text("Choose a folder first")
                        .clicked()
                    {
                        action = Some(Action::Start);
                    }
                }
            });
            if let Some(e) = v.error {
                ui.colored_label(t.danger, e);
            }
            ui.add_space(12.0);
            kit::section_header(ui, "Transfers", t);
            if v.log.is_empty() {
                ui.label(egui::RichText::new("No transfers yet.").color(t.text_dim));
            }
            egui::ScrollArea::vertical()
                .max_height(240.0)
                .show(ui, |ui| {
                    for e in v.log.iter().rev() {
                        ui.horizontal(|ui| {
                            let (icon, tip) = if e.write {
                                (icons::UPLOAD, "Upload from the device")
                            } else {
                                (icons::DOWNLOAD, "Download to the device")
                            };
                            ui.label(icons::rich(icon, 14.0).color(t.text_dim))
                                .on_hover_text(tip);
                            ui.monospace(&e.file);
                            ui.label(
                                egui::RichText::new(e.peer.ip().to_string()).color(t.text_dim),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| match &e.state {
                                    TftpState::Done => {
                                        ui.label(
                                            icons::rich(icons::CHECK_CIRCLE, 13.0).color(t.success),
                                        );
                                        ui.colored_label(t.success, format_size(e.bytes));
                                    }
                                    TftpState::Error(m) => {
                                        ui.label(
                                            icons::rich(icons::WARNING_CIRCLE, 13.0)
                                                .color(t.danger),
                                        );
                                        ui.colored_label(t.danger, "failed").on_hover_text(m);
                                    }
                                    TftpState::Active => match e.total.filter(|t| *t > 0) {
                                        Some(tot) => {
                                            let frac =
                                                (e.bytes as f32 / tot as f32).clamp(0.0, 1.0);
                                            ui.add(
                                                egui::ProgressBar::new(frac)
                                                    .desired_width(120.0)
                                                    .corner_radius(crate::theme::RADIUS_S)
                                                    .show_percentage(),
                                            );
                                        }
                                        None => {
                                            ui.label(format_size(e.bytes));
                                        }
                                    },
                                },
                            );
                        });
                    }
                });
        });
    if close {
        *open = false;
    }
    action
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_uses_lan_ip_and_hides_port_69() {
        let lan: std::net::IpAddr = "192.168.1.10".parse().unwrap();
        assert_eq!(
            url_hint("0.0.0.0:69".parse().unwrap(), Some(lan)),
            "tftp://192.168.1.10/"
        );
        assert_eq!(
            url_hint("0.0.0.0:6969".parse().unwrap(), Some(lan)),
            "tftp://192.168.1.10:6969/"
        );
        assert_eq!(
            url_hint("10.0.0.5:6969".parse().unwrap(), Some(lan)),
            "tftp://10.0.0.5:6969/"
        );
    }
}
