//! Network configuration backups: devices (saved SSH sessions + a vendor
//! profile whose commands are configured explicitly), versioned copies only
//! when the normalised config changed, diff, search, report, and an optional
//! interval while facterm is open.

use crate::headless::Link;
use crate::theme::Tokens;
use crate::ui::{icons, kit};
use facterm_core::confbackup::{BackupConfig, BackupStore, Device, SearchQuery};
use facterm_core::profile::SessionProfile;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

/// Result of one backup: `Ok(changed)`.
type Slot = Arc<Mutex<Option<Result<bool, String>>>>;

pub struct BackupsUi {
    pub cfg: BackupConfig,
    pub store: BackupStore,
    pub dirty: bool,
    /// Device ids waiting for a connection, then running.
    queue: Vec<String>,
    running: HashMap<String, Slot>,
    log: Vec<String>,
    selected: Option<String>,
    pick_session: Option<String>,
    pick_profile: String,
    diff_a: Option<String>,
    diff_b: Option<String>,
    diff: String,
    search: String,
    hits: Vec<String>,
    pub every_hours: u32,
    next_auto: Option<Instant>,
}

impl BackupsUi {
    pub fn new(cfg: BackupConfig, root: std::path::PathBuf) -> BackupsUi {
        let store = BackupStore::new(root, cfg.retention);
        BackupsUi {
            cfg,
            store,
            dirty: false,
            queue: Vec::new(),
            running: HashMap::new(),
            log: Vec::new(),
            selected: None,
            pick_session: None,
            pick_profile: "cisco-ios".into(),
            diff_a: None,
            diff_b: None,
            diff: String::new(),
            search: String::new(),
            hits: Vec::new(),
            every_hours: 0,
            next_auto: None,
        }
    }

    /// Sessions whose links are needed now.
    pub fn wanted_sessions(&self) -> Vec<String> {
        self.queue
            .iter()
            .filter_map(|d| self.cfg.device(d).map(|d| d.session_id.clone()))
            .collect()
    }

    pub fn tick(
        &mut self,
        rt: &tokio::runtime::Handle,
        links: &HashMap<String, Link>,
    ) -> Vec<String> {
        let mut notes = Vec::new();
        if self.every_hours > 0 {
            let due = self.next_auto.is_none_or(|n| Instant::now() >= n);
            if due {
                self.next_auto =
                    Some(Instant::now() + Duration::from_secs(u64::from(self.every_hours) * 3600));
                if self.next_auto.is_some() && !self.cfg.devices.is_empty() {
                    self.queue_all();
                }
            }
        }
        let mut keep = Vec::new();
        for id in std::mem::take(&mut self.queue) {
            let Some(dev) = self.cfg.device(&id).cloned() else {
                continue;
            };
            let Some(profile) = self.cfg.profile(&dev.vendor_profile_id) else {
                self.log.push(format!(
                    "{}: unknown device type {}",
                    dev.name, dev.vendor_profile_id
                ));
                continue;
            };
            match links.get(&dev.session_id) {
                Some(Link::Ready(conn)) => {
                    let slot = Arc::new(Mutex::new(None));
                    self.running.insert(id.clone(), slot.clone());
                    let conn = conn.clone();
                    let store =
                        BackupStore::new(self.store.root().to_path_buf(), self.cfg.retention);
                    rt.spawn(async move {
                        let raw = if profile.pre_commands.is_empty() {
                            let mut out = String::new();
                            let mut err = None;
                            for c in &profile.commands {
                                match conn.exec(c, Duration::from_secs(120)).await {
                                    Ok(o) => out.push_str(&o.stdout_text()),
                                    Err(e) => {
                                        err = Some(e);
                                        break;
                                    }
                                }
                            }
                            match err {
                                Some(e) => Err(e),
                                None => Ok(out),
                            }
                        } else {
                            let lines: Vec<String> = profile
                                .pre_commands
                                .iter()
                                .chain(profile.commands.iter())
                                .cloned()
                                .collect();
                            conn.shell_script(
                                &lines,
                                Duration::from_millis(1500),
                                Duration::from_secs(180),
                            )
                            .await
                        };
                        let now = SystemTime::now();
                        let r = match raw {
                            Ok(text) => store
                                .save(&dev, &profile, &text, now)
                                .map(|s| s.changed)
                                .map_err(|e| e.to_string()),
                            Err(e) => Err(e),
                        };
                        if let Err(e) = &r {
                            let _ = store.record_failure(&dev, e, now);
                        }
                        *slot.lock() = Some(r);
                    });
                }
                Some(Link::Failed(e)) => {
                    let _ = self.store.record_failure(&dev, e, SystemTime::now());
                    self.log.push(format!("{}: {e}", dev.name));
                    notes.push(format!("Backup of {} failed: {e}", dev.name));
                }
                Some(Link::Connecting) => keep.push(id),
                None => self
                    .log
                    .push(format!("{}: its session was deleted", dev.name)),
            }
        }
        self.queue = keep;
        let done: Vec<String> = self
            .running
            .iter()
            .filter(|(_, s)| s.lock().is_some())
            .map(|(k, _)| k.clone())
            .collect();
        for id in done {
            let r = self.running.remove(&id).and_then(|s| s.lock().take());
            let name = self.cfg.device(&id).map_or(id.clone(), |d| d.name.clone());
            match r {
                Some(Ok(true)) => {
                    self.log
                        .push(format!("{name}: new version saved (configuration changed)"));
                    notes.push(format!(
                        "Configuration of {name} changed; a new version was saved."
                    ));
                }
                Some(Ok(false)) => self.log.push(format!("{name}: unchanged")),
                Some(Err(e)) => {
                    self.log.push(format!("{name}: {e}"));
                    notes.push(format!("Backup of {name} failed: {e}"));
                }
                None => {}
            }
        }
        if self.log.len() > 300 {
            self.log.drain(..self.log.len() - 300);
        }
        notes
    }

