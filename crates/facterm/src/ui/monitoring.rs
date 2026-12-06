//! Agentless multi-server monitoring over SSH: one read-only probe command
//! per interval, sparklines, thresholds with alerts, CSV export.

use crate::headless::Link;
use crate::theme::Tokens;
use crate::ui::{icons, kit};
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
    pending: Option<Pending>,
    next: Instant,
    open: bool,
}

pub struct MonitorUi {
    pub servers: Vec<Server>,
    pub interval: u64,
    pub thresholds: Thresholds,
    pick: Option<String>,
    paused: bool,
}

impl Default for MonitorUi {
    fn default() -> Self {
        MonitorUi {
            servers: Vec::new(),
            interval: 10,
            thresholds: Thresholds::default(),
            pick: None,
            paused: false,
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
            match connect(&s.profile_id) {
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
                Some(_) => s.error = Some("connecting…".into()),
                None => s.error = Some("the session was deleted".into()),
            }
        }
        notes
    }
}

fn spark(ui: &mut egui::Ui, values: &[f64], max: f64, color: egui::Color32, t: &Tokens) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(90.0, 22.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, 3.0, t.field);
    if values.len() < 2 || max <= 0.0 {
        return;
    }
    let n = values.len();
    let pts: Vec<egui::Pos2> = values
        .iter()
        .enumerate()
        .map(|(i, v)| {
            egui::pos2(
                rect.left() + rect.width() * i as f32 / (n - 1) as f32,
                rect.bottom() - rect.height() * (v / max).clamp(0.0, 1.0) as f32,
            )
        })
        .collect();
    ui.painter()
        .add(egui::Shape::line(pts, egui::Stroke::new(1.5, color)));
}

fn pct_color(v: Option<f64>, warn: f64, crit: f64, t: &Tokens) -> egui::Color32 {
    match v {
        Some(x) if x >= crit => t.danger,
        Some(x) if x >= warn => t.warning,
        Some(_) => t.text,
        None => t.text_dim,
    }
}

fn pct(v: Option<f64>) -> String {
    v.map_or("—".into(), |x| format!("{x:.0} %"))
}

