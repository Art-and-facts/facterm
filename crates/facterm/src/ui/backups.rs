//! Network configuration backups: devices (saved SSH sessions + a vendor
//! profile whose commands are configured explicitly), versioned copies only
//! when the normalised config changed, diff, search, report, and an optional
//! interval while facterm is open.

use crate::headless::Link;
use crate::theme::Tokens;
use crate::ui::{icons, kit, tool_parts as parts};
use facterm_core::confbackup::{BackupConfig, BackupStore, Device, ReportRow, SearchQuery};
use facterm_core::profile::SessionProfile;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

/// Result of one backup: `Ok(changed)`.
type Slot = Arc<Mutex<Option<Result<bool, String>>>>;

/// What the left pane lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pane {
    Devices,
    Search,
    Log,
}

pub struct BackupsUi {
    pub cfg: BackupConfig,
    pub store: BackupStore,
    pub dirty: bool,
    /// Device ids waiting for a connection, then running.
    queue: Vec<String>,
    running: HashMap<String, Slot>,
    log: Vec<String>,
    pane: Pane,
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
            pane: Pane::Devices,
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

    fn run_search(&mut self) {
        let q = self.search.trim();
        let q = match q.strip_prefix('/').and_then(|q| q.strip_suffix('/')) {
            Some(re) if !re.is_empty() => SearchQuery::Regex(re.to_string()),
            _ => SearchQuery::Text(q.to_string()),
        };
        self.hits = match self.store.search(&q, true) {
            Ok(h) if h.is_empty() => vec!["No match.".into()],
            Ok(h) => h
                .into_iter()
                .take(500)
                .map(|h| {
                    let dev = self
                        .cfg
                        .device(&h.device_id)
                        .map_or(h.device_id.as_str(), |d| d.name.as_str());
                    format!("{dev}:{}: {}", h.line_no, h.line)
                })
                .collect(),
            Err(e) => vec![e.to_string()],
        };
    }

    pub fn busy(&self) -> bool {
        !self.queue.is_empty() || !self.running.is_empty()
    }
}

/// `20260102T030405Z` as `2026-01-02 03:04 UTC`.
fn when(at: i64) -> String {
    let s = facterm_core::confbackup::stamp(at);
    match (
        s.get(..4),
        s.get(4..6),
        s.get(6..8),
        s.get(9..11),
        s.get(11..13),
    ) {
        (Some(y), Some(mo), Some(d), Some(h), Some(mi)) => format!("{y}-{mo}-{d} {h}:{mi} UTC"),
        _ => s,
    }
}

fn status(st: &BackupsUi, id: &str, row: &ReportRow, t: &Tokens) -> (egui::Color32, String) {
    if st.running.contains_key(id) {
        return (t.warning, "Backing up…".into());
    }
    if st.queue.iter().any(|q| q == id) {
        return (t.warning, "Waiting for the connection…".into());
    }
    match row.status() {
        "disabled" => (t.text_dim, "Off".into()),
        "failing" => (
            t.danger,
            row.last_error.clone().unwrap_or_else(|| "Failing".into()),
        ),
        "never" => (t.text_dim, "Never backed up".into()),
        _ => (
            t.success,
            row.last_success.map_or("Backed up".into(), |at| {
                format!(
                    "Backed up {}",
                    when(at).split(' ').next().unwrap_or_default()
                )
            }),
        ),
    }
}

fn add_device(ui: &mut egui::Ui, st: &mut BackupsUi, ssh: &[&SessionProfile], t: &Tokens) {
    let profiles = st.cfg.all_profiles();
    ui.horizontal(|ui| {
        let width = ((ui.available_width() - 136.0) / 2.0).max(120.0);
        let shown = st
            .pick_session
            .as_ref()
            .and_then(|id| ssh.iter().find(|p| &p.id == id))
            .map_or("Choose an SSH session", |p| p.name.as_str());
        let combo = egui::ComboBox::from_id_salt("bk-session")
            .width(width)
            .truncate()
            .selected_text(shown)
            .show_ui(ui, |ui| {
                if ssh.is_empty() {
                    parts::help(ui, "No SSH session is saved yet.", t);
                }
                for p in ssh {
                    ui.selectable_value(&mut st.pick_session, Some(p.id.clone()), &p.name);
                }
            });
        parts::named(combo.response, "SSH session");
        let pname = profiles
            .iter()
            .find(|p| p.id == st.pick_profile)
            .map_or(st.pick_profile.clone(), |p| p.name.clone());
        let combo = egui::ComboBox::from_id_salt("bk-profile")
            .width(width)
            .truncate()
            .selected_text(pname)
            .show_ui(ui, |ui| {
                for p in &profiles {
                    ui.selectable_value(&mut st.pick_profile, p.id.clone(), &p.name);
                }
            });
        parts::named(combo.response, "Device type");
        let add = ui
            .add_enabled_ui(st.pick_session.is_some(), |ui| {
                kit::secondary_button_icon(ui, icons::PLUS, "Add device", t)
            })
            .inner
            .on_disabled_hover_text("Choose a session first");
        if add.clicked()
            && let Some(sid) = st.pick_session.take()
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
            st.pane = Pane::Devices;
        }
    });
    if let Some(p) = profiles.iter().find(|p| p.id == st.pick_profile) {
        let commands: Vec<&str> = p
            .pre_commands
            .iter()
            .chain(&p.commands)
            .map(String::as_str)
            .collect();
        parts::help(ui, &format!("{} runs: {}", p.name, commands.join(" ; ")), t);
    }
}

