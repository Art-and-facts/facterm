//! The 24 px status bar (baseline §9.10).

use crate::session::PaneStatus;
use crate::theme::Tokens;
use egui::{Align2, FontFamily, FontId, Sense, vec2};
use facterm_core::profile::{SessionKind, SessionProfile};

pub const HEIGHT: f32 = 24.0;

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

pub enum StatusAction {
    AgentQueue,
    AgentActivity,
    DisconnectAgents,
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
        SessionKind::Local { .. } => "LOCAL shell",
        SessionKind::Ssh(_) => "SSH · real connection",
        SessionKind::Telnet(_) => "TELNET · real connection",
        SessionKind::Serial(_) => "SERIAL · real connection",
        SessionKind::Sim { .. } => "SIMULATED, no network",
        SessionKind::Rdp(_) => "RDP · remote desktop",
        SessionKind::Vnc(_) => "VNC · remote desktop",
        SessionKind::Web(_) => "WEB · opens in the browser",
        SessionKind::Unsupported { .. } => "not supported by facterm",
    }
}

pub fn status_word(s: &PaneStatus) -> &'static str {
    match s {
        PaneStatus::Idle => "idle",
        PaneStatus::Connecting => "connecting",
        PaneStatus::Connected => "connected",
        PaneStatus::Closed => "closed",
        PaneStatus::Error(_) => "error",
    }
}

pub fn show(ui: &mut egui::Ui, info: &Info, t: &Tokens) -> Option<StatusAction> {
    use crate::ui::icons;
    let mut action = None;
    let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), HEIGHT), Sense::hover());
    let p = ui.painter();
    p.rect_filled(bar, 0.0, t.rail);
    p.line_segment(
        [bar.left_top(), bar.right_top()],
        egui::Stroke::new(1.0, t.border),
    );
    let font = FontId::new(11.5, FontFamily::Proportional);
    let y = bar.center().y;
    let mut x = bar.left() + 12.0;
    let put = |text: &str, color: egui::Color32, x: &mut f32| {
        let r = p.text(
            egui::pos2(*x, y),
            Align2::LEFT_CENTER,
            text,
            font.clone(),
            color,
        );
        *x = r.right() + 12.0;
    };
    match &info.pane {
        Some((profile, status)) => {
            crate::ui::kit::status_dot(p, egui::pos2(x + 3.0, y), Some(status), t);
            x += 12.0;
            put(status_word(status), t.text, &mut x);
            icons::paint(
                p,
                egui::pos2(x + 6.0, y),
                icons::for_kind(&profile.kind),
                12.0,
                t.text_dim,
            );
            x += 16.0;
            put(&endpoint(profile), t.text_dim, &mut x);
            put(kind_label(profile), t.text_dim, &mut x);
            if let PaneStatus::Error(e) = status {
                let first = e.lines().next().unwrap_or(e);
                put(first, t.danger, &mut x);
            }
        }
        None => put("No session", t.text_dim, &mut x),
    }
    // Right side, from the edge inwards. Each item: optional icon, then text.
    let mut rx = bar.right() - 12.0;
    let mut right = |icon: Option<char>, text: String, color: egui::Color32| -> egui::Rect {
        let r = p.text(
            egui::pos2(rx, y),
            Align2::RIGHT_CENTER,
            text,
            font.clone(),
            color,
        );
        let mut left = r.left();
        if let Some(i) = icon {
            icons::paint(p, egui::pos2(left - 9.0, y), i, 12.0, color);
            left -= 18.0;
        }
        rx = left - 14.0;
        egui::Rect::from_min_max(egui::pos2(left, r.top()), r.max)
    };
    right(
        None,
        format!("{} tab{}", info.tabs, if info.tabs == 1 { "" } else { "s" }),
        t.text_dim,
    );
    right(None, format!("{}px", info.font as u32), t.text_dim);
    if let Some((c, r)) = info.size {
        right(None, format!("{c}×{r}"), t.text_dim);
    }
    let mut hits: Vec<(egui::Rect, StatusAction, &str)> = Vec::new();
    if let Some(pending) = info.agents {
        let r = right(Some(icons::X), "Disconnect agents".to_string(), t.danger);
        hits.push((
            r,
            StatusAction::DisconnectAgents,
            "Stop the agent connector and deny waiting requests",
        ));
        let (text, color) = if pending > 0 {
            (
                format!(
                    "{pending} agent request{}",
                    if pending == 1 { "" } else { "s" }
                ),
                t.warning,
            )
        } else {
            ("Agents on".to_string(), t.success)
        };
        let r = right(Some(icons::ROBOT), text, color);
        let what = if pending > 0 {
            StatusAction::AgentQueue
        } else {
            StatusAction::AgentActivity
        };
        hits.push((r, what, "Agent requests and activity"));
    }
    if let Some(n) = info.multiexec {
        right(
            Some(icons::BROADCAST),
            format!("MultiExec · {n} pane{}", if n == 1 { "" } else { "s" }),
            t.multiexec,
        );
    }
    if let Some(port) = info.tftp_port {
        right(
            Some(icons::ARROWS_DOWN_UP),
            format!("TFTP :{port}"),
            t.success,
        );
    }
    if info.transfers > 0 {
        right(
            Some(icons::DOWNLOAD),
            format!(
                "{} transfer{}",
                info.transfers,
                if info.transfers == 1 { "" } else { "s" }
            ),
            t.accent,
        );
    }
    for (r, what, tip) in hits {
        let resp = ui.interact(
            r.expand(3.0),
            ui.scope_id().with(("status-agent", tip)),
            Sense::click(),
        );
        if resp.on_hover_text(tip).clicked() {
            action = Some(what);
        }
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
