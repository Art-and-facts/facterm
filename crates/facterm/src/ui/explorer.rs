//! File explorer column (baseline §9.7): list, sort, select, navigate, and
//! file operations run in the background against the pane's file backend.

use crate::theme::Tokens;
use crate::ui::sidebar::elide;
use egui::{Align2, FontFamily, FontId, Key, Sense, vec2};
use facterm_core::files::{FileBackend, FileEntry, FsInfo, FsLabel, format_size, join, parent};
use facterm_core::library::natural_cmp;
use parking_lot::Mutex;
use std::collections::BTreeSet;
use std::sync::Arc;

pub const MAX_ROWS: usize = 4000;
const ROW_H: f32 = 20.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Col {
    Name,
    Size,
    Modified,
    Mode,
    Owner,
}

/// Columns that fit in `width` points.
pub fn visible_columns(width: f32) -> Vec<Col> {
    let mut v = vec![Col::Name, Col::Size];
    if width >= 300.0 {
        v.push(Col::Modified);
    }
    if width >= 430.0 {
        v.push(Col::Mode);
        v.push(Col::Owner);
    }
    v
}

/// Directories first, then by `col` (names: natural, case-insensitive).
pub fn sorted(entries: &[FileEntry], sort: (Col, bool), show_hidden: bool) -> Vec<&FileEntry> {
    let mut v: Vec<&FileEntry> = entries
        .iter()
        .filter(|e| show_hidden || !e.name.starts_with('.'))
        .collect();
    let (col, asc) = sort;
    v.sort_by(|a, b| {
        let by = match col {
            Col::Name => natural_cmp(&a.name, &b.name),
            Col::Size => a.size.cmp(&b.size),
            Col::Modified => a.mtime_ms.cmp(&b.mtime_ms),
            Col::Mode => a.mode.cmp(&b.mode),
            Col::Owner => a.owner.cmp(&b.owner),
        }
        .then_with(|| natural_cmp(&a.name, &b.name));
        b.is_dir
            .cmp(&a.is_dir)
            .then(if asc { by } else { by.reverse() })
    });
    v
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ClickMods {
    pub toggle: bool,
    pub range: bool,
}

/// Apply a click on `name` (in display `order`) to the selection.
pub fn select_click(
    selection: &mut BTreeSet<String>,
    anchor: &mut Option<String>,
    order: &[&str],
    name: &str,
    m: ClickMods,
) {
    if m.range
        && let Some(a) = anchor.as_deref()
        && let (Some(i), Some(j)) = (
            order.iter().position(|n| *n == a),
            order.iter().position(|n| *n == name),
        )
    {
        let (lo, hi) = (i.min(j), i.max(j));
        selection.clear();
        selection.extend(order[lo..=hi].iter().map(|s| s.to_string()));
        return;
    }
    if m.toggle {
        if !selection.remove(name) {
            selection.insert(name.to_string());
        }
    } else {
        selection.clear();
        selection.insert(name.to_string());
    }
    *anchor = Some(name.to_string());
}

/// What a context-menu command acts on: the selection if the clicked row is
/// in it, otherwise just the clicked row (which becomes the selection).
pub fn context_targets(selection: &mut BTreeSet<String>, clicked: &str) -> Vec<String> {
    if !selection.contains(clicked) {
        selection.clear();
        selection.insert(clicked.to_string());
    }
    selection.iter().cloned().collect()
}

/// Upload action for files dropped from the OS onto the explorer.
pub fn dropped_upload(paths: &[std::path::PathBuf], current: &str) -> Option<Action> {
    (!paths.is_empty()).then(|| Action::UploadPaths {
        dir: current.to_string(),
        paths: paths.to_vec(),
    })
}

pub fn cap_message(total: usize) -> Option<String> {
    (total > MAX_ROWS).then(|| format!("Showing 4,000 of {} items", thousands(total)))
}

fn thousands(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// `YYYY-MM-DD HH:MM` in local time.
fn fmt_time(ms: i64) -> String {
    if ms <= 0 {
        return String::new();
    }
    let secs = ms / 1000 + local_offset_secs();
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}",
        rem / 3600,
        rem % 3600 / 60
    )
}

fn local_offset_secs() -> i64 {
    // No timezone crate: use UTC. Times are labelled as such in the tooltip.
    0
}

