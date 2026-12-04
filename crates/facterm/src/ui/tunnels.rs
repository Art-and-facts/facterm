//! Tunnel manager: the port forwards of every live SSH tab, plus background
//! tunnel connections started from saved sessions.

use crate::headless::Link;
use crate::theme::Tokens;
use crate::ui::{icons, kit};
use facterm_core::profile::{ForwardKind, PortForward, SessionProfile};
use facterm_core::tunnel::{TunnelRow, TunnelState, Tunnels, bytes};

#[derive(Default)]
pub struct TunnelsUi {
    /// Draft forward per group key.
    drafts: std::collections::HashMap<String, PortForward>,
    /// Saved session picked for a new background connection.
    pick: Option<String>,
}

/// One group of forwards: a live tab or a background connection.
pub struct Group {
    pub key: String,
    pub title: String,
    pub subtitle: String,
    /// `Some` for background connections (profile id), for the buttons.
    pub background: Option<String>,
    pub link: Option<Link>,
    pub tunnels: Option<Tunnels>,
}

pub enum Action {
    Connect(String),
    Disconnect(String),
    /// Save the session's forwards (from a live group) into its profile.
    SaveToProfile(String, Vec<PortForward>),
}

fn state_color(s: &TunnelState, t: &Tokens) -> egui::Color32 {
    match s {
        TunnelState::Listening(_) => t.success,
        TunnelState::Starting => t.warning,
        TunnelState::Failed(_) => t.danger,
        TunnelState::Stopped => t.text_dim,
    }
}

fn row_ui(ui: &mut egui::Ui, r: &TunnelRow, tunnels: &Tunnels, t: &Tokens) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
        ui.painter()
            .circle_filled(rect.center(), 4.0, state_color(&r.state, t));
        ui.label(egui::RichText::new(r.forward.spec()).monospace());
        if !r.forward.label.is_empty() {
            ui.label(egui::RichText::new(&r.forward.label).color(t.text_dim));
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if kit::icon_button_sized(ui, icons::TRASH, "Remove", false, true, 24.0, t).clicked() {
                tunnels.0.forget(r.id);
            }
            if r.state.is_active() {
                if kit::icon_button_sized(ui, icons::STOP, "Stop", false, true, 24.0, t).clicked() {
                    tunnels.0.stop(r.id);
                }
            } else if kit::icon_button_sized(ui, icons::PLAY, "Start again", false, true, 24.0, t)
                .clicked()
            {
                tunnels.0.restart(r.id);
            }
        });
    });
    ui.horizontal(|ui| {
        ui.add_space(18.0);
        ui.label(
            egui::RichText::new(format!(
                "{} · {} open, {} total · ↓ {} ↑ {}",
                r.state.label(),
                r.active,
                r.total,
                bytes(r.bytes_in),
                bytes(r.bytes_out)
            ))
            .size(11.0)
            .color(t.text_dim),
        );
    });
    if let Some(e) = &r.last_error {
        ui.horizontal(|ui| {
            ui.add_space(18.0);
            ui.label(egui::RichText::new(e).size(11.0).color(t.warning));
        });
    }
}

fn draft_ui(ui: &mut egui::Ui, d: &mut PortForward) -> bool {
    let mut add = false;
    ui.horizontal(|ui| {
        egui::ComboBox::from_id_salt("kind")
            .width(84.0)
            .selected_text(match d.kind {
                ForwardKind::Local => "Local",
                ForwardKind::Remote => "Remote",
                ForwardKind::Dynamic => "SOCKS",
            })
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut d.kind, ForwardKind::Local, "Local");
                ui.selectable_value(&mut d.kind, ForwardKind::Remote, "Remote");
                ui.selectable_value(&mut d.kind, ForwardKind::Dynamic, "SOCKS");
            });
        ui.add(egui::DragValue::new(&mut d.bind_port).range(0..=65535))
            .on_hover_text("Listening port");
        if d.kind != ForwardKind::Dynamic {
            ui.label("→");
            ui.add_sized(
                [120.0, 22.0],
                egui::TextEdit::singleline(&mut d.dest_host).hint_text("host"),
            );
            ui.add(egui::DragValue::new(&mut d.dest_port).range(0..=65535));
        }
        let ok = d.validate().is_empty();
        if ui.add_enabled(ok, egui::Button::new("Add")).clicked() {
            add = true;
        }
    });
    add
}