fn devices(ui: &mut egui::Ui, st: &mut BackupsUi, t: &Tokens) {
    let report = st.store.report(&st.cfg.devices);
    let mut remove = None;
    let mut select = None;
    let mut queue = None;
    let mut toggled = None;
    egui::ScrollArea::vertical()
        .id_salt("devices")
        .max_height((ui.available_height() - 40.0).max(80.0))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            if st.cfg.devices.is_empty() {
                parts::empty(
                    ui,
                    icons::HARD_DRIVES,
                    "No device yet. Choose a session and its type above, then add it.",
                    t,
                    |_| {},
                );
            }
            for (d, row) in st.cfg.devices.iter().zip(&report.rows) {
                let on = st.selected.as_deref() == Some(&d.id);
                let r = ui
                    .push_id(&d.id, |ui| {
                        parts::row(ui, &d.name, on, parts::ROW_TALL, t, |ui| {
                            let mut enabled = d.enabled;
                            let tip = "Include in “Back up all”";
                            if parts::named(parts::check(ui, &mut enabled, "", t), tip)
                                .on_hover_text(tip)
                                .changed()
                            {
                                toggled = Some((d.id.clone(), enabled));
                            }
                            let (color, words) = status(st, &d.id, row, t);
                            ui.vertical(|ui| {
                                ui.set_width((ui.available_width() - 60.0).max(40.0));
                                ui.spacing_mut().item_spacing.y = 1.0;
                                ui.spacing_mut().interact_size.y = 0.0;
                                ui.add_space(5.0);
                                ui.add(egui::Label::new(&d.name).truncate());
                                parts::status(ui, color, &words, t).on_hover_text(&words);
                            });
                            ui.spacing_mut().item_spacing.x = 2.0;
                            if kit::icon_button_sized(
                                ui,
                                icons::REFRESH,
                                "Back up now",
                                false,
                                true,
                                24.0,
                                t,
                            )
                            .clicked()
                            {
                                queue = Some(d.id.clone());
                            }
                            if kit::icon_button_sized(
                                ui,
                                icons::X,
                                "Remove device (keeps its files)",
                                false,
                                true,
                                24.0,
                                t,
                            )
                            .clicked()
                            {
                                remove = Some(d.id.clone());
                            }
                        })
                    })
                    .inner;
                if r.clicked() {
                    select = Some(d.id.clone());
                }
            }
        });
    if let Some((id, enabled)) = toggled
        && let Some(d) = st.cfg.devices.iter_mut().find(|d| d.id == id)
    {
        d.enabled = enabled;
        st.dirty = true;
    }
    if let Some(id) = select
        && st.selected.as_ref() != Some(&id)
    {
        st.selected = Some(id);
        st.diff_a = None;
        st.diff_b = None;
        st.diff.clear();
    }
    if let Some(id) = queue
        && !st.queue.contains(&id)
        && !st.running.contains_key(&id)
    {
        st.queue.push(id);
    }
    if let Some(id) = remove {
        st.cfg.remove_device(&id);
        st.dirty = true;
        if st.selected.as_ref() == Some(&id) {
            st.selected = None;
        }
    }
    if !st.cfg.devices.is_empty()
        && kit::secondary_button_icon(ui, icons::EXPORT, "Report (CSV)…", t).clicked()
        && let Some(p) = rfd::FileDialog::new()
            .set_file_name("facterm-backup-report.csv")
            .save_file()
    {
        let _ = std::fs::write(p, report.to_csv());
    }
}

