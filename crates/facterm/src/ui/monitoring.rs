//! Agentless multi-server monitoring over SSH: one read-only probe command
//! per interval, sparklines, thresholds with alerts, CSV export.

use crate::headless::Link;
use crate::theme::Tokens;
use crate::ui::{icons, kit, tool_parts as parts};
use facterm_core::monitor::{
    AlertEvent, AlertTracker, History, Metrics, Os, Sample, Thresholds, fmt_rate, parse_sample,
    probe_for,
};
use facterm_core::profile::SessionProfile;
use parking_lot::Mutex;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

type Pending = Arc<Mutex<Option<Result<(Os, Sample), String>>>>;

pub struct Server {
    pub profile_id: String,
    pub name: String,
    os: Option<Os>,
    prev: Option<Sample>,
    last: Option<Sample>,
    metrics: Option<Metrics>,
    history: History,
    tracker: AlertTracker,
    alerts: Vec<String>,
    error: Option<String>,
    /// Its SSH link is still being opened.
    connecting: bool,
    pending: Option<Pending>,
    next: Instant,
    open: bool,
}

impl Server {
    fn new(profile_id: String, name: String) -> Server {
        Server {
            profile_id,
            name,
            os: None,
            prev: None,
            last: None,
            metrics: None,
            history: History::new(720),
            tracker: AlertTracker::new(),
            alerts: Vec::new(),
            error: None,
            connecting: false,
            pending: None,
            next: Instant::now(),
            open: false,
        }
    }
}

pub struct MonitorUi {
    pub servers: Vec<Server>,
    pub interval: u64,
    pub thresholds: Thresholds,
    pick: Option<String>,
    paused: bool,
    show_limits: bool,
}

impl Default for MonitorUi {
    fn default() -> Self {
        MonitorUi {
            servers: Vec::new(),
            interval: 10,
            thresholds: Thresholds::default(),
            pick: None,
            paused: false,
            show_limits: false,
        }
    }
}

impl MonitorUi {
    /// Polls servers that are due; returns alert lines for the notice bar.
    /// `connect` opens (or reuses) the background SSH link of a profile.
    pub fn tick(
        &mut self,
        rt: &tokio::runtime::Handle,
        connect: impl Fn(&str) -> Option<Link>,
    ) -> Vec<String> {
        let mut notes = Vec::new();
        for s in &mut self.servers {
            let done = s.pending.as_ref().and_then(|p| p.lock().take());
            if let Some(r) = done {
                s.pending = None;
                match r {
                    Ok((os, sample)) => {
                        s.os = Some(os);
                        s.error = None;
                        let m = match &s.last {
                            Some(prev) => Metrics::from_pair(prev, &sample),
                            None => Metrics::single(&sample),
                        };
                        s.history.push(m.point());
                        for ev in s.tracker.update_metrics(&m, &self.thresholds) {
                            let line = match ev {
                                AlertEvent::Raised(a) => format!("{}: {}", s.name, a.message),
                                AlertEvent::Cleared {
                                    metric, subject, ..
                                } => {
                                    format!(
                                        "{}: {} {subject} back to normal",
                                        s.name,
                                        metric.label()
                                    )
                                }
                            };
                            s.alerts.push(format!(
                                "{} {line}",
                                facterm_core::known_hosts::now_rfc3339()
                            ));
                            notes.push(line);
                        }
                        if s.alerts.len() > 200 {
                            s.alerts.drain(..s.alerts.len() - 200);
                        }
                        s.metrics = Some(m);
                        s.prev = s.last.replace(sample);
                    }
                    Err(e) => s.error = Some(e),
                }
            }
            if self.paused || s.pending.is_some() || Instant::now() < s.next {
                continue;
            }
            s.next = Instant::now() + Duration::from_secs(self.interval.max(2));
            let link = connect(&s.profile_id);
            s.connecting = matches!(link, Some(Link::Connecting));
            match link {
                Some(Link::Ready(conn)) if !conn.is_closed() => {
                    let slot: Pending = Default::default();
                    s.pending = Some(slot.clone());
                    let os = s.os;
                    rt.spawn(async move {
                        let r = async {
                            let os = match os {
                                Some(o) => o,
                                None => {
                                    let o = conn
                                        .exec(
                                            facterm_core::monitor::DETECT,
                                            Duration::from_secs(10),
                                        )
                                        .await?;
                                    Os::detect(o.stdout_text().trim())
                                }
                            };
                            let uname = match os {
                                Os::Linux => "Linux",
                                Os::Darwin => "Darwin",
                                Os::FreeBsd => "FreeBSD",
                            };
                            let out = conn.exec(probe_for(uname), Duration::from_secs(20)).await?;
                            let sample = parse_sample(os, &out.stdout_text(), SystemTime::now())?;
                            Ok((os, sample))
                        }
                        .await;
                        *slot.lock() = Some(r);
                    });
                }
                Some(Link::Failed(e)) => s.error = Some(e),
                Some(Link::Connecting) => {}
                Some(Link::Ready(_)) => s.error = Some("the connection closed".into()),
                None => s.error = Some("the session was deleted".into()),
            }
        }
        notes
    }
}