// --------------------------------------------------------------- state

pub enum Msg {
    Info(Result<FsInfo, String>),
    Listed {
        path: String,
        result: Result<Vec<FileEntry>, String>,
        keep: BTreeSet<String>,
    },
    Done {
        result: Result<(), String>,
        select: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlineEdit {
    /// `None` = new folder; `Some(old)` = rename.
    pub renaming: Option<String>,
    pub text: String,
    pub focus: bool,
}

pub struct ExplorerState {
    pub info: Option<FsInfo>,
    pub path: String,
    pub path_input: String,
    pub entries: Vec<FileEntry>,
    pub selection: BTreeSet<String>,
    pub anchor: Option<String>,
    pub sort: (Col, bool),
    pub show_hidden: bool,
    pub error: Option<String>,
    pub loading: bool,
    pub edit: Option<InlineEdit>,
    /// The file list owns the keyboard (clicked; cleared by a click elsewhere).
    pub focused: bool,
    inbox: Arc<Mutex<Vec<Msg>>>,
    /// Identity of the backend this state was loaded from.
    backend_id: usize,
}

impl Default for ExplorerState {
    fn default() -> Self {
        ExplorerState {
            info: None,
            path: String::new(),
            path_input: String::new(),
            entries: Vec::new(),
            selection: BTreeSet::new(),
            anchor: None,
            sort: (Col::Name, true),
            show_hidden: true,
            error: None,
            loading: false,
            edit: None,
            focused: false,
            inbox: Arc::new(Mutex::new(Vec::new())),
            backend_id: 0,
        }
    }
}

/// Context for background work.
pub struct Ctx<'a> {
    pub fs: &'a Arc<dyn FileBackend>,
    pub rt: &'a tokio::runtime::Handle,
    pub egui: &'a egui::Context,
}

impl Ctx<'_> {
    fn spawn<F>(&self, inbox: &Arc<Mutex<Vec<Msg>>>, fut: F)
    where
        F: std::future::Future<Output = Msg> + Send + 'static,
    {
        let inbox = inbox.clone();
        let ctx = self.egui.clone();
        self.rt.spawn(async move {
            let m = fut.await;
            inbox.lock().push(m);
            ctx.request_repaint();
        });
    }
}

impl ExplorerState {
    pub fn sep(&self) -> char {
        self.info.as_ref().map_or('/', |i| i.sep)
    }

    pub fn full(&self, name: &str) -> String {
        join(self.sep(), &self.path, name)
    }

    /// Re-attach to `fs` (first use, or after a reconnect).
    pub fn attach(&mut self, c: &Ctx) {
        let id = Arc::as_ptr(c.fs) as *const () as usize;
        if id == self.backend_id {
            return;
        }
        self.backend_id = id;
        self.info = None;
        self.loading = true;
        let fs = c.fs.clone();
        c.spawn(&self.inbox, async move { Msg::Info(fs.info().await) });
    }

    pub fn load(&mut self, c: &Ctx, path: String, keep: BTreeSet<String>) {
        self.loading = true;
        let fs = c.fs.clone();
        c.spawn(&self.inbox, async move {
            let result = fs.list(&path).await;
            Msg::Listed { path, result, keep }
        });
    }

    pub fn refresh(&mut self, c: &Ctx) {
        let keep = self.selection.clone();
        self.load(c, self.path.clone(), keep);
    }

    pub fn navigate(&mut self, c: &Ctx, path: String) {
        self.load(c, path, BTreeSet::new());
    }

    /// Run an operation, then reload (selecting `select` if given).
    pub fn op<F>(&mut self, c: &Ctx, select: Option<String>, fut: F)
    where
        F: std::future::Future<Output = Result<(), String>> + Send + 'static,
    {
        self.loading = true;
        c.spawn(&self.inbox, async move {
            Msg::Done {
                result: fut.await,
                select,
            }
        });
    }

