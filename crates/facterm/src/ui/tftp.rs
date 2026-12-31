//! TFTP server window: folder, address, port, uploads switch, start/stop, log.

use crate::settings::{TftpPrefs, low_port_hint};
use crate::theme::Tokens;
use crate::ui::{icons, kit, tool_parts as parts};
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

/// One transfer: direction, file, peer, and how it went.
fn transfer(ui: &mut egui::Ui, e: &TftpEvent, t: &Tokens) {
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), parts::ROW),
        egui::Sense::hover(),
    );
    let [dir, file, peer, state] = parts::columns(rect, [16.0, 0.0, 112.0, 148.0]);
    let (icon, tip) = if e.write {
        (icons::UPLOAD, "Upload from the device")
    } else {
        (icons::DOWNLOAD, "Download to the device")
    };
    parts::cell(ui, dir, icons::rich(icon, 14.0).color(t.text_dim), false).on_hover_text(tip);
    parts::cell(ui, file, parts::mono(&e.file), false);
    parts::cell(
        ui,
        peer,
        parts::mono(e.peer.ip().to_string()).color(t.text_dim),
        false,
    );
    match &e.state {
        TftpState::Done => {
            let mut ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(state)
                    .layout(egui::Layout::right_to_left(egui::Align::Center)),
            );
            ui.label(icons::rich(icons::CHECK_CIRCLE, 14.0).color(t.success));
            ui.label(parts::meta(format!("Done · {}", format_size(e.bytes)), t));
        }
        TftpState::Error(m) => {
            let mut ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(state)
                    .layout(egui::Layout::right_to_left(egui::Align::Center)),
            );
            ui.label(icons::rich(icons::WARNING_CIRCLE, 14.0).color(t.danger));
            ui.label(parts::meta("Failed", t)).on_hover_text(m);
        }
        TftpState::Active => match e.total.filter(|n| *n > 0) {
            Some(total) => {
                let done = (e.bytes as f32 / total as f32).clamp(0.0, 1.0);
                let [bar, pct] = parts::columns(state, [0.0, 36.0]);
                let bar = egui::Rect::from_center_size(bar.center(), egui::vec2(bar.width(), 4.0));
                ui.painter().rect_filled(bar, 2.0, t.hover);
                let filled = egui::vec2(bar.width() * done, bar.height());
                ui.painter()
                    .rect_filled(egui::Rect::from_min_size(bar.min, filled), 2.0, t.accent);
                parts::cell(
                    ui,
                    pct,
                    parts::meta(format!("{:.0} %", done * 100.0), t),
                    true,
                );
            }
            None => {
                parts::cell(ui, state, parts::meta(format_size(e.bytes), t), true);
            }
        },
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
    parts::window(ctx, "TFTP server", open, [560.0, 300.0])
        .resizable(false)
        .show(ctx, |ui| {
            ui.set_width(560.0_f32.min(ctx.content_rect().width() - 56.0));
            let editable = v.running.is_none();
            kit::card(ui, t, |ui| {
                ui.add_space(4.0);
                ui.add_enabled_ui(editable, |ui| {
                    parts::form_row(ui, "Folder", |ui| {
                        let mut root = p.root.clone().unwrap_or_default();
                        let width = ui.available_width() - 36.0;
                        let edit =
                            egui::TextEdit::singleline(&mut root).hint_text("Folder to serve");
                        if parts::named(parts::field(ui, edit, width, t), "Folder").changed() {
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
                    parts::form_row(ui, "Listen on", |ui| {
                        let bind = egui::TextEdit::singleline(&mut p.bind);
                        parts::named(parts::field(ui, bind, 160.0, t), "Listen on")
                            .on_hover_text("0.0.0.0 = every network interface");
                        ui.label(egui::RichText::new("port").color(t.text_dim));
                        let mut port = p.port.to_string();
                        let edit = egui::TextEdit::singleline(&mut port);
                        if parts::named(parts::field(ui, edit, 64.0, t), "Port").changed()
                            && let Ok(n) = port.trim().parse::<u16>()
                        {
                            p.port = n;
                        }
                    });
                    kit::card_line(ui, t);
                    kit::toggle_row(
                        ui,
                        &mut p.allow_write,
                        "Allow uploads",
                        Some("Devices can write files into the folder."),
                        t,
                    );
                });
                ui.add_space(4.0);
            });
            if editable && let Some(h) = low_port_hint(&p.bind, p.port) {
                parts::notice(ui, icons::WARNING, t.warning, h);
            }
            if let Some(e) = v.error {
                parts::error(ui, e, t);
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                match v.running {
                    Some(addr) => {
                        parts::status(ui, t.success, "Running", t);
                        ui.label(parts::mono(url_hint(addr, v.lan_ip)));
                    }
                    None => {
                        let text = if p.root.is_some() {
                            "Stopped"
                        } else {
                            "Stopped. Choose a folder to start."
                        };
                        parts::status(ui, t.text_dim, text, t);
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if v.running.is_some() {
                        if kit::secondary_button_icon(ui, icons::STOP, "Stop", t).clicked() {
                            action = Some(Action::Stop);
                        }
                    } else if ui
                        .add_enabled_ui(p.root.is_some(), |ui| {
                            kit::primary_button_icon(ui, icons::PLAY, "Start", t)
                        })
                        .inner
                        .on_disabled_hover_text("Choose a folder first")
                        .clicked()
                    {
                        action = Some(Action::Start);
                    }
                });
            });
            ui.add_space(4.0);
            kit::section_header(ui, "Transfers", t);
            kit::card(ui, t, |ui| {
                if v.log.is_empty() {
                    parts::help(
                        ui,
                        "No transfer yet. Start the server, then copy a file from the device.",
                        t,
                    );
                }
                egui::ScrollArea::vertical()
                    .max_height(200.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        for (i, e) in v.log.iter().rev().enumerate() {
                            if i > 0 {
                                kit::card_line(ui, t);
                            }
                            transfer(ui, e, t);
                        }
                    });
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