/// Draws `values` (0 to `max`) as a line across `rect`.
fn plot(p: &egui::Painter, rect: egui::Rect, values: &[f64], max: f64, t: &Tokens) {
    if values.len() < 2 || max <= 0.0 {
        return;
    }
    let step = rect.width() / (values.len() - 1) as f32;
    let pts: Vec<egui::Pos2> = values
        .iter()
        .enumerate()
        .map(|(i, v)| {
            egui::pos2(
                rect.left() + step * i as f32,
                rect.bottom() - rect.height() * (v / max).clamp(0.0, 1.0) as f32,
            )
        })
        .collect();
    p.add(egui::Shape::line(pts, egui::Stroke::new(1.5, t.accent)));
}

/// A percentage over time, with hairlines at 0, 50 and 100 %.
fn chart(ui: &mut egui::Ui, name: &str, values: &[f64], width: f32, t: &Tokens) {
    ui.vertical(|ui| {
        ui.set_width(width);
        ui.horizontal(|ui| {
            ui.label(parts::meta(name, t));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(parts::mono(pct(values.last().copied())));
            });
        });
        let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 56.0), egui::Sense::hover());
        for k in [0.0, 0.5, 1.0] {
            let y = egui::lerp(rect.top()..=rect.bottom(), k);
            ui.painter().hline(
                rect.x_range(),
                y,
                egui::Stroke::new(1.0, t.border.gamma_multiply(0.6)),
            );
        }
        plot(ui.painter(), rect, values, 100.0, t);
    });
}

/// A percentage cell; past a limit it also carries a warning sign.
fn pct_cell(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    v: Option<f64>,
    limit: &facterm_core::monitor::Limit,
    t: &Tokens,
) {
    let (color, word) = match v {
        Some(x) if x >= limit.crit => (t.danger, "Critical"),
        Some(x) if x >= limit.warn => (t.warning, "High"),
        Some(_) => (t.text, ""),
        None => (t.text_dim, ""),
    };
    let r = parts::cell(ui, rect, parts::mono(pct(v)).color(color), true);
    if !word.is_empty() {
        icons::paint(
            ui.painter(),
            egui::pos2(r.rect.left() - 9.0, rect.center().y),
            icons::WARNING,
            12.0,
            color,
        );
        r.on_hover_text(word);
    }
}

fn pct(v: Option<f64>) -> String {
    v.map_or("—".into(), |x| format!("{x:.0} %"))
}

fn uptime(secs: f64) -> String {
    let secs = secs as u64;
    format!("{} d {} h", secs / 86_400, secs % 86_400 / 3_600)
}

/// The state of a server in words, and its colour.
fn state<'a>(s: &'a Server, t: &Tokens) -> (egui::Color32, &'a str) {
    match &s.error {
        _ if s.connecting => (t.warning, "Connecting…"),
        Some(e) => (t.danger, e),
        None if s.metrics.is_some() => (t.success, "Up to date"),
        None => (t.warning, "Waiting for data…"),
    }
}

// Server, CPU, its graph, memory, swap, load, disk, network, uptime, actions.
const WIDTHS: [f32; 10] = [0.0, 58.0, 64.0, 58.0, 58.0, 104.0, 58.0, 136.0, 80.0, 52.0];
/// Narrower than this the table scrolls sideways.
const TABLE_MIN: f32 = 950.0;

enum RowAction {
    Toggle,
    Export,
    Remove,
}