    /// Apply finished background work.
    pub fn poll(&mut self, c: &Ctx) {
        let msgs: Vec<Msg> = std::mem::take(&mut *self.inbox.lock());
        for m in msgs {
            match m {
                Msg::Info(Ok(info)) => {
                    let start = if self.path.is_empty() {
                        info.home.clone()
                    } else {
                        self.path.clone()
                    };
                    self.info = Some(info);
                    self.navigate(c, start);
                }
                Msg::Info(Err(e)) => {
                    self.loading = false;
                    self.error = Some(e);
                }
                Msg::Listed { path, result, keep } => {
                    self.loading = false;
                    match result {
                        Ok(entries) => {
                            self.selection = keep
                                .into_iter()
                                .filter(|n| entries.iter().any(|e| e.name == *n))
                                .collect();
                            self.entries = entries;
                            self.path_input = path.clone();
                            self.path = path;
                        }
                        Err(e) => {
                            self.error = Some(e);
                            self.path_input = self.path.clone();
                        }
                    }
                }
                Msg::Done { result, select } => {
                    if let Err(e) = result {
                        self.error = Some(e);
                    }
                    let keep = match select {
                        Some(s) => [s].into_iter().collect(),
                        None => self.selection.clone(),
                    };
                    self.load(c, self.path.clone(), keep);
                }
            }
        }
    }
}

// --------------------------------------------------------------- drawing

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Download these names from the current folder.
    Download(Vec<String>),
    UploadFiles,
    UploadFolder,
    /// Local paths dropped from the OS, to upload into `dir`.
    UploadPaths {
        dir: String,
        paths: Vec<std::path::PathBuf>,
    },
    Delete(Vec<String>),
    CdHere(String),
    CopyPath(String),
}

pub struct TransferRow {
    pub id: u64,
    pub name: String,
    pub up: bool,
    pub transferred: u64,
    pub total: u64,
    /// `None` while active.
    pub outcome: Option<Result<(), String>>,
    pub cancelled: bool,
}

pub enum TransferCmd {
    Cancel(u64),
    ClearFinished,
}

