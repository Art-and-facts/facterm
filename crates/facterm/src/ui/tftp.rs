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
    let mut action = None;
    egui::Window::new("TFTP server")
        .open(open)
        .collapsible(false)
        .resizable(true)
        .default_width(560.0)
        .show(ctx, |ui| {
            let editable = v.running.is_none();
            ui.add_enabled_ui(editable, |ui| {
                egui::Grid::new("tftp-form")
                    .num_columns(2)
                    .spacing([10.0, 6.0])
                    .show(ui, |ui| {
                        ui.label("Folder");
                        ui.horizontal(|ui| {
                            let mut root = p.root.clone().unwrap_or_default();
                            if ui
                                .add_sized(
                                    [320.0, 22.0],
                                    egui::TextEdit::singleline(&mut root)
                                        .hint_text("folder to serve"),
                                )
                                .changed()
                            {
                                p.root = Some(root).filter(|r| !r.trim().is_empty());
                            }
                            if ui.button("Browse…").clicked()
                                && let Some(dir) = rfd::FileDialog::new()
                                    .set_title("Folder to serve over TFTP")
                                    .pick_folder()
                            {
                                p.root = Some(dir.to_string_lossy().into_owned());
                            }
                        });
                        ui.end_row();
                        ui.label("Listen on");
                        ui.horizontal(|ui| {
                            ui.add_sized([140.0, 22.0], egui::TextEdit::singleline(&mut p.bind))
                                .on_hover_text("0.0.0.0 = every network interface");
                            ui.label("port");
                            let mut port = p.port.to_string();
                            if ui
                                .add_sized([60.0, 22.0], egui::TextEdit::singleline(&mut port))
                                .changed()
                                && let Ok(n) = port.trim().parse::<u16>()
                            {
                                p.port = n;
                            }
                        });
                        ui.end_row();
                        ui.label("");
                        ui.checkbox(
                            &mut p.allow_write,
                            "Allow uploads (devices can write files here)",
                        );
                        ui.end_row();
                    });
            });
            if editable && let Some(h) = low_port_hint(p.port) {
                ui.colored_label(t.warning, h);
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| match v.running {
                Some(addr) => {
                    if ui.button("Stop").clicked() {
                        action = Some(Action::Stop);
                    }
                    ui.colored_label(t.success, format!("Running · {}", url_hint(addr, v.lan_ip)));
                }
                None => {
                    let ready = p.root.is_some();
                    if ui
                        .add_enabled(ready, egui::Button::new("Start"))
                        .on_disabled_hover_text("Choose a folder first")
                        .clicked()
                    {
                        action = Some(Action::Start);
                    }
                    ui.label(egui::RichText::new("Stopped").color(t.muted_fg));
                }
            });
            if let Some(e) = v.error {
                ui.colored_label(t.destructive, e);
            }
            ui.add_space(6.0);
            ui.label(
                egui::RichText::new("TRANSFERS")
                    .size(10.5)
                    .color(t.muted_fg),
            );
            if v.log.is_empty() {
                ui.label(egui::RichText::new("No transfers yet.").color(t.muted_fg));
            }
            egui::ScrollArea::vertical()
                .max_height(240.0)
                .show(ui, |ui| {
                    for e in v.log.iter().rev() {
                        ui.horizontal(|ui| {
                            ui.label(if e.write { "↑" } else { "↓" });
                            ui.monospace(&e.file);
                            ui.label(
                                egui::RichText::new(e.peer.ip().to_string()).color(t.muted_fg),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| match &e.state {
                                    TftpState::Done => {
                                        ui.colored_label(t.success, format_size(e.bytes));
                                    }
                                    TftpState::Error(m) => {
                                        ui.colored_label(t.destructive, "failed").on_hover_text(m);
                                    }
                                    TftpState::Active => {
                                        let pct = e
                                            .total
                                            .and_then(|tot| (e.bytes * 100).checked_div(tot))
                                            .map(|p| format!("{p}%"))
                                            .unwrap_or_else(|| format_size(e.bytes));
                                        ui.label(pct);
                                    }
                                },
                            );
                        });
                    }
                });
        });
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