fn server_row(ui: &mut egui::Ui, s: &Server, th: &Thresholds, t: &Tokens) -> Option<RowAction> {
    let m = s.metrics.as_ref();
    let mut act = None;
    let r = parts::row(ui, &s.name, s.open, parts::ROW_TALL, t, |ui| {
        let [name, cpu, graph, mem, swap, load, disk, net, up, buttons] =
            parts::columns(ui.max_rect(), WIDTHS);
        let (top, bottom) = name.split_top_bottom_at_fraction(0.52);
        let caret = if s.open {
            icons::CARET_DOWN
        } else {
            icons::CARET_RIGHT
        };
        icons::paint(
            ui.painter(),
            egui::pos2(name.left() + 5.0, top.center().y + 3.0),
            caret,
            11.0,
            t.text_dim,
        );
        let indent = egui::vec2(16.0, 0.0);
        let title = egui::Rect::from_min_max(top.min + indent, top.max);
        let title = title.translate(egui::vec2(0.0, 3.0));
        parts::cell(
            ui,
            title,
            egui::RichText::new(&s.name).font(kit::medium(kit::BODY)),
            false,
        );
        let line = egui::Rect::from_min_max(bottom.min + indent, bottom.max);
        let (color, words) = state(s, t);
        let mut line_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(line.translate(egui::vec2(0.0, -3.0)))
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        parts::status(&mut line_ui, color, words, t).on_hover_text(words);
        pct_cell(ui, cpu, m.and_then(|m| m.cpu_pct), &th.cpu, t);
        let hist: Vec<f64> = s.history.iter().filter_map(|p| p.cpu).collect();
        let hist = &hist[hist.len().saturating_sub(60)..];
        let graph = graph.shrink2(egui::vec2(0.0, 11.0));
        ui.painter().hline(
            graph.x_range(),
            graph.bottom(),
            egui::Stroke::new(1.0, t.border),
        );
        plot(ui.painter(), graph, hist, 100.0, t);
        pct_cell(ui, mem, m.and_then(|m| m.mem_pct), &th.mem, t);
        pct_cell(ui, swap, m.and_then(|m| m.swap_pct), &th.swap, t);
        let l = m.and_then(|m| m.load).map_or("—".into(), |l| {
            format!("{:.2} {:.2} {:.2}", l[0], l[1], l[2])
        });
        parts::cell(ui, load, parts::mono(l), true);
        pct_cell(ui, disk, m.and_then(|m| m.max_disk_pct()), &th.disk, t);
        let (rx, tx) = m.map_or((0.0, 0.0), |m| {
            m.net
                .iter()
                .fold((0.0, 0.0), |(r, x), n| (r + n.rx_bps, x + n.tx_bps))
        });
        let rates = format!("{} / {}", fmt_rate(rx), fmt_rate(tx));
        parts::cell(ui, net, parts::mono(rates), true);
        let since = s.last.as_ref().and_then(|x| x.uptime_secs);
        parts::cell(ui, up, parts::mono(since.map_or("—".into(), uptime)), true);
        let mut ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(buttons)
                .layout(egui::Layout::right_to_left(egui::Align::Center)),
        );
        ui.spacing_mut().item_spacing.x = 2.0;
        if kit::icon_button_sized(&mut ui, icons::X, "Stop monitoring", false, true, 24.0, t)
            .clicked()
        {
            act = Some(RowAction::Remove);
        }
        if kit::icon_button_sized(
            &mut ui,
            icons::EXPORT,
            "Export history (CSV)",
            false,
            true,
            24.0,
            t,
        )
        .clicked()
        {
            act = Some(RowAction::Export);
        }
    });
    act.or(r.clicked().then_some(RowAction::Toggle))
}

fn details(ui: &mut egui::Ui, s: &Server, t: &Tokens) {
    egui::Frame::new()
        .inner_margin(egui::Margin {
            left: 24,
            right: 8,
            top: 4,
            bottom: 12,
        })
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            // The row has room for its first words only.
            if let Some(e) = &s.error {
                parts::error(ui, e, t);
            }
            if let Some(x) = &s.last {
                parts::help(
                    ui,
                    &format!("{} · {} · {} CPU", x.hostname, x.kernel, x.cpu_count),
                    t,
                );
                let cpu: Vec<f64> = s.history.iter().filter_map(|p| p.cpu).collect();
                let mem: Vec<f64> = s.history.iter().filter_map(|p| p.mem_pct).collect();
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 24.0;
                    let w = ((ui.available_width() - 24.0) / 2.0).max(120.0);
                    chart(ui, "CPU", &cpu, w, t);
                    chart(ui, "Memory", &mem, w, t);
                });
                disks(ui, x, t);
                processes(ui, x, t);
            }
            if !s.alerts.is_empty() {
                kit::section_header(ui, "Alerts", t);
                for a in s.alerts.iter().rev().take(10) {
                    parts::help(ui, a, t);
                }
            }
        });
}

