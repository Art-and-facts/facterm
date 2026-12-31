//! Tunnel manager: the port forwards of every live SSH tab, plus background
//! tunnel connections started from saved sessions.

use crate::headless::Link;
use crate::theme::Tokens;
use crate::ui::{icons, kit, tool_parts as parts};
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
        ui.vertical(|ui| {
            ui.set_width((ui.available_width() - 64.0).max(120.0));
            ui.spacing_mut().interact_size.y = 0.0;
            ui.spacing_mut().item_spacing.y = 3.0;
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                parts::dot(ui, state_color(&r.state, t));
                ui.label(parts::mono(r.forward.spec()).size(kit::BODY));
                if !r.forward.label.is_empty() {
                    ui.add(egui::Label::new(parts::meta(&r.forward.label, t)).truncate());
                }
            });
            ui.horizontal(|ui| {
                ui.add_space(16.0);
                let text = format!(
                    "{} · {} open, {} total · ↓ {} ↑ {}",
                    sentence(&r.state.label()),
                    r.active,
                    r.total,
                    bytes(r.bytes_in),
                    bytes(r.bytes_out)
                );
                ui.add(egui::Label::new(parts::meta(text, t)).wrap());
            });
            if let Some(e) = &r.last_error {
                parts::notice(ui, icons::WARNING, t.warning, e);
            }
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            if kit::icon_button(ui, icons::TRASH, "Remove", false, t).clicked() {
                tunnels.0.forget(r.id);
            }
            if r.state.is_active() {
                if kit::icon_button(ui, icons::STOP, "Stop", false, t).clicked() {
                    tunnels.0.stop(r.id);
                }
            } else if kit::icon_button(ui, icons::PLAY, "Start again", false, t).clicked() {
                tunnels.0.restart(r.id);
            }
        });
    });
}