fn search(ui: &mut egui::Ui, st: &mut BackupsUi, t: &Tokens) {
    let r = kit::search_field(
        ui,
        &mut st.search,
        "Text, or /regex/",
        egui::Id::unique("backup-search"),
        t,
    );
    if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
        st.run_search();
    }
    parts::help(ui, "Press Enter to search every saved configuration.", t);
    egui::ScrollArea::vertical()
        .id_salt("hits")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for h in &st.hits {
                ui.add(egui::Label::new(parts::mono(h)).wrap());
            }
        });
}

fn log(ui: &mut egui::Ui, st: &BackupsUi, t: &Tokens) {
    if st.log.is_empty() {
        parts::help(ui, "Nothing has run since facterm started.", t);
    }
    egui::ScrollArea::vertical()
        .id_salt("bklog")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for l in st.log.iter().rev() {
                parts::help(ui, l, t);
            }
        });
}

/// One side of the comparison: a letter that fills when chosen.
fn side(ui: &mut egui::Ui, on: bool, letter: &str, tip: &str, t: &Tokens) -> bool {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(24.0, 22.0), egui::Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, tip));
    if on {
        ui.painter()
            .rect_filled(rect, crate::theme::RADIUS_S, t.tint());
    }
    let color = if on { t.accent } else { t.border };
    kit::hairline(ui.painter(), rect, crate::theme::RADIUS_S, color);
    parts::focus_edge(ui, &resp, t);
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        letter,
        kit::medium(kit::META),
        if on { t.accent } else { t.text_dim },
    );
    resp.on_hover_text(tip).clicked()
}

fn versions(ui: &mut egui::Ui, st: &mut BackupsUi, id: &str, t: &Tokens) {
    // Side A, side B, date, size, checks, export.
    const W: [f32; 6] = [24.0, 24.0, 0.0, 76.0, 90.0, 28.0];
    let versions = st.store.versions(id).unwrap_or_default();
    let stored: Vec<_> = versions.iter().filter(|v| !v.file.is_empty()).collect();
    ui.horizontal(|ui| {
        let name = st.cfg.device(id).map_or(id, |d| d.name.as_str());
        ui.label(egui::RichText::new(name).font(kit::semibold(15.0)));
        ui.label(parts::meta(parts::plural(stored.len(), "version"), t));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let sides = st.diff_a.clone().zip(st.diff_b.clone());
            let go = ui
                .add_enabled_ui(sides.is_some(), |ui| {
                    kit::secondary_button_icon(ui, icons::GIT_DIFF, "Compare A → B", t)
                })
                .inner
                .on_disabled_hover_text("Choose the versions A and B first");
            if go.clicked()
                && let Some((a, b)) = sides
            {
                st.diff = match st.store.diff(id, &a, &b, 3) {
                    Ok(d) if d.is_empty() => "No difference.".into(),
                    Ok(d) => d,
                    Err(e) => e.to_string(),
                };
            }
        });
    });
    if stored.is_empty() {
        parts::empty(
            ui,
            icons::HISTORY,
            "No version is saved for this device yet. Back it up to get the first one.",
            t,
            |_| {},
        );
        return;
    }
    kit::card(ui, t, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        parts::table_header(
            ui,
            W,
            [
                ("", false),
                ("", false),
                ("Saved", false),
                ("Size", true),
                ("Checked", true),
                ("", false),
            ],
            t,
        );
        egui::ScrollArea::vertical()
            .id_salt("vers")
            .max_height((ui.available_height() * 0.38).clamp(66.0, 220.0))
            .auto_shrink([false, true])
            .show(ui, |ui| {
                for v in stored.iter().rev() {
                    let (rect, _) = ui.allocate_exact_size(
                        egui::vec2(ui.available_width(), parts::ROW),
                        egui::Sense::hover(),
                    );
                    if ui.rect_contains_pointer(rect) {
                        ui.painter().rect_filled(
                            rect,
                            crate::theme::RADIUS_S,
                            t.selected().gamma_multiply(0.5),
                        );
                    }
                    let [a, b, date, size, checks, export] =
                        parts::columns(rect.shrink2(egui::vec2(8.0, 0.0)), W);
                    let at = |ui: &mut egui::Ui, r: egui::Rect| {
                        ui.new_child(
                            egui::UiBuilder::new()
                                .id_salt((&v.file, r.left() as i32))
                                .max_rect(r)
                                .layout(egui::Layout::left_to_right(egui::Align::Center)),
                        )
                    };
                    let is = |side: &Option<String>| side.as_deref() == Some(&v.file);
                    if side(
                        &mut at(ui, a),
                        is(&st.diff_a),
                        "A",
                        "Compare from this version",
                        t,
                    ) {
                        st.diff_a = Some(v.file.clone());
                    }
                    if side(
                        &mut at(ui, b),
                        is(&st.diff_b),
                        "B",
                        "Compare to this version",
                        t,
                    ) {
                        st.diff_b = Some(v.file.clone());
                    }
                    parts::cell(ui, date, parts::mono(when(v.at)), false);
                    let bytes = facterm_core::files::format_size(v.size);
                    parts::cell(ui, size, parts::mono(bytes), true);
                    if v.checks > 1 {
                        parts::cell(
                            ui,
                            checks,
                            parts::meta(format!("{} times", v.checks), t),
                            true,
                        );
                    }
                    if kit::icon_button_sized(
                        &mut at(ui, export),
                        icons::EXPORT,
                        "Export…",
                        false,
                        true,
                        24.0,
                        t,
                    )
                    .clicked()
                        && let Some(p) = rfd::FileDialog::new().set_file_name(&v.file).save_file()
                    {
                        let _ = st.store.export(id, &v.file, &p);
                    }
                }
            });
    });
    ui.add_space(4.0);
    if st.diff.is_empty() {
        parts::help(ui, "Choose a version A and a version B to compare them.", t);
        return;
    }
    parts::code_frame(ui, t, |ui| {
        egui::ScrollArea::both()
            .id_salt("diff")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                for l in st.diff.lines() {
                    let c = if l.starts_with('+') && !l.starts_with("+++") {
                        t.success
                    } else if l.starts_with('-') && !l.starts_with("---") {
                        t.danger
                    } else {
                        t.text
                    };
                    ui.add(egui::Label::new(parts::mono(l).color(c)).extend());
                }
            });
    });
}

