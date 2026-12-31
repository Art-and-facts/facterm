//! The status bar: the focused session on the left, the window's state on the
//! right, quiet text on the ground. What can be acted on is a button.

use crate::session::PaneStatus;
use crate::shortcuts::AppCommand;
use crate::theme::Tokens;
use egui::{Align2, Color32, FontId, Rect, Sense, vec2};
use facterm_core::profile::{SessionKind, SessionProfile};

pub const HEIGHT: f32 = 26.0;

pub struct Info<'a> {
    pub pane: Option<(&'a SessionProfile, PaneStatus)>,
    pub transfers: usize,
    pub size: Option<(u16, u16)>,
    pub font: f32,
    pub tabs: usize,
    pub tftp_port: Option<u16>,
    /// Live panes receiving MultiExec input, while it is on.
    pub multiexec: Option<usize>,
    /// Agent connector running: (connected agents unknown) pending requests.
    pub agents: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusAction {
    AgentQueue,
    AgentActivity,
    DisconnectAgents,
    Command(AppCommand),
}

/// `[user@]host:port` for SSH, `localhost` for local shells.
pub fn endpoint(p: &SessionProfile) -> String {
    match &p.kind {
        SessionKind::Local { .. } => "localhost".into(),
        SessionKind::Ssh(s) => {
            let host = if s.host.contains(':') {
                format!("[{}]", s.host)
            } else {
                s.host.clone()
            };
            if s.username.is_empty() {
                format!("{host}:{}", s.port)
            } else {
                format!("{}@{host}:{}", s.username, s.port)
            }
        }
        SessionKind::Telnet(t) => {
            if t.host.contains(':') {
                format!("[{}]:{}", t.host, t.port)
            } else {
                format!("{}:{}", t.host, t.port)
            }
        }
        SessionKind::Serial(s) => format!(
            "{} {}",
            s.port.as_deref().unwrap_or("(port chosen when connecting)"),
            s.summary()
        ),
        SessionKind::Sim { host, .. } => host.clone(),
        SessionKind::Rdp(r) => {
            let user = match (r.domain.is_empty(), r.username.is_empty()) {
                (_, true) => String::new(),
                (true, false) => format!("{}@", r.username),
                (false, false) => format!("{}\\{}@", r.domain, r.username),
            };
            format!("{user}{}:{}", r.host, r.port)
        }
        SessionKind::Vnc(v) => format!("{}:{}", v.host, v.port),
        SessionKind::Web(w) => w.url.clone(),
        SessionKind::Unsupported { host, port, .. } => format!("{host}:{port}"),
    }
}

pub fn kind_label(p: &SessionProfile) -> &'static str {
    match p.kind {
        SessionKind::Local { .. } => "Local shell",
        SessionKind::Ssh(_) => "SSH",
        SessionKind::Telnet(_) => "Telnet, not encrypted",
        SessionKind::Serial(_) => "Serial",
        SessionKind::Sim { .. } => "Simulated, no network",
        SessionKind::Rdp(_) => "RDP, remote desktop",
        SessionKind::Vnc(_) => "VNC, remote desktop",
        SessionKind::Web(_) => "Web, opens in the browser",
        SessionKind::Unsupported { .. } => "not supported by facterm",
    }
}

pub fn status_word(s: &PaneStatus) -> &'static str {
    match s {
        PaneStatus::Idle => "Not connected",
        PaneStatus::Connecting => "Connecting",
        PaneStatus::Connected => "Connected",
        PaneStatus::Closed => "Closed",
        PaneStatus::Error(_) => "Failed",
    }
}