pub fn show(
    ctx: &egui::Context,
    open: &mut bool,
    st: &mut MonitorUi,
    ssh: &[&SessionProfile],
    t: &Tokens,
) {
    egui::Window::new("Monitoring")
        .open(open)
        .collapsible(false)
        .default_size([900.0, 520.0])
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                let shown = st
                    .pick
                    .as_ref()
                    .and_then(|id| ssh.iter().find(|p| &p.id == id))
                    .map_or("Add a server…".to_string(), |p| p.name.clone());
                egui::ComboBox::from_id_salt("mon-pick")
                    .width(240.0)
                    .selected_text(shown)
                    .show_ui(ui, |ui| {
                        for p in ssh {
                            ui.selectable_value(&mut st.pick, Some(p.id.clone()), &p.name);
                        }
                    });
                if let Some(id) = st.pick.clone()
                    && kit::primary_button_icon(ui, icons::PLUS, "Add", t).clicked()
                    && !st.servers.iter().any(|s| s.profile_id == id)
                    && let Some(p) = ssh.iter().find(|p| p.id == id)
                {
                    st.servers.push(Server {
                        profile_id: id,
                        name: p.name.clone(),
                        os: None,
                        prev: None,
                        last: None,
                        metrics: None,
                        history: History::new(720),
                        tracker: AlertTracker::new(),
                        alerts: Vec::new(),
                        error: None,
                        pending: None,
                        next: Instant::now(),
                        open: false,
                    });
                    st.pick = None;
                }
                ui.separator();
                ui.label("Every");
                ui.add(egui::DragValue::new(&mut st.interval).range(2..=3600).suffix(" s"));
                ui.checkbox(&mut st.paused, "Paused");
                ui.collapsing("Thresholds", |ui| {
                    let th = &mut st.thresholds;
                    for (name, l) in [
                        ("CPU %", &mut th.cpu),
                        ("Memory %", &mut th.mem),
                        ("Swap %", &mut th.swap),
                        ("Disk %", &mut th.disk),
                        ("Load / core", &mut th.load_per_core),
                    ] {
                        ui.horizontal(|ui| {
                            kit::field_label(ui, name, 90.0);
                            ui.label("warn");
                            ui.add(egui::DragValue::new(&mut l.warn).speed(0.5));
                            ui.label("crit");
                            ui.add(egui::DragValue::new(&mut l.crit).speed(0.5));
                        });
                    }
                });
            });
            ui.label(
                egui::RichText::new(
                    "Read-only: one `sh` command reads /proc (or sysctl), df and ps over the session's SSH connection. Nothing is installed on the servers.",
                )
                .size(11.0)
                .color(t.text_dim),
            );
            ui.separator();
            let th = st.thresholds.clone();
            let mut remove = None;
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                egui::Grid::new("mon-grid").striped(true).spacing([14.0, 6.0]).show(ui, |ui| {
                    for h in ["Server", "CPU", "", "Memory", "Swap", "Load", "Disk max", "Net ↓ / ↑", "Uptime", ""] {
                        ui.label(egui::RichText::new(h).color(t.text_dim).size(11.0));
                    }
                    ui.end_row();
                    for (i, s) in st.servers.iter_mut().enumerate() {
                        let m = s.metrics.as_ref();
                        ui.horizontal(|ui| {
                            let c = if s.error.is_some() { t.danger } else if m.is_some() { t.success } else { t.warning };
                            let (r, _) = ui.allocate_exact_size(egui::vec2(8.0, 8.0), egui::Sense::hover());
                            ui.painter().circle_filled(r.center(), 4.0, c);
                            if ui.selectable_label(s.open, &s.name).clicked() {
                                s.open = !s.open;
                            }
                        });
                        let cpu = m.and_then(|m| m.cpu_pct);
                        ui.colored_label(pct_color(cpu, th.cpu.warn, th.cpu.crit, t), pct(cpu));
                        let hist: Vec<f64> = s.history.iter().filter_map(|p| p.cpu).collect();
                        spark(ui, &hist[hist.len().saturating_sub(60)..], 100.0, t.accent, t);
                        let mem = m.and_then(|m| m.mem_pct);
                        ui.colored_label(pct_color(mem, th.mem.warn, th.mem.crit, t), pct(mem));
                        let swap = m.and_then(|m| m.swap_pct);
                        ui.colored_label(pct_color(swap, th.swap.warn, th.swap.crit, t), pct(swap));
                        ui.label(m.and_then(|m| m.load).map_or("—".into(), |l| format!("{:.2} {:.2} {:.2}", l[0], l[1], l[2])));
                        let disk = m.and_then(|m| m.max_disk_pct());
                        ui.colored_label(pct_color(disk, th.disk.warn, th.disk.crit, t), pct(disk));
                        let (rx, tx) = m.map_or((0.0, 0.0), |m| {
                            (m.net.iter().map(|n| n.rx_bps).sum(), m.net.iter().map(|n| n.tx_bps).sum())
                        });
                        ui.label(format!("{} / {}", fmt_rate(rx), fmt_rate(tx)));
                        ui.label(s.last.as_ref().and_then(|x| x.uptime_secs).map_or("—".into(), |u| {
                            let d = (u / 86400.0) as u64;
                            let h = ((u % 86400.0) / 3600.0) as u64;
                            format!("{d} d {h} h")
                        }));
                        ui.horizontal(|ui| {
                            if kit::icon_button_sized(ui, icons::EXPORT, "Export history (CSV)", false, true, 22.0, t).clicked()
                                && let Some(p) = rfd::FileDialog::new()
                                    .set_file_name(format!("{}-metrics.csv", s.name))
                                    .save_file()
                            {
                                let _ = std::fs::write(p, s.history.export_csv());
                            }
                            if kit::icon_button_sized(ui, icons::X, "Stop monitoring", false, true, 22.0, t).clicked() {
                                remove = Some(i);
                            }
                        });
                        ui.end_row();
                        if let Some(e) = &s.error {
                            ui.label("");
                            ui.colored_label(t.danger, e);
                            ui.end_row();
                        }
                    }
                });
                for s in st.servers.iter().filter(|s| s.open) {
                    ui.add_space(8.0);
                    kit::section_header(ui, &s.name, t);
                    if let Some(x) = &s.last {
                        ui.label(egui::RichText::new(format!("{} · {} · {} CPU", x.hostname, x.kernel, x.cpu_count)).color(t.text_dim));
                        ui.label(egui::RichText::new("Disks").strong());
                        for d in &x.disks {
                            ui.label(egui::RichText::new(format!(
                                "{:<24} {:>5.1} %  {} free of {}",
                                d.mount,
                                d.pct,
                                facterm_core::tunnel::bytes(d.avail),
                                facterm_core::tunnel::bytes(d.total)
                            )).monospace());
                        }
                        ui.label(egui::RichText::new("Top processes").strong());
                        for p in x.processes.iter().take(10) {
                            ui.label(egui::RichText::new(format!(
                                "{:>7} {:<10} {:>5.1}% cpu {:>5.1}% mem  {}",
                                p.pid,
                                p.user,
                                p.cpu_pct.unwrap_or(0.0),
                                p.mem_pct.unwrap_or(0.0),
                                p.command
                            )).monospace());
                        }
                    }
                    if !s.alerts.is_empty() {
                        ui.label(egui::RichText::new("Alerts").strong());
                        for a in s.alerts.iter().rev().take(10) {
                            ui.label(egui::RichText::new(a).size(11.0));
                        }
                    }
                }
            });
            if let Some(i) = remove {
                st.servers.remove(i);
            }
        });
}