fn line(ui: &mut egui::Ui) -> egui::Rect {
    let size = egui::vec2(ui.available_width(), 22.0);
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    rect.shrink2(egui::vec2(8.0, 0.0))
}

fn disks(ui: &mut egui::Ui, x: &Sample, t: &Tokens) {
    const W: [f32; 4] = [0.0, 120.0, 56.0, 170.0];
    kit::section_header(ui, "Disks", t);
    for d in &x.disks {
        let [mount, bar, used, free] = parts::columns(line(ui), W);
        parts::cell(ui, mount, parts::mono(&d.mount), false);
        let bar = egui::Rect::from_center_size(bar.center(), egui::vec2(bar.width(), 4.0));
        ui.painter().rect_filled(bar, 2.0, t.hover);
        let part = (d.pct / 100.0).clamp(0.0, 1.0) as f32;
        ui.painter().rect_filled(
            egui::Rect::from_min_size(bar.min, egui::vec2(bar.width() * part, 4.0)),
            2.0,
            t.accent,
        );
        parts::cell(ui, used, parts::mono(format!("{:.1} %", d.pct)), true);
        let text = format!(
            "{} free of {}",
            facterm_core::tunnel::bytes(d.avail),
            facterm_core::tunnel::bytes(d.total)
        );
        parts::cell(ui, free, parts::meta(text, t), true);
    }
}

fn processes(ui: &mut egui::Ui, x: &Sample, t: &Tokens) {
    const W: [f32; 5] = [64.0, 96.0, 60.0, 60.0, 0.0];
    kit::section_header(ui, "Top processes", t);
    parts::table_header(
        ui,
        W,
        [
            ("PID", true),
            ("User", false),
            ("CPU", true),
            ("Memory", true),
            ("Command", false),
        ],
        t,
    );
    for p in x.processes.iter().take(10) {
        let [pid, user, cpu, mem, cmd] = parts::columns(line(ui), W);
        let share = |v: Option<f64>| parts::mono(format!("{:.1} %", v.unwrap_or(0.0)));
        parts::cell(ui, pid, parts::mono(p.pid.to_string()), true);
        parts::cell(ui, user, parts::mono(&p.user), false);
        parts::cell(ui, cpu, share(p.cpu_pct), true);
        parts::cell(ui, mem, share(p.mem_pct), true);
        parts::cell(ui, cmd, parts::mono(&p.command), false);
    }
}

fn limits(ui: &mut egui::Ui, th: &mut Thresholds, t: &Tokens) {
    kit::card(ui, t, |ui| {
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 20.0;
            for (name, suffix, l) in [
                ("CPU", " %", &mut th.cpu),
                ("Memory", " %", &mut th.mem),
                ("Swap", " %", &mut th.swap),
                ("Disk", " %", &mut th.disk),
                ("Load per core", "", &mut th.load_per_core),
            ] {
                ui.vertical(|ui| {
                    ui.label(parts::meta(name, t));
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        for (v, level, tip) in [
                            (&mut l.warn, "warning", "Warn from here"),
                            (&mut l.crit, "critical", "Critical from here"),
                        ] {
                            let r = ui.add(egui::DragValue::new(v).speed(0.5).suffix(suffix));
                            parts::named(r, &format!("{name}, {level}")).on_hover_text(tip);
                        }
                    });
                });
            }
        });
        parts::help(
            ui,
            "First value: warning. Second value: critical. Crossing one raises an alert.",
            t,
        );
        ui.add_space(4.0);
    });
}