pub fn show(
    ctx: &egui::Context,
    open: &mut bool,
    st: &mut TunnelsUi,
    groups: &[Group],
    ssh_sessions: &[&SessionProfile],
    t: &Tokens,
) -> Vec<Action> {
    let mut out = Vec::new();
    egui::Window::new("Tunnels")
        .open(open)
        .collapsible(false)
        .default_width(640.0)
        .default_height(480.0)
        .show(ctx, |ui| {
            kit::section_header(ui, "Start tunnels in the background", t);
            ui.horizontal(|ui| {
                let shown = st
                    .pick
                    .as_ref()
                    .and_then(|id| ssh_sessions.iter().find(|p| &p.id == id))
                    .map(|p| p.name.clone())
                    .unwrap_or_else(|| "Choose an SSH session…".into());
                egui::ComboBox::from_id_salt("tunnel-session")
                    .width(280.0)
                    .selected_text(shown)
                    .show_ui(ui, |ui| {
                        for p in ssh_sessions {
                            let n = p.ssh().map_or(0, |s| s.forwards.len());
                            ui.selectable_value(
                                &mut st.pick,
                                Some(p.id.clone()),
                                format!("{}  ({n} forward(s))", p.name),
                            );
                        }
                    });
                if let Some(id) = st.pick.clone()
                    && kit::primary_button_icon(ui, icons::PLUG, "Connect", t).clicked()
                {
                    out.push(Action::Connect(id));
                }
            });
            ui.label(
                egui::RichText::new(
                    "Opens the session without a terminal and starts its saved forwards. Tabs keep their own tunnels below.",
                )
                .size(11.0)
                .color(t.text_dim),
            );
            ui.add_space(8.0);
            egui::ScrollArea::vertical().show(ui, |ui| {
                if groups.is_empty() {
                    ui.label(
                        egui::RichText::new(
                            "No tunnels. Add port forwards to an SSH session (Edit → Port forwarding), connect it, or start one here.",
                        )
                        .color(t.text_dim),
                    );
                }
                for g in groups {
                    ui.push_id(&g.key, |ui| {
                        egui::Frame::new()
                            .fill(t.card)
                            .stroke(egui::Stroke::new(1.0, t.border))
                            .corner_radius(crate::theme::RADIUS_M)
                            .inner_margin(egui::Margin::same(10))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    ui.label(egui::RichText::new(&g.title).strong());
                                    ui.label(egui::RichText::new(&g.subtitle).color(t.text_dim));
                                    if let Some(l) = &g.link {
                                        let c = match l {
                                            Link::Ready(_) => t.success,
                                            Link::Connecting => t.warning,
                                            Link::Failed(_) => t.danger,
                                        };
                                        kit::chip(ui, &l.label(), c);
                                    }
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if let Some(id) = &g.background {
                                                if kit::icon_button(ui, icons::X, "Disconnect", false, t)
                                                    .clicked()
                                                {
                                                    out.push(Action::Disconnect(id.clone()));
                                                }
                                                if kit::icon_button(ui, icons::REFRESH, "Reconnect", false, t)
                                                    .clicked()
                                                {
                                                    out.push(Action::Connect(id.clone()));
                                                }
                                            }
                                        },
                                    );
                                });
                                if let Some(Link::Failed(e)) = &g.link {
                                    ui.colored_label(t.danger, e);
                                }
                                if let Some(tn) = &g.tunnels {
                                    let rows = tn.0.rows();
                                    for r in &rows {
                                        row_ui(ui, r, tn, t);
                                    }
                                    let d = st.drafts.entry(g.key.clone()).or_default();
                                    if draft_ui(ui, d) {
                                        tn.0.start(std::mem::take(d));
                                    }
                                    if let Some(pid) = g.key.strip_prefix("pane:").and_then(|k| k.split_once('/').map(|x| x.1))
                                        && !rows.is_empty()
                                        && ui
                                            .small_button("Save these forwards in the session")
                                            .on_hover_text("They will start each time the session connects.")
                                            .clicked()
                                    {
                                        out.push(Action::SaveToProfile(
                                            pid.to_string(),
                                            rows.iter().map(|r| r.forward.clone()).collect(),
                                        ));
                                    }
                                }
                            });
                        ui.add_space(6.0);
                    });
                }
            });
        });
    out
}