pub fn show(ui: &mut egui::Ui, info: &Info, t: &Tokens) -> Option<StatusAction> {
    use crate::ui::{icons, kit};
    let mut action = None;
    let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), HEIGHT), Sense::hover());
    let font = FontId::proportional(kit::META);
    let y = bar.center().y;

    // Right side, from the edge inwards. Each item: optional icon, then text.
    let mut rx = bar.right() - 8.0;
    let mut right = |ui: &egui::Ui,
                     icon: Option<char>,
                     text: String,
                     color: Color32,
                     click: Option<(StatusAction, &str)>| {
        let galley = ui
            .painter()
            .layout_no_wrap(text.clone(), font.clone(), color);
        let icon_w = if icon.is_some() { 18.0 } else { 0.0 };
        let r = Rect::from_min_max(
            egui::pos2(rx - galley.size().x - icon_w - 12.0, y - 10.0),
            egui::pos2(rx, y + 10.0),
        );
        if let Some((what, tip)) = click {
            let resp = ui.interact(r, ui.scope_id().with(("status", tip)), Sense::click());
            kit::name(&resp, &text);
            if resp.hovered() {
                ui.painter().rect_filled(r, 5.0, t.selected());
            }
            if resp.on_hover_text(tip).clicked() {
                action = Some(what);
            }
        }
        if let Some(i) = icon {
            icons::paint(ui.painter(), egui::pos2(r.left() + 12.0, y), i, 13.0, color);
        }
        ui.painter().galley(
            egui::pos2(r.left() + 6.0 + icon_w, y - galley.size().y / 2.0),
            galley,
            color,
        );
        rx = r.left() - 2.0;
    };
    right(
        ui,
        None,
        format!("{} tab{}", info.tabs, if info.tabs == 1 { "" } else { "s" }),
        t.text_dim,
        Some((
            StatusAction::Command(AppCommand::ToggleOverview),
            "Show all tabs",
        )),
    );
    right(
        ui,
        None,
        format!("{} px", info.font as u32),
        t.text_dim,
        Some((
            StatusAction::Command(AppCommand::FontReset),
            "Terminal font size. Click to reset it.",
        )),
    );
    if let Some((c, r)) = info.size {
        right(ui, None, format!("{c} × {r}"), t.text_dim, None);
    }
    if let Some(pending) = info.agents {
        right(
            ui,
            Some(icons::X),
            "Disconnect agents".to_string(),
            t.danger,
            Some((
                StatusAction::DisconnectAgents,
                "Stop the agent connector and deny waiting requests",
            )),
        );
        if pending > 0 {
            right(
                ui,
                Some(icons::ROBOT),
                format!(
                    "{pending} agent request{}",
                    if pending == 1 { "" } else { "s" }
                ),
                t.warning,
                Some((StatusAction::AgentQueue, "Answer the waiting requests")),
            );
        } else {
            right(
                ui,
                Some(icons::ROBOT),
                "Agents on".to_string(),
                t.success,
                Some((StatusAction::AgentActivity, "Agent activity")),
            );
        }
    }
    if let Some(n) = info.multiexec {
        right(
            ui,
            Some(icons::BROADCAST),
            format!("MultiExec to {n} pane{}", if n == 1 { "" } else { "s" }),
            t.multiexec,
            Some((
                StatusAction::Command(AppCommand::ToggleMultiExec),
                "Typing goes to all of them. Click to turn MultiExec off.",
            )),
        );
    }
    if let Some(port) = info.tftp_port {
        right(
            ui,
            Some(icons::ARROWS_DOWN_UP),
            format!("TFTP on port {port}"),
            t.success,
            Some((
                StatusAction::Command(AppCommand::ToggleTftp),
                "The TFTP server is running",
            )),
        );
    }
    if info.transfers > 0 {
        right(
            ui,
            Some(icons::DOWNLOAD),
            format!(
                "{} transfer{}",
                info.transfers,
                if info.transfers == 1 { "" } else { "s" }
            ),
            t.accent,
            None,
        );
    }

    // Left side, in the room that is left.
    let mut x = bar.left() + 12.0;
    if let Some((_, status)) = &info.pane {
        kit::status_dot(ui.painter(), egui::pos2(x + 3.0, y), Some(status), t);
        x += 13.0;
    }
    let mut put = |text: &str, color: Color32| {
        let room = rx - x - 12.0;
        if room < 24.0 {
            return;
        }
        let text = crate::ui::sidebar::elide(ui, text, &font, room);
        let r = ui.painter().text(
            egui::pos2(x, y),
            Align2::LEFT_CENTER,
            text,
            font.clone(),
            color,
        );
        x = r.right() + 12.0;
    };
    match &info.pane {
        Some((profile, status)) => {
            let word = status_word(status);
            match status {
                // First: an error is what the user needs to read.
                PaneStatus::Error(e) => {
                    let first = e.lines().next().unwrap_or(e);
                    put(&format!("{word}: {first}"), t.danger);
                }
                _ => put(word, t.text),
            }
            put(&endpoint(profile), t.text_dim);
            put(kind_label(profile), t.text_dim);
        }
        None => put("No session", t.text_dim),
    }
    action
}

#[cfg(test)]
mod tests {
    use super::*;
    use facterm_core::profile::SshProfile;

    fn ssh(user: &str, host: &str) -> SessionProfile {
        SessionProfile {
            id: "x".into(),
            name: "x".into(),
            folder: String::new(),
            color: None,
            kind: SessionKind::Ssh(SshProfile {
                host: host.into(),
                username: user.into(),
                port: 2222,
                ..SshProfile::default()
            }),
            ..Default::default()
        }
    }

    #[test]
    fn endpoints() {
        assert_eq!(endpoint(&ssh("admin", "10.0.0.1")), "admin@10.0.0.1:2222");
        assert_eq!(endpoint(&ssh("", "h")), "h:2222");
        assert_eq!(endpoint(&ssh("u", "::1")), "u@[::1]:2222");
        assert_eq!(endpoint(&SessionProfile::local_default()), "localhost");
    }
}