fn toolbar(ui: &mut egui::Ui, st: &mut MonitorUi, ssh: &[&SessionProfile], t: &Tokens) {
    ui.horizontal(|ui| {
        let shown = st
            .pick
            .as_ref()
            .and_then(|id| ssh.iter().find(|p| &p.id == id))
            .map_or("Choose a server", |p| p.name.as_str());
        let combo = egui::ComboBox::from_id_salt("mon-pick")
            .width(220.0)
            .truncate()
            .selected_text(shown)
            .show_ui(ui, |ui| {
                if ssh.is_empty() {
                    parts::help(ui, "No SSH session is saved yet.", t);
                }
                for p in ssh {
                    ui.selectable_value(&mut st.pick, Some(p.id.clone()), &p.name);
                }
            });
        parts::named(combo.response, "Server");
        let add = ui
            .add_enabled_ui(st.pick.is_some(), |ui| {
                kit::primary_button_icon(ui, icons::PLUS, "Add", t)
            })
            .inner
            .on_disabled_hover_text("Choose a server first");
        if add.clicked()
            && let Some(id) = st.pick.take()
            && !st.servers.iter().any(|s| s.profile_id == id)
            && let Some(p) = ssh.iter().find(|p| p.id == id)
        {
            st.servers.push(Server::new(id, p.name.clone()));
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if kit::icon_button(ui, icons::SLIDERS, "Alert thresholds", st.show_limits, t).clicked()
            {
                st.show_limits = !st.show_limits;
            }
            let (icon, tip) = if st.paused {
                (icons::PLAY, "Resume the readings")
            } else {
                (icons::PAUSE, "Pause the readings")
            };
            if kit::icon_button(ui, icon, tip, st.paused, t).clicked() {
                st.paused = !st.paused;
            }
            let every = egui::DragValue::new(&mut st.interval)
                .range(2..=3600)
                .suffix(" s");
            let tip = "Time between two readings";
            parts::named(ui.add(every), tip).on_hover_text(tip);
            ui.label(parts::meta(
                if st.paused {
                    "Paused · every"
                } else {
                    "Every"
                },
                t,
            ));
        });
    });
}

pub fn show(
    ctx: &egui::Context,
    open: &mut bool,
    st: &mut MonitorUi,
    ssh: &[&SessionProfile],
    t: &Tokens,
) {
    parts::window(ctx, "Monitoring", open, [1012.0, 540.0])
        .min_width(520.0)
        .show(ctx, |ui| {
            toolbar(ui, st, ssh, t);
            if st.show_limits {
                limits(ui, &mut st.thresholds, t);
            }
            parts::help(
                ui,
                "Read-only: one sh command reads /proc (or sysctl), df and ps over the session's SSH connection. Nothing is installed on the servers.",
                t,
            );
            ui.add_space(4.0);
            if st.servers.is_empty() {
                parts::empty(
                    ui,
                    icons::CHART_LINE,
                    "No server is monitored. Choose an SSH session above and add it.",
                    t,
                    |_| {},
                );
                ui.allocate_space(ui.available_size());
                return;
            }
            let mut remove = None;
            egui::ScrollArea::both()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.set_width(ui.available_width().max(TABLE_MIN));
                    kit::card(ui, t, |ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        parts::table_header(
                            ui,
                            WIDTHS,
                            [
                                ("Server", false),
                                ("CPU", true),
                                ("", false),
                                ("Memory", true),
                                ("Swap", true),
                                ("Load", true),
                                ("Disk max", true),
                                ("Net ↓ / ↑", true),
                                ("Uptime", true),
                                ("", false),
                            ],
                            t,
                        );
                        for (i, s) in st.servers.iter_mut().enumerate() {
                            kit::card_line(ui, t);
                            ui.push_id(i, |ui| {
                                match server_row(ui, s, &st.thresholds, t) {
                                    Some(RowAction::Toggle) => s.open = !s.open,
                                    Some(RowAction::Remove) => remove = Some(i),
                                    Some(RowAction::Export) => {
                                        if let Some(p) = rfd::FileDialog::new()
                                            .set_file_name(format!("{}-metrics.csv", s.name))
                                            .save_file()
                                        {
                                            let _ = std::fs::write(p, s.history.export_csv());
                                        }
                                    }
                                    None => {}
                                }
                                if s.open {
                                    details(ui, s, t);
                                }
                            });
                        }
                    });
                });
            if let Some(i) = remove {
                st.servers.remove(i);
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_being_opened_is_not_an_error() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let t = crate::theme::DARK;
        let mut m = MonitorUi::default();
        m.servers.push(Server::new("a".into(), "web01".into()));
        m.tick(rt.handle(), |_| Some(Link::Connecting));
        assert_eq!(state(&m.servers[0], &t), (t.warning, "Connecting…"));
        m.servers[0].next = Instant::now();
        m.tick(rt.handle(), |_| Some(Link::Failed("no route".into())));
        assert_eq!(state(&m.servers[0], &t), (t.danger, "no route"));
    }
}