    fn queue_all(&mut self) {
        for d in self.cfg.devices.iter().filter(|d| d.enabled) {
            if !self.queue.contains(&d.id) && !self.running.contains_key(&d.id) {
                self.queue.push(d.id.clone());
            }
        }
    }

    pub fn busy(&self) -> bool {
        !self.queue.is_empty() || !self.running.is_empty()
    }
}

pub fn show(
    ctx: &egui::Context,
    open: &mut bool,
    st: &mut BackupsUi,
    ssh: &[&SessionProfile],
    t: &Tokens,
) {
    egui::Window::new("Configuration backups")
        .open(open)
        .collapsible(false)
        .default_size([960.0, 600.0])
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                let shown = st
                    .pick_session
                    .as_ref()
                    .and_then(|id| ssh.iter().find(|p| &p.id == id))
                    .map_or("Device (SSH session)…".to_string(), |p| p.name.clone());
                egui::ComboBox::from_id_salt("bk-session")
                    .width(200.0)
                    .selected_text(shown)
                    .show_ui(ui, |ui| {
                        for p in ssh {
                            ui.selectable_value(&mut st.pick_session, Some(p.id.clone()), &p.name);
                        }
                    });
                let profiles = st.cfg.all_profiles();
                let pname = profiles
                    .iter()
                    .find(|p| p.id == st.pick_profile)
                    .map_or(st.pick_profile.clone(), |p| p.name.clone());
                egui::ComboBox::from_id_salt("bk-profile")
                    .width(200.0)
                    .selected_text(pname)
                    .show_ui(ui, |ui| {
                        for p in &profiles {
                            ui.selectable_value(&mut st.pick_profile, p.id.clone(), &p.name);
                        }
                    });
                if let Some(sid) = st.pick_session.clone()
                    && kit::secondary_button_icon(ui, icons::PLUS, "Add device", t).clicked()
                    && let Some(p) = ssh.iter().find(|p| p.id == sid)
                {
                    st.cfg.upsert_device(Device {
                        id: facterm_core::library::new_id(),
                        name: p.name.clone(),
                        session_id: sid,
                        vendor_profile_id: st.pick_profile.clone(),
                        enabled: true,
                        tags: Vec::new(),
                    });
                    st.dirty = true;
                    st.pick_session = None;
                }
                ui.separator();
                if st.busy() {
                    ui.spinner();
                } else if kit::primary_button_icon(ui, icons::DOWNLOAD, "Back up all now", t)
                    .clicked()
                {
                    st.queue_all();
                }
                ui.label("Every");
                ui.add(
                    egui::DragValue::new(&mut st.every_hours)
                        .range(0..=168)
                        .suffix(" h"),
                )
                .on_hover_text("0 = only by hand. Runs while facterm is open.");
            });
            if let Some(p) = st.cfg.profile(&st.pick_profile) {
                ui.label(
                    egui::RichText::new(format!(
                        "{} runs: {}",
                        p.name,
                        p.pre_commands
                            .iter()
                            .chain(p.commands.iter())
                            .cloned()
                            .collect::<Vec<_>>()
                            .join(" ; ")
                    ))
                    .size(11.0)
                    .color(t.text_dim),
                );
            }
            ui.separator();
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(280.0);
                    let mut remove = None;
                    let report = st.store.report(&st.cfg.devices);
                    for (d, row) in st.cfg.devices.iter_mut().zip(report.rows.iter()) {
                        ui.horizontal(|ui| {
                            if ui.checkbox(&mut d.enabled, "").changed() {
                                st.dirty = true;
                            }
                            if ui
                                .selectable_label(st.selected.as_deref() == Some(&d.id), &d.name)
                                .clicked()
                            {
                                st.selected = Some(d.id.clone());
                                st.diff.clear();
                            }
                            kit::chip(ui, row.status(), t.text_dim);
                            if kit::icon_button_sized(
                                ui,
                                icons::REFRESH,
                                "Back up now",
                                false,
                                true,
                                22.0,
                                t,
                            )
                            .clicked()
                                && !st.queue.contains(&d.id)
                            {
                                st.queue.push(d.id.clone());
                            }
                            if kit::icon_button_sized(
                                ui,
                                icons::X,
                                "Remove device (keeps its files)",
                                false,
                                true,
                                22.0,
                                t,
                            )
                            .clicked()
                            {
                                remove = Some(d.id.clone());
                            }
                        });
                    }
                    if let Some(id) = remove {
                        st.cfg.remove_device(&id);
                        st.dirty = true;
                    }
                    ui.horizontal(|ui| {
                        if ui.small_button("Report (CSV)…").clicked()
                            && let Some(p) = rfd::FileDialog::new()
                                .set_file_name("facterm-backup-report.csv")
                                .save_file()
                        {
                            let _ = std::fs::write(p, report.to_csv());
                        }
                    });
                    ui.separator();
                    ui.label(egui::RichText::new("Search all configurations").strong());
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut st.search).hint_text("text, or /regex/"),
                    );
                    if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        let q = st.search.trim();
                        let q = if q.len() > 2 && q.starts_with('/') && q.ends_with('/') {
                            SearchQuery::Regex(q[1..q.len() - 1].to_string())
                        } else {
                            SearchQuery::Text(q.to_string())
                        };
                        st.hits = match st.store.search(&q, true) {
                            Ok(h) => h
                                .into_iter()
                                .take(500)
                                .map(|h| {
                                    let dev = st
                                        .cfg
                                        .device(&h.device_id)
                                        .map_or(h.device_id.clone(), |d| d.name.clone());
                                    format!("{dev}:{}: {}", h.line_no, h.line)
                                })
                                .collect(),
                            Err(e) => vec![e.to_string()],
                        };
                    }
                    egui::ScrollArea::vertical()
                        .id_salt("hits")
                        .max_height(140.0)
                        .show(ui, |ui| {
                            for h in &st.hits {
                                ui.label(egui::RichText::new(h).monospace().size(11.0));
                            }
                        });
                    ui.separator();
                    egui::ScrollArea::vertical()
                        .id_salt("bklog")
                        .max_height(120.0)
                        .show(ui, |ui| {
                            for l in st.log.iter().rev() {
                                ui.label(egui::RichText::new(l).size(11.0).color(t.text_dim));
                            }
                        });
                });
                ui.separator();
                ui.vertical(|ui| {
                    let Some(id) = st.selected.clone() else {
                        ui.label(
                            egui::RichText::new(
                                "Select a device to see its versions and compare them.",
                            )
                            .color(t.text_dim),
                        );
                        return;
                    };
                    let versions = st.store.versions(&id).unwrap_or_default();
                    let stored: Vec<_> = versions.iter().filter(|v| !v.file.is_empty()).collect();
                    ui.label(egui::RichText::new(format!("{} version(s)", stored.len())).strong());
                    egui::ScrollArea::vertical()
                        .id_salt("vers")
                        .max_height(160.0)
                        .show(ui, |ui| {
                            for v in stored.iter().rev() {
                                ui.horizontal(|ui| {
                                    ui.radio_value(&mut st.diff_a, Some(v.file.clone()), "A");
                                    ui.radio_value(&mut st.diff_b, Some(v.file.clone()), "B");
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "{}  {} B  {}",
                                            facterm_core::confbackup::stamp(v.at),
                                            v.size,
                                            if v.checks > 1 {
                                                format!("checked {}×", v.checks)
                                            } else {
                                                String::new()
                                            }
                                        ))
                                        .monospace(),
                                    );
                                    if ui.small_button("Export…").clicked()
                                        && let Some(p) = rfd::FileDialog::new()
                                            .set_file_name(&v.file)
                                            .save_file()
                                    {
                                        let _ = st.store.export(&id, &v.file, &p);
                                    }
                                });
                            }
                        });
                    if let (Some(a), Some(b)) = (st.diff_a.clone(), st.diff_b.clone())
                        && kit::secondary_button_icon(ui, icons::GIT_DIFF, "Compare A → B", t)
                            .clicked()
                    {
                        st.diff = match st.store.diff(&id, &a, &b, 3) {
                            Ok(d) if d.is_empty() => "No difference.".into(),
                            Ok(d) => d,
                            Err(e) => e.to_string(),
                        };
                    }
                    egui::ScrollArea::both()
                        .id_salt("diff")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            for l in st.diff.lines() {
                                let c = if l.starts_with('+') && !l.starts_with("+++") {
                                    t.success
                                } else if l.starts_with('-') && !l.starts_with("---") {
                                    t.danger
                                } else {
                                    t.text
                                };
                                ui.label(egui::RichText::new(l).monospace().size(11.5).color(c));
                            }
                        });
                });
            });
        });
}