pub fn show(
    ui: &mut egui::Ui,
    st: &mut ExplorerState,
    c: &Ctx,
    transfers: &[TransferRow],
    t: &Tokens,
) -> (Vec<Action>, Vec<TransferCmd>) {
    st.poll(c);
    let mut actions = Vec::new();
    let mut tcmds = Vec::new();
    let small = FontId::new(10.5, FontFamily::Proportional);
    let mono = FontId::new(11.5, FontFamily::Monospace);
    let width = ui.available_width();

    // Header strip.
    let (hdr, _) = ui.allocate_exact_size(vec2(width, 20.0), Sense::hover());
    let (label, color) = match st.info.as_ref().map(|i| i.label) {
        Some(FsLabel::Sftp) => ("SFTP · remote files", t.success),
        Some(FsLabel::Local) => ("Local files", t.text_dim),
        Some(FsLabel::Sim) => ("Simulated filesystem", t.warning),
        None => ("Opening file view…", t.text_dim),
    };
    ui.painter()
        .circle_filled(hdr.left_center() + vec2(10.0, 0.0), 3.0, color);
    ui.painter().text(
        hdr.left_center() + vec2(18.0, 0.0),
        Align2::LEFT_CENTER,
        label,
        small.clone(),
        t.text_dim,
    );
    let count = if st.loading {
        "loading…".to_string()
    } else {
        format!("{} items", st.entries.len())
    };
    ui.painter().text(
        hdr.right_center() - vec2(8.0, 0.0),
        Align2::RIGHT_CENTER,
        count,
        small.clone(),
        t.text_dim,
    );
    if st.info.is_none() {
        if let Some(e) = &st.error {
            ui.colored_label(t.danger, e);
        }
        return (actions, tcmds);
    }

    // Toolbar.
    let sep = st.sep();
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        let b = |ui: &mut egui::Ui, label: &str, tip: &str, enabled: bool| {
            ui.add_enabled(
                enabled,
                egui::Button::new(egui::RichText::new(label).size(11.5)).small(),
            )
            .on_hover_text(tip)
            .clicked()
        };
        if b(ui, "Up", "Parent folder (Backspace)", true) {
            let p = parent(sep, &st.path);
            st.navigate(c, p);
        }
        if b(ui, "Home", "Home folder", true) {
            let h = st.info.as_ref().map(|i| i.home.clone()).unwrap_or_default();
            st.navigate(c, h);
        }
        if b(ui, "Refresh", "Refresh (F5)", true) {
            st.refresh(c);
        }
        ui.separator();
        if b(ui, "Upload", "Upload files into this folder", true) {
            actions.push(Action::UploadFiles);
        }
        if b(
            ui,
            "Upload folder",
            "Upload a folder into this folder",
            true,
        ) {
            actions.push(Action::UploadFolder);
        }
        let has_sel = !st.selection.is_empty();
        if b(ui, "Download", "Download the selection", has_sel) {
            actions.push(Action::Download(st.selection.iter().cloned().collect()));
        }
        if b(ui, "New folder", "Create a folder here", true) {
            st.edit = Some(InlineEdit {
                renaming: None,
                text: "new-folder".into(),
                focus: true,
            });
        }
        if b(ui, "Delete", "Delete the selection (Del)", has_sel) {
            actions.push(Action::Delete(st.selection.iter().cloned().collect()));
        }
        ui.separator();
        if b(
            ui,
            "cd here",
            "Change the terminal's folder to this one",
            true,
        ) {
            actions.push(Action::CdHere(st.path.clone()));
        }
        let eye = if st.show_hidden {
            "Hide dotfiles"
        } else {
            "Show dotfiles"
        };
        if b(ui, eye, "Show or hide names starting with a dot", true) {
            st.show_hidden = !st.show_hidden;
        }
    });

    // Path box.
    let path_resp = ui.add_sized(
        [width - 4.0, 22.0],
        egui::TextEdit::singleline(&mut st.path_input).font(egui::TextStyle::Monospace),
    );
    if path_resp.lost_focus() {
        if ui.input(|i| i.key_pressed(Key::Enter)) {
            let p = st.path_input.trim().to_string();
            if p.is_empty() {
                st.refresh(c);
            } else {
                st.navigate(c, p);
            }
        } else if ui.input(|i| i.key_pressed(Key::Escape)) {
            st.path_input = st.path.clone();
        }
    }

    if let Some(e) = st.error.clone() {
        ui.horizontal(|ui| {
            ui.colored_label(t.danger, egui::RichText::new(e).size(11.0));
            if crate::ui::kit::icon_button_sized(
                ui,
                crate::ui::icons::X,
                "Close",
                false,
                true,
                22.0,
                &crate::ui::kit::tokens(ui),
            )
            .clicked()
            {
                st.error = None;
            }
        });
    }

    // Column headers.
    let cols = visible_columns(width);
    let col_w = |col: Col| match col {
        Col::Name => 0.0,
        Col::Size => 64.0,
        Col::Modified => 108.0,
        Col::Mode => 84.0,
        Col::Owner => 56.0,
    };
    let fixed: f32 = cols.iter().map(|c| col_w(*c)).sum();
    let name_w = (width - fixed - 12.0).max(60.0);
    let (hrow, _) = ui.allocate_exact_size(vec2(width, 18.0), Sense::hover());
    let mut x = hrow.left() + 6.0;
    for col in &cols {
        let w = if *col == Col::Name {
            name_w
        } else {
            col_w(*col)
        };
        let r = egui::Rect::from_min_size(egui::pos2(x, hrow.top()), vec2(w, 18.0));
        let resp = ui.interact(r, ui.scope_id().with(("col", *col as u8)), Sense::click());
        let mut label = match col {
            Col::Name => "Name",
            Col::Size => "Size",
            Col::Modified => "Modified (UTC)",
            Col::Mode => "Mode",
            Col::Owner => "Owner",
        }
        .to_string();
        if st.sort.0 == *col {
            label.push_str(if st.sort.1 { " ↑" } else { " ↓" });
        }
        let align = if *col == Col::Size {
            Align2::RIGHT_CENTER
        } else {
            Align2::LEFT_CENTER
        };
        let at = if *col == Col::Size {
            r.right_center() - vec2(4.0, 0.0)
        } else {
            r.left_center()
        };
        ui.painter()
            .text(at, align, label, small.clone(), t.text_dim);
        if resp.clicked() {
            st.sort = if st.sort.0 == *col {
                (*col, !st.sort.1)
            } else {
                (*col, true)
            };
        }
        x += w;
    }

    // Rows.
    let transfers_h = if transfers.is_empty() {
        0.0
    } else {
        26.0 + 18.0 * transfers.len().min(8) as f32
    };
    let list_h = (ui.available_height() - transfers_h).max(40.0);
    let list_rect = egui::Rect::from_min_size(ui.cursor().min, vec2(width, list_h));
    let bg = ui.interact(list_rect, ui.scope_id().with("files-bg"), Sense::click());
    let rows: Vec<FileEntry> = sorted(&st.entries, st.sort, st.show_hidden)
        .into_iter()
        .cloned()
        .collect();
    let order: Vec<&str> = rows.iter().map(|e| e.name.as_str()).collect();
    let total = rows.len();
    let mut open: Option<FileEntry> = None;
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(list_rect));
    let mut menu_action: Option<(String, &'static str)> = None;
    egui::ScrollArea::vertical()
        .id_salt("files-list")
        .auto_shrink([false, false])
        .show(&mut child, |ui| {
            if let Some(edit) = st.edit.as_mut()
                && edit.renaming.is_none()
            {
                let r = ui.add_sized(
                    [width - 8.0, ROW_H],
                    egui::TextEdit::singleline(&mut edit.text),
                );
                if edit.focus {
                    r.request_focus();
                    edit.focus = false;
                }
            }
            for e in rows.iter().take(MAX_ROWS) {
                if let Some(edit) = st.edit.as_mut()
                    && edit.renaming.as_deref() == Some(e.name.as_str())
                {
                    let r = ui.add_sized(
                        [width - 8.0, ROW_H],
                        egui::TextEdit::singleline(&mut edit.text),
                    );
                    if edit.focus {
                        r.request_focus();
                        edit.focus = false;
                    }
                    continue;
                }
                let (rect, resp) = ui.allocate_exact_size(vec2(width, ROW_H), Sense::click());
                let selected = st.selection.contains(&e.name);
                if selected {
                    ui.painter().rect_filled(rect, 0.0, t.selected());
                } else if resp.hovered() {
                    ui.painter().rect_filled(rect, 0.0, t.hover);
                }
                let mut x = rect.left() + 6.0;
                // Type marker: folder icon or a small square for files.
                if e.is_dir {
                    super::icons::paint_fill(
                        ui.painter(),
                        egui::pos2(x + 6.0, rect.center().y),
                        super::icons::FOLDER,
                        13.0,
                        t.accent,
                    );
                } else {
                    ui.painter().rect_stroke(
                        egui::Rect::from_center_size(
                            egui::pos2(x + 6.0, rect.center().y),
                            vec2(8.0, 10.0),
                        ),
                        1.0,
                        egui::Stroke::new(1.0, t.text_dim),
                        egui::StrokeKind::Middle,
                    );
                }
                let mut name = e.name.clone();
                if e.is_link {
                    name.push_str(" →");
                }
                let fg = if e.name.starts_with('.') {
                    t.text_dim
                } else {
                    t.text
                };
                let shown = elide(ui, &name, &mono, name_w - 22.0);
                ui.painter().text(
                    egui::pos2(x + 16.0, rect.center().y),
                    Align2::LEFT_CENTER,
                    shown,
                    mono.clone(),
                    fg,
                );
                x += name_w;
                for col in cols.iter().skip(1) {
                    let w = col_w(*col);
                    let (text, align, at) = match col {
                        Col::Size => (
                            if e.is_dir {
                                String::new()
                            } else {
                                format_size(e.size)
                            },
                            Align2::RIGHT_CENTER,
                            egui::pos2(x + w - 4.0, rect.center().y),
                        ),
                        Col::Modified => (
                            fmt_time(e.mtime_ms),
                            Align2::LEFT_CENTER,
                            egui::pos2(x, rect.center().y),
                        ),
                        Col::Mode => (
                            e.mode.clone(),
                            Align2::LEFT_CENTER,
                            egui::pos2(x, rect.center().y),
                        ),
                        Col::Owner => (
                            e.owner.clone(),
                            Align2::LEFT_CENTER,
                            egui::pos2(x, rect.center().y),
                        ),
                        Col::Name => (String::new(), Align2::LEFT_CENTER, rect.left_center()),
                    };
                    ui.painter()
                        .text(at, align, text, small.clone(), t.text_dim);
                    x += w;
                }
                if resp.double_clicked() {
                    open = Some(e.clone());
                } else if resp.clicked() {
                    let m = ui.input(|i| ClickMods {
                        toggle: i.modifiers.command,
                        range: i.modifiers.shift,
                    });
                    select_click(&mut st.selection, &mut st.anchor, &order, &e.name, m);
                }
                if resp.secondary_clicked() {
                    context_targets(&mut st.selection, &e.name);
                }
                let name_c = e.name.clone();
                let is_dir = e.is_dir;
                let multi = st.selection.len() > 1;
                resp.context_menu(|ui| {
                    let mut item =
                        |ui: &mut egui::Ui, label: &str, key: &'static str, enabled: bool| {
                            if ui.add_enabled(enabled, egui::Button::new(label)).clicked() {
                                menu_action = Some((name_c.clone(), key));
                                ui.close();
                            }
                        };
                    item(ui, if is_dir { "Open" } else { "Download" }, "open", !multi);
                    item(ui, "Download…", "download", true);
                    ui.separator();
                    item(ui, "Rename (F2)", "rename", !multi);
                    item(ui, "Copy path", "copy", !multi);
                    item(ui, "Delete… (Del)", "delete", true);
                    ui.separator();
                    item(ui, "Upload files…", "upload", true);
                    item(ui, "New folder", "mkdir", true);
                    item(ui, "Refresh (F5)", "refresh", true);
                    item(ui, "cd here in terminal", "cd", true);
                });
            }
            if let Some(m) = cap_message(total) {
                ui.label(egui::RichText::new(m).color(t.text_dim).size(11.0));
            }
        });
    ui.allocate_rect(list_rect, Sense::hover());

    if let Some((name, key)) = menu_action {
        let targets: Vec<String> = st.selection.iter().cloned().collect();
        match key {
            "open" => open = st.entries.iter().find(|e| e.name == name).cloned(),
            "download" => actions.push(Action::Download(targets)),
            "rename" => {
                st.edit = Some(InlineEdit {
                    renaming: Some(name.clone()),
                    text: name,
                    focus: true,
                })
            }
            "copy" => actions.push(Action::CopyPath(st.full(&name))),
            "delete" => actions.push(Action::Delete(targets)),
            "upload" => actions.push(Action::UploadFiles),
            "mkdir" => {
                st.edit = Some(InlineEdit {
                    renaming: None,
                    text: "new-folder".into(),
                    focus: true,
                })
            }
            "refresh" => st.refresh(c),
            "cd" => actions.push(Action::CdHere(st.path.clone())),
            _ => {}
        }
    }
    if bg.clicked() {
        st.selection.clear();
    }
    // Files dropped from the OS go into the folder on show. (winit sends no
    // pointer position during an OS drag, so a per-row target is unreliable.)
    let dropped: Vec<std::path::PathBuf> = ui.input(|i| {
        i.raw
            .dropped_files
            .iter()
            .map(|f| f.path().to_path_buf())
            .filter(|p| !p.as_os_str().is_empty())
            .collect()
    });
    actions.extend(dropped_upload(&dropped, &st.path));

    if let Some(e) = open {
        if e.is_dir {
            let p = st.full(&e.name);
            st.navigate(c, p);
        } else {
            actions.push(Action::Download(vec![e.name.clone()]));
        }
    }

    // Inline edit commit / cancel.
    if let Some(edit) = st.edit.clone() {
        let (enter, esc) = ui.input(|i| (i.key_pressed(Key::Enter), i.key_pressed(Key::Escape)));
        if esc {
            st.edit = None;
        } else if enter {
            st.edit = None;
            let name = edit.text.trim().to_string();
            if !name.is_empty() && !name.contains(['/', '\\']) {
                let fs = c.fs.clone();
                let to = st.full(&name);
                match edit.renaming {
                    None => st.op(c, Some(name), async move { fs.mkdir(&to).await }),
                    Some(old) if old != name => {
                        let from = st.full(&old);
                        st.op(c, Some(name), async move { fs.rename(&from, &to).await })
                    }
                    Some(_) => {}
                }
            }
        }
    }

    // Keyboard (list focused = nothing else wants keys and pointer is over us).
    // Keyboard focus: a click in the list takes it, a click anywhere else
    // (terminal, sidebar, path box) gives it back.
    if ui.input(|i| i.pointer.any_pressed()) {
        let in_list = ui
            .input(|i| i.pointer.interact_pos())
            .is_some_and(|p| list_rect.contains(p));
        st.focused = in_list;
        if in_list {
            ui.ctx().memory_mut(|m| {
                if let Some(id) = m.focused() {
                    m.surrender_focus(id);
                }
            });
        }
    }
    if st.focused && !ui.ctx().egui_wants_keyboard_input() && st.edit.is_none() {
        let keys: Vec<(Key, egui::Modifiers)> = ui.input(|i| {
            i.events
                .iter()
                .filter_map(|e| match e {
                    egui::Event::Key {
                        key,
                        pressed: true,
                        modifiers,
                        ..
                    } => Some((*key, *modifiers)),
                    _ => None,
                })
                .collect()
        });
        for (key, m) in keys {
            match key {
                Key::Backspace => {
                    let p = parent(sep, &st.path);
                    st.navigate(c, p);
                }
                Key::ArrowLeft if m.alt => {
                    let p = parent(sep, &st.path);
                    st.navigate(c, p);
                }
                Key::F5 => st.refresh(c),
                Key::R if m.command => st.refresh(c),
                Key::A if m.command => st.selection = order.iter().map(|s| s.to_string()).collect(),
                Key::Delete if !st.selection.is_empty() => {
                    actions.push(Action::Delete(st.selection.iter().cloned().collect()))
                }
                Key::F2 if st.selection.len() == 1 => {
                    let n = st.selection.iter().next().cloned().unwrap_or_default();
                    st.edit = Some(InlineEdit {
                        renaming: Some(n.clone()),
                        text: n,
                        focus: true,
                    });
                }
                Key::Enter if st.selection.len() == 1 => {
                    let n = st.selection.iter().next().cloned().unwrap_or_default();
                    if let Some(e) = st.entries.iter().find(|e| e.name == n).cloned() {
                        if e.is_dir {
                            let p = st.full(&e.name);
                            st.navigate(c, p);
                        } else {
                            actions.push(Action::Download(vec![n]));
                        }
                    }
                }
                Key::ArrowDown | Key::ArrowUp if !order.is_empty() => {
                    let cur = st
                        .anchor
                        .as_deref()
                        .and_then(|a| order.iter().position(|n| *n == a));
                    let next = match (key, cur) {
                        (Key::ArrowDown, Some(i)) => (i + 1).min(order.len() - 1),
                        (Key::ArrowUp, Some(i)) => i.saturating_sub(1),
                        _ => 0,
                    };
                    select_click(
                        &mut st.selection,
                        &mut st.anchor,
                        &order,
                        order[next],
                        ClickMods {
                            toggle: false,
                            range: m.shift,
                        },
                    );
                    if !m.shift {
                        st.anchor = Some(order[next].to_string());
                    }
                }
                _ => {}
            }
        }
    }

    // Transfers.
    if !transfers.is_empty() {
        ui.separator();
        let active = transfers
            .iter()
            .filter(|r| r.outcome.is_none() && !r.cancelled)
            .count();
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(format!("TRANSFERS · {active} active"))
                    .size(10.5)
                    .color(t.text_dim),
            );
            if ui
                .add(
                    egui::Button::new(egui::RichText::new("clear finished").size(10.5))
                        .frame(false),
                )
                .clicked()
            {
                tcmds.push(TransferCmd::ClearFinished);
            }
        });
        for r in transfers.iter().rev().take(8) {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(if r.up { "↑" } else { "↓" }).color(t.text_dim));
                ui.label(egui::RichText::new(&r.name).size(11.0));
                ui.with_layout(
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| match (&r.outcome, r.cancelled) {
                        (_, true) => {
                            ui.label(
                                egui::RichText::new("cancelled")
                                    .size(10.5)
                                    .color(t.text_dim),
                            );
                        }
                        (Some(Ok(())), _) => {
                            ui.label(
                                egui::RichText::new(format_size(r.total))
                                    .size(10.5)
                                    .color(t.success),
                            );
                        }
                        (Some(Err(e)), _) => {
                            ui.label(egui::RichText::new("failed").size(10.5).color(t.danger))
                                .on_hover_text(e);
                        }
                        (None, _) => {
                            if crate::ui::kit::icon_button_sized(
                                ui,
                                crate::ui::icons::X,
                                "Cancel",
                                false,
                                true,
                                22.0,
                                &crate::ui::kit::tokens(ui),
                            )
                            .clicked()
                            {
                                tcmds.push(TransferCmd::Cancel(r.id));
                            }
                            let pct = (r.transferred * 100).checked_div(r.total).unwrap_or(0);
                            ui.label(
                                egui::RichText::new(format!("{pct}%"))
                                    .size(10.5)
                                    .color(t.text_dim),
                            );
                        }
                    },
                );
            });
        }
    }
    (actions, tcmds)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(name: &str, dir: bool, size: u64, mtime: i64) -> FileEntry {
        FileEntry {
            name: name.into(),
            is_dir: dir,
            is_link: false,
            size,
            mtime_ms: mtime,
            mode: String::new(),
            owner: String::new(),
        }
    }

    fn names(v: &[&FileEntry]) -> Vec<String> {
        v.iter().map(|e| e.name.clone()).collect()
    }

    #[test]
    fn sort_dirs_first_each_column() {
        let v = vec![
            e("b10", false, 5, 3),
            e("b2", false, 50, 1),
            e("zdir", true, 0, 2),
            e(".hidden", false, 1, 9),
        ];
        assert_eq!(
            names(&sorted(&v, (Col::Name, true), true)),
            vec!["zdir", ".hidden", "b2", "b10"]
        );
        assert_eq!(
            names(&sorted(&v, (Col::Name, false), true)),
            vec!["zdir", "b10", "b2", ".hidden"]
        );
        assert_eq!(
            names(&sorted(&v, (Col::Size, true), false)),
            vec!["zdir", "b10", "b2"]
        );
        assert_eq!(
            names(&sorted(&v, (Col::Modified, false), false)),
            vec!["zdir", "b10", "b2"]
        );
    }

    #[test]
    fn click_ctrl_shift_selection() {
        let order = ["a", "b", "c", "d"];
        let (mut sel, mut anchor) = (BTreeSet::new(), None);
        select_click(&mut sel, &mut anchor, &order, "b", ClickMods::default());
        select_click(
            &mut sel,
            &mut anchor,
            &order,
            "d",
            ClickMods {
                toggle: false,
                range: true,
            },
        );
        assert_eq!(sel.iter().cloned().collect::<Vec<_>>(), vec!["b", "c", "d"]);
        select_click(
            &mut sel,
            &mut anchor,
            &order,
            "c",
            ClickMods {
                toggle: true,
                range: false,
            },
        );
        assert_eq!(sel.iter().cloned().collect::<Vec<_>>(), vec!["b", "d"]);
        select_click(&mut sel, &mut anchor, &order, "a", ClickMods::default());
        assert_eq!(sel.iter().cloned().collect::<Vec<_>>(), vec!["a"]);
    }

    #[test]
    fn columns_by_width() {
        assert_eq!(visible_columns(250.0), vec![Col::Name, Col::Size]);
        assert_eq!(
            visible_columns(300.0),
            vec![Col::Name, Col::Size, Col::Modified]
        );
        assert_eq!(visible_columns(430.0).len(), 5);
    }

    #[test]
    fn context_targets_include_clicked_row() {
        let mut sel: BTreeSet<String> = ["a".to_string()].into_iter().collect();
        // Right-click outside the selection acts on the clicked row only.
        assert_eq!(context_targets(&mut sel, "b"), vec!["b"]);
        assert_eq!(sel.len(), 1);
        sel.insert("c".into());
        // Inside the selection: the whole selection.
        assert_eq!(context_targets(&mut sel, "c"), vec!["b", "c"]);
    }

    #[test]
    fn cap_message_for_large_dirs() {
        assert_eq!(cap_message(4000), None);
        assert_eq!(
            cap_message(10_000).as_deref(),
            Some("Showing 4,000 of 10,000 items")
        );
        assert_eq!(thousands(1_234_567), "1,234,567");
    }

    #[test]
    fn os_drops_upload_into_the_current_folder_without_a_pointer() {
        // During an OS drag winit reports no cursor position, so the drop must
        // not depend on it.
        let paths = vec![std::path::PathBuf::from("/tmp/a.cfg")];
        assert_eq!(
            dropped_upload(&paths, "/etc"),
            Some(Action::UploadPaths {
                dir: "/etc".into(),
                paths: paths.clone()
            })
        );
        assert_eq!(dropped_upload(&[], "/etc"), None);
    }

    #[test]
    fn times_are_formatted() {
        assert_eq!(fmt_time(0), "");
        assert_eq!(fmt_time(1_798_761_599_000), "2026-12-31 23:59");
    }
}