/// `text` with a capital first letter.
fn sentence(text: &str) -> String {
    let mut c = text.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

fn draft_ui(ui: &mut egui::Ui, d: &mut PortForward, t: &Tokens) -> bool {
    let mut add = false;
    ui.horizontal(|ui| {
        kit::segmented(
            ui,
            &mut d.kind,
            &[
                (ForwardKind::Local, None, "Local"),
                (ForwardKind::Remote, None, "Remote"),
                (ForwardKind::Dynamic, None, "SOCKS"),
            ],
            t,
        );
        let port = ui.add(egui::DragValue::new(&mut d.bind_port).range(0..=65535));
        parts::named(port, "Listening port").on_hover_text("Listening port");
        if d.kind != ForwardKind::Dynamic {
            ui.label(egui::RichText::new("→").color(t.text_dim));
            let width = (ui.available_width() - 136.0).clamp(80.0, 220.0);
            let edit = egui::TextEdit::singleline(&mut d.dest_host).hint_text("host");
            parts::named(parts::field(ui, edit, width, t), "Destination host");
            let port = ui.add(egui::DragValue::new(&mut d.dest_port).range(0..=65535));
            parts::named(port, "Destination port").on_hover_text("Destination port");
        }
        let missing = d.validate();
        let r = ui
            .add_enabled_ui(missing.is_empty(), |ui| kit::secondary_button(ui, "Add", t))
            .inner
            .on_disabled_hover_text(missing.join("\n"));
        add = r.clicked();
    });
    add
}

fn group_ui(ui: &mut egui::Ui, st: &mut TunnelsUi, g: &Group, out: &mut Vec<Action>, t: &Tokens) {
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(&g.title).font(kit::medium(kit::BODY)));
        ui.label(parts::meta(&g.subtitle, t));
        if let Some(l) = &g.link {
            let (color, words) = match l {
                // The reason is on its own line below.
                Link::Failed(_) => (t.danger, "Failed".into()),
                Link::Connecting => (t.warning, sentence(&l.label())),
                Link::Ready(c) if c.is_closed() => (t.text_dim, sentence(&l.label())),
                Link::Ready(_) => (t.success, sentence(&l.label())),
            };
            parts::status(ui, color, &words, t);
        }
        if let Some(id) = &g.background {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                if kit::icon_button(ui, icons::X, "Disconnect", false, t).clicked() {
                    out.push(Action::Disconnect(id.clone()));
                }
                if kit::icon_button(ui, icons::REFRESH, "Reconnect", false, t).clicked() {
                    out.push(Action::Connect(id.clone()));
                }
            });
        }
    });
    if let Some(Link::Failed(e)) = &g.link {
        parts::error(ui, e, t);
    }
    if let Some(tn) = &g.tunnels {
        let rows = tn.0.rows();
        for r in &rows {
            kit::card_line(ui, t);
            ui.push_id(r.id, |ui| row_ui(ui, r, tn, t));
        }
        kit::card_line(ui, t);
        if rows.is_empty() {
            parts::help(ui, "No forward yet. Add the first one here.", t);
        }
        let d = st.drafts.entry(g.key.clone()).or_default();
        if draft_ui(ui, d, t) {
            tn.0.start(std::mem::take(d));
        }
        if let Some(pid) = g
            .key
            .strip_prefix("pane:")
            .and_then(|k| k.split_once('/').map(|x| x.1))
            && !rows.is_empty()
            && kit::secondary_button_icon(
                ui,
                icons::FLOPPY,
                "Save these forwards in the session",
                t,
            )
            .on_hover_text("They will start each time the session connects.")
            .clicked()
        {
            out.push(Action::SaveToProfile(
                pid.to_string(),
                rows.iter().map(|r| r.forward.clone()).collect(),
            ));
        }
    }
    ui.add_space(4.0);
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
    parts::window(ctx, "Tunnels", open, [640.0, 480.0])
        .min_width(540.0)
        .show(ctx, |ui| {
            kit::section_header(ui, "Start in the background", t);
            kit::card(ui, t, |ui| {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let shown = st
                        .pick
                        .as_ref()
                        .and_then(|id| ssh_sessions.iter().find(|p| &p.id == id))
                        .map_or("Choose an SSH session", |p| p.name.as_str());
                    let combo = egui::ComboBox::from_id_salt("tunnel-session")
                        .width((ui.available_width() - 120.0).max(160.0))
                        .truncate()
                        .selected_text(shown)
                        .show_ui(ui, |ui| {
                            if ssh_sessions.is_empty() {
                                parts::help(ui, "No SSH session is saved yet.", t);
                            }
                            for p in ssh_sessions {
                                let n = p.ssh().map_or(0, |s| s.forwards.len());
                                ui.selectable_value(
                                    &mut st.pick,
                                    Some(p.id.clone()),
                                    format!("{} · {}", p.name, parts::plural(n, "forward")),
                                );
                            }
                        });
                    parts::named(combo.response, "SSH session");
                    let go = ui
                        .add_enabled_ui(st.pick.is_some(), |ui| {
                            kit::primary_button_icon(ui, icons::PLUG, "Connect", t)
                        })
                        .inner
                        .on_disabled_hover_text("Choose a session first");
                    if go.clicked()
                        && let Some(id) = st.pick.clone()
                    {
                        out.push(Action::Connect(id));
                    }
                });
                parts::help(
                    ui,
                    "Opens the session without a terminal and starts its saved forwards. Tabs keep their own tunnels.",
                    t,
                );
                ui.add_space(4.0);
            });
            ui.add_space(8.0);
            kit::section_header(ui, "Tunnels", t);
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if groups.is_empty() {
                        parts::empty(
                            ui,
                            icons::ARROWS_LR,
                            "No tunnel is running. Connect a session above, or open an SSH tab and add forwards to it here.",
                            t,
                            |_| {},
                        );
                    }
                    for g in groups {
                        ui.push_id(&g.key, |ui| {
                            kit::card(ui, t, |ui| group_ui(ui, st, g, &mut out, t));
                        });
                        ui.add_space(8.0);
                    }
                });
        });
    out
}