pub fn show(
    ctx: &egui::Context,
    open: &mut bool,
    st: &mut BackupsUi,
    ssh: &[&SessionProfile],
    t: &Tokens,
) {
    parts::window(ctx, "Configuration backups", open, [960.0, 600.0])
        .min_width(680.0)
        .show(ctx, |ui| {
            kit::card(ui, t, |ui| {
                ui.add_space(4.0);
                add_device(ui, st, ssh, t);
                ui.add_space(4.0);
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                kit::segmented(
                    ui,
                    &mut st.pane,
                    &[
                        (Pane::Devices, None, "Devices"),
                        (Pane::Search, None, "Search"),
                        (Pane::Log, None, "Log"),
                    ],
                    t,
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let busy = st.busy();
                    let go = ui
                        .add_enabled_ui(!busy && !st.cfg.devices.is_empty(), |ui| {
                            kit::primary_button_icon(ui, icons::DOWNLOAD, "Back up all now", t)
                        })
                        .inner
                        .on_disabled_hover_text(if busy {
                            "A backup is running"
                        } else {
                            "Add a device first"
                        });
                    if go.clicked() {
                        st.queue_all();
                    }
                    if busy {
                        ui.spinner();
                    }
                    ui.add_space(8.0);
                    let hours = egui::DragValue::new(&mut st.every_hours)
                        .range(0..=168)
                        .custom_formatter(|n, _| match n as u32 {
                            0 => "Never".into(),
                            n => format!("Every {n} h"),
                        })
                        .custom_parser(parts::leading_number);
                    parts::named(ui.add(hours), "Automatic backups")
                        .on_hover_text("Runs while facterm is open. 0 = only by hand.");
                    ui.label(parts::meta("Automatic", t));
                });
            });
            ui.add_space(4.0);
            let [mut left, mut right] = parts::split(ui, 280.0, t);
            match st.pane {
                Pane::Devices => devices(&mut left, st, t),
                Pane::Search => search(&mut left, st, t),
                Pane::Log => log(&mut left, st, t),
            }
            match st.selected.clone() {
                Some(id) => versions(&mut right, st, &id, t),
                None if st.cfg.devices.is_empty() => {}
                None => parts::empty(
                    &mut right,
                    icons::GIT_DIFF,
                    "Select a device to see its versions and compare them.",
                    t,
                    |_| {},
                ),
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_read_as_dates() {
        assert_eq!(when(0), "1970-01-01 00:00 UTC");
    }
}
