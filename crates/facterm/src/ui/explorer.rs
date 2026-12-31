//! File explorer column (baseline §9.7): list, sort, select, navigate, and
//! file operations run in the background against the pane's file backend.

use crate::theme::{RADIUS_S, Tokens};
use crate::ui::sidebar::{HEADER_H, NOTE, ROW_H, elide, header_tools, paint_row, row_fill_rect};
use crate::ui::{icons, kit, tool_parts as parts};
use egui::{Align2, FontId, Key, Rect, Sense, vec2};
use facterm_core::files::{FileBackend, FileEntry, FsInfo, FsLabel, format_size, join, parent};
use facterm_core::library::natural_cmp;
use parking_lot::Mutex;
use std::collections::BTreeSet;
use std::sync::Arc;

pub const MAX_ROWS: usize = 4000;
/// Where the content of a row starts and ends, from the panel's edges.
const PAD: f32 = 14.0;
/// Where a name starts, after its icon.
const NAME_X: f32 = PAD + 24.0;
/// Most transfers listed under the files.
const MAX_TRANSFERS: usize = 8;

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
    /// The keyboard moved the selection: bring its row into view.
    reveal: bool,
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
            reveal: false,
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

/// The height of a transfer's row: one that runs has a progress bar.
fn transfer_h(r: &TransferRow) -> f32 {
    if r.outcome.is_none() && !r.cancelled {
        ROW_H + 8.0
    } else {
        ROW_H
    }
}

/// A one-line text field filling `rect`, outlined while it has the keyboard.
fn line_edit(ui: &mut egui::Ui, rect: Rect, text: &mut String, t: &Tokens) -> egui::Response {
    ui.painter().rect_filled(rect, RADIUS_S, t.field);
    let resp = ui.put(
        rect.shrink2(vec2(8.0, 0.0)),
        egui::TextEdit::singleline(text)
            .frame(egui::Frame::NONE)
            .margin(egui::Margin::ZERO)
            .align(Align2::LEFT_CENTER)
            .desired_width(rect.width() - 16.0)
            .font(FontId::proportional(kit::BODY)),
    );
    let line = if resp.has_focus() { t.ring() } else { t.border };
    kit::hairline(ui.painter(), rect, RADIUS_S, line);
    resp
}

/// The row that takes a new name, in the place of the file it names.
fn name_row(ui: &mut egui::Ui, width: f32, edit: &mut InlineEdit, t: &Tokens) {
    let (rect, _) = ui.allocate_exact_size(vec2(width, ROW_H), Sense::hover());
    let r = line_edit(ui, row_fill_rect(rect), &mut edit.text, t);
    let r = parts::named(r, "Name");
    if edit.focus {
        r.request_focus();
        edit.focus = false;
    }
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
    let small = FontId::proportional(NOTE);
    let font = FontId::proportional(kit::BODY);
    let width = ui.available_width();
    ui.spacing_mut().item_spacing.y = 0.0;

    // Header: what is shown, and what can be done with it.
    let (hdr, _) = ui.allocate_exact_size(vec2(width, HEADER_H + 4.0), Sense::hover());
    let has_sel = !st.selection.is_empty();
    let mut tools_left = hdr.right() - PAD;
    let mut tools_shown = 0.0;
    if st.info.is_some() {
        let eye = if st.show_hidden {
            (icons::EYE, "Hide dotfiles", true)
        } else {
            (icons::EYE_SLASH, "Show dotfiles", true)
        };
        let ([mkdir, upload, download, delete, cd, dot], shown) = header_tools(
            ui,
            hdr,
            has_sel,
            [
                (icons::FOLDER_PLUS, "New folder", true),
                (icons::UPLOAD, "Upload", true),
                (icons::DOWNLOAD, "Download the selection", has_sel),
                (icons::TRASH, "Delete the selection (Del)", has_sel),
                (
                    icons::TERMINAL,
                    "Change the terminal's folder to this one",
                    true,
                ),
                eye,
            ],
            t,
        );
        tools_shown = shown;
        if shown > 0.0 {
            tools_left = mkdir.rect.left() - 8.0;
        }
        if mkdir.clicked() {
            st.edit = Some(InlineEdit {
                renaming: None,
                text: "new-folder".into(),
                focus: true,
            });
        }
        egui::Popup::menu(&upload).show(|ui| {
            ui.set_min_width(200.0);
            if kit::menu_item(ui, Some(icons::FILE_TEXT), "Upload files…", None, t).clicked() {
                actions.push(Action::UploadFiles);
            }
            if kit::menu_item(ui, Some(icons::FOLDER), "Upload a folder…", None, t).clicked() {
                actions.push(Action::UploadFolder);
            }
        });
        if download.clicked() {
            actions.push(Action::Download(st.selection.iter().cloned().collect()));
        }
        if delete.clicked() {
            actions.push(Action::Delete(st.selection.iter().cloned().collect()));
        }
        if cd.clicked() {
            actions.push(Action::CdHere(st.path.clone()));
        }
        if dot.clicked() {
            st.show_hidden = !st.show_hidden;
        }
    }
    let title_font = kit::semibold(kit::BODY);
    let title_x = hdr.left() + PAD;
    let title = elide(ui, "Files", &title_font, tools_left - title_x);
    if title != "…" {
        let r = ui.painter().text(
            egui::pos2(title_x, hdr.center().y),
            Align2::LEFT_CENTER,
            title,
            title_font,
            t.text,
        );
        let kind = match st.info.as_ref().map(|i| i.label) {
            Some(FsLabel::Sftp) => "SFTP",
            Some(FsLabel::Local) => "Local",
            Some(FsLabel::Sim) => "Simulated",
            None if st.error.is_some() => "",
            None => "Opening…",
        };
        let note = match (&st.info, st.loading) {
            (None, _) => kind.to_string(),
            (Some(_), true) => format!("{kind} · loading…"),
            (Some(_), false) if st.entries.len() == 1 => format!("{kind} · 1 item"),
            (Some(_), false) => format!("{kind} · {} items", thousands(st.entries.len())),
        };
        // Half a word next to the buttons says nothing: all of it or none.
        let x = r.right() + 8.0;
        let note = ui.painter().layout_no_wrap(note, small.clone(), t.text_dim);
        if x + note.size().x <= tools_left || tools_shown == 0.0 {
            ui.painter().with_clip_rect(hdr).galley(
                egui::pos2(x, hdr.center().y - note.size().y / 2.0),
                note,
                t.text_dim,
            );
        }
    }
    if st.info.is_none() {
        if let Some(e) = &st.error {
            egui::Frame::new()
                .inner_margin(egui::Margin::symmetric(PAD as i8, 4))
                .show(ui, |ui| {
                    ui.add(
                        egui::Label::new(egui::RichText::new(e).size(kit::META).color(t.danger))
                            .wrap(),
                    );
                });
        }
        return (actions, tcmds);
    }

    // Path bar: up, home, the path, refresh.
    let sep = st.sep();
    let (bar, _) = ui.allocate_exact_size(vec2(width, 30.0), Sense::hover());
    let tool = |ui: &mut egui::Ui, x: f32, icon: char, label: &str| {
        let r = Rect::from_center_size(egui::pos2(x, bar.center().y), vec2(26.0, 26.0));
        let resp = ui.interact(r, ui.scope_id().with(("path-tool", label)), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
        kit::paint_icon_button(ui, r, &resp, icon, false, true, t);
        if resp.has_focus() {
            kit::hairline(ui.painter(), r, RADIUS_S, t.ring());
        }
        resp.on_hover_text(label).clicked()
    };
    if tool(
        ui,
        bar.left() + 20.0,
        icons::CARET_UP,
        "Parent folder (Backspace)",
    ) {
        let p = parent(sep, &st.path);
        st.navigate(c, p);
    }
    if tool(ui, bar.left() + 47.0, icons::HOUSE, "Home folder") {
        let h = st.info.as_ref().map(|i| i.home.clone()).unwrap_or_default();
        st.navigate(c, h);
    }
    let field = Rect::from_min_max(
        egui::pos2(bar.left() + 64.0, bar.top() + 1.0),
        egui::pos2(bar.right() - 36.0, bar.bottom() - 1.0),
    );
    let path_resp = parts::named(line_edit(ui, field, &mut st.path_input, t), "Folder");
    if tool(ui, bar.right() - 20.0, icons::REFRESH, "Refresh (F5)") {
        st.refresh(c);
    }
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

    if let Some(e) = &st.error {
        let mut close = false;
        egui::Frame::new()
            .inner_margin(egui::Margin {
                left: PAD as i8,
                right: 8,
                top: 6,
                bottom: 0,
            })
            .show(ui, |ui| {
                // The button comes first so that a long message wraps beside it.
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width(), 24.0),
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        let x =
                            kit::icon_button_sized(ui, icons::X, "Dismiss", false, true, 24.0, t);
                        close = x.clicked();
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            let text = egui::RichText::new(e).size(kit::META).color(t.danger);
                            ui.add(egui::Label::new(text).wrap());
                        });
                    },
                );
            });
        if close {
            st.error = None;
        }
    }

    // Column headers.
    let cols = visible_columns(width);
    let col_w = |col: Col| match col {
        Col::Name => 0.0,
        Col::Size => 68.0,
        Col::Modified => 116.0,
        Col::Mode => 88.0,
        Col::Owner => 56.0,
    };
    // Between a right-aligned size and the next column.
    let gap = if cols.len() > 2 { 12.0 } else { 0.0 };
    let fixed: f32 = cols.iter().map(|c| col_w(*c)).sum();
    let name_w = (width - fixed - 2.0 * PAD).max(60.0);
    let (hrow, _) = ui.allocate_exact_size(vec2(width, 28.0), Sense::hover());
    let mut x = hrow.left() + PAD;
    for col in &cols {
        let w = if *col == Col::Name {
            name_w
        } else {
            col_w(*col)
        };
        let r = Rect::from_min_size(egui::pos2(x, hrow.top()), vec2(w, hrow.height()));
        let resp = ui.interact(r, ui.scope_id().with(("col", *col as u8)), Sense::click());
        let label = match col {
            Col::Name => "Name",
            Col::Size => "Size",
            Col::Modified => "Modified (UTC)",
            Col::Mode => "Mode",
            Col::Owner => "Owner",
        };
        resp.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::Role::Button,
                true,
                format!("Sort by {}", label.to_lowercase()),
            )
        });
        let sorted_by = st.sort.0 == *col;
        let color = if sorted_by || resp.hovered() || resp.has_focus() {
            t.text
        } else {
            t.text_dim
        };
        let (align, at) = if *col == Col::Size {
            (Align2::RIGHT_CENTER, r.right_center() - vec2(gap, 0.0))
        } else {
            (Align2::LEFT_CENTER, r.left_center())
        };
        let drawn = ui.painter().text(at, align, label, small.clone(), color);
        if sorted_by {
            let caret = if st.sort.1 {
                icons::CARET_UP
            } else {
                icons::CARET_DOWN
            };
            let x = if *col == Col::Size {
                drawn.left() - 8.0
            } else {
                drawn.right() + 8.0
            };
            icons::paint(
                ui.painter(),
                egui::pos2(x, drawn.center().y),
                caret,
                10.0,
                t.text_dim,
            );
        }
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
        HEADER_H
            + 6.0
            + transfers
                .iter()
                .rev()
                .take(MAX_TRANSFERS)
                .map(transfer_h)
                .sum::<f32>()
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
    let reveal = std::mem::take(&mut st.reveal);
    egui::ScrollArea::vertical()
        .id_salt("files-list")
        .auto_shrink([false, false])
        .show(&mut child, |ui| {
            if let Some(edit) = st.edit.as_mut()
                && edit.renaming.is_none()
            {
                name_row(ui, width, edit, t);
            }
            if rows.is_empty() && !st.loading && st.edit.is_none() {
                let text = if st.entries.is_empty() {
                    "This folder is empty."
                } else {
                    "Only dotfiles here, and they are hidden."
                };
                let (r, _) = ui.allocate_exact_size(vec2(width, ROW_H), Sense::hover());
                ui.painter().text(
                    r.left_center() + vec2(PAD, 0.0),
                    Align2::LEFT_CENTER,
                    text,
                    FontId::proportional(kit::META),
                    t.text_dim,
                );
            }
            for e in rows.iter().take(MAX_ROWS) {
                if let Some(edit) = st.edit.as_mut()
                    && edit.renaming.as_deref() == Some(e.name.as_str())
                {
                    name_row(ui, width, edit, t);
                    continue;
                }
                let (rect, resp) = ui.allocate_exact_size(vec2(width, ROW_H), Sense::click());
                let selected = st.selection.contains(&e.name);
                resp.widget_info(|| {
                    egui::WidgetInfo::selected(egui::Role::Button, true, selected, &e.name)
                });
                // The keyboard is on one row, even when several are selected.
                let current = selected
                    && (st.selection.len() == 1 || st.anchor.as_deref() == Some(e.name.as_str()));
                if current && reveal {
                    resp.scroll_to_me(None);
                }
                if !ui.is_rect_visible(rect) {
                    continue;
                }
                let focused = (current && st.focused) || resp.has_focus();
                paint_row(ui, rect, selected, resp.hovered(), focused, t);
                let mut x = rect.left() + PAD;
                icons::paint(
                    ui.painter(),
                    egui::pos2(x + 8.0, rect.center().y),
                    if e.is_dir {
                        icons::FOLDER
                    } else {
                        icons::FILE_TEXT
                    },
                    15.0,
                    t.text_dim,
                );
                let mut name = e.name.clone();
                if e.is_link {
                    name.push_str(" →");
                }
                let fg = if e.name.starts_with('.') {
                    t.text_dim
                } else {
                    t.text
                };
                let shown = elide(ui, &name, &font, name_w - (NAME_X - PAD) - 8.0);
                ui.painter().text(
                    egui::pos2(rect.left() + NAME_X, rect.center().y),
                    Align2::LEFT_CENTER,
                    shown,
                    font.clone(),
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
                            egui::pos2(x + w - gap, rect.center().y),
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
                            elide(ui, &e.owner, &small, w),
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
                    ui.set_min_width(210.0);
                    let mut item = |ui: &mut egui::Ui,
                                    icon: char,
                                    label: &str,
                                    shortcut: Option<&str>,
                                    key: &'static str,
                                    enabled: bool| {
                        ui.add_enabled_ui(enabled, |ui| {
                            if kit::menu_item(ui, Some(icon), label, shortcut, t).clicked() {
                                menu_action = Some((name_c.clone(), key));
                            }
                        });
                    };
                    if is_dir {
                        item(ui, icons::FOLDER, "Open", Some("Enter"), "open", !multi);
                    }
                    item(ui, icons::DOWNLOAD, "Download…", None, "download", true);
                    ui.separator();
                    item(ui, icons::PENCIL, "Rename", Some("F2"), "rename", !multi);
                    item(ui, icons::COPY, "Copy path", None, "copy", !multi);
                    item(ui, icons::TRASH, "Delete…", Some("Delete"), "delete", true);
                    ui.separator();
                    item(ui, icons::UPLOAD, "Upload files…", None, "upload", true);
                    item(ui, icons::FOLDER_PLUS, "New folder", None, "mkdir", true);
                    item(ui, icons::REFRESH, "Refresh", Some("F5"), "refresh", true);
                    item(
                        ui,
                        icons::TERMINAL,
                        "Go to this folder in the terminal",
                        None,
                        "cd",
                        true,
                    );
                });
            }
            if let Some(m) = cap_message(total) {
                let (r, _) = ui.allocate_exact_size(vec2(width, ROW_H), Sense::hover());
                ui.painter().text(
                    r.left_center() + vec2(PAD, 0.0),
                    Align2::LEFT_CENTER,
                    m,
                    FontId::proportional(kit::META),
                    t.text_dim,
                );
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
    if st.focused && kit::keys_free(ui) && st.edit.is_none() {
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
                    st.reveal = true;
                }
                _ => {}
            }
        }
    }

    if !transfers.is_empty() {
        tcmds = transfers_list(ui, transfers, t);
    }
    (actions, tcmds)
}

/// The uploads and downloads under the file list, newest first.
fn transfers_list(ui: &mut egui::Ui, transfers: &[TransferRow], t: &Tokens) -> Vec<TransferCmd> {
    let mut out = Vec::new();
    let width = ui.available_width();
    let small = FontId::proportional(NOTE);
    let active = transfers
        .iter()
        .filter(|r| r.outcome.is_none() && !r.cancelled)
        .count();
    let (hdr, _) = ui.allocate_exact_size(vec2(width, HEADER_H), Sense::hover());
    let title = ui.painter().text(
        hdr.left_center() + vec2(PAD, 0.0),
        Align2::LEFT_CENTER,
        "Transfers",
        kit::semibold(kit::META),
        t.text,
    );
    if active > 0 {
        ui.painter().text(
            egui::pos2(title.right() + 8.0, hdr.center().y),
            Align2::LEFT_CENTER,
            format!("{active} active"),
            small.clone(),
            t.text_dim,
        );
    }
    if active < transfers.len() {
        let galley =
            ui.painter()
                .layout_no_wrap("Clear finished".into(), small.clone(), t.text_dim);
        let r = Rect::from_center_size(
            egui::pos2(hdr.right() - PAD - galley.size().x / 2.0, hdr.center().y),
            galley.size() + vec2(12.0, 8.0),
        );
        let resp = ui.interact(r, ui.scope_id().with("clear-finished"), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Clear finished"));
        let color = if resp.hovered() { t.text } else { t.text_dim };
        if resp.hovered() {
            ui.painter().rect_filled(r, RADIUS_S, t.selected());
        }
        if resp.has_focus() {
            kit::hairline(ui.painter(), r, RADIUS_S, t.ring());
        }
        ui.painter().galley_with_override_text_color(
            r.center() - galley.size() / 2.0,
            galley,
            color,
        );
        if resp.clicked() {
            out.push(TransferCmd::ClearFinished);
        }
    }
    for r in transfers.iter().rev().take(MAX_TRANSFERS) {
        if transfer_row(ui, width, r, t) {
            out.push(TransferCmd::Cancel(r.id));
        }
    }
    out
}

/// One upload or download. True when its cancel button was clicked.
fn transfer_row(ui: &mut egui::Ui, width: f32, r: &TransferRow, t: &Tokens) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(width, transfer_h(r)), Sense::hover());
    let line = Rect::from_min_size(rect.min, vec2(width, ROW_H));
    let mid = line.center().y;
    let small = FontId::proportional(NOTE);
    let mut right = line.right() - PAD;
    let mut cancel = false;
    let (note, color) = match (&r.outcome, r.cancelled) {
        (_, true) => ("Cancelled".to_string(), t.text_dim),
        (Some(Ok(())), _) => (format_size(r.total), t.text_dim),
        (Some(Err(e)), _) => {
            resp.on_hover_text(e);
            ("Failed".to_string(), t.danger)
        }
        (None, _) => {
            let b = Rect::from_center_size(egui::pos2(right - 6.0, mid), vec2(22.0, 22.0));
            let x = ui.interact(b, ui.scope_id().with(("cancel", r.id)), Sense::click());
            let label = format!("Cancel {}", r.name);
            x.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
            kit::paint_icon_button(ui, b, &x, icons::X, false, true, t);
            if x.has_focus() {
                kit::hairline(ui.painter(), b, RADIUS_S, t.ring());
            }
            cancel = x.on_hover_text("Cancel").clicked();
            right = b.left() - 6.0;
            let done = if r.total == 0 {
                0.0
            } else {
                (r.transferred as f32 / r.total as f32).min(1.0)
            };
            let track = Rect::from_min_max(
                egui::pos2(rect.left() + PAD, line.bottom()),
                egui::pos2(rect.right() - PAD, line.bottom() + 3.0),
            );
            ui.painter().rect_filled(track, 1.5, t.selected());
            if done > 0.0 {
                let bar =
                    Rect::from_min_size(track.min, vec2((track.width() * done).max(3.0), 3.0));
                ui.painter().rect_filled(bar, 1.5, t.accent);
            }
            (format!("{}%", (done * 100.0) as u32), t.text_dim)
        }
    };
    icons::paint(
        ui.painter(),
        egui::pos2(line.left() + PAD + 8.0, mid),
        if r.up { icons::UPLOAD } else { icons::DOWNLOAD },
        15.0,
        t.text_dim,
    );
    let note = ui.painter().text(
        egui::pos2(right, mid),
        Align2::RIGHT_CENTER,
        note,
        small,
        color,
    );
    let font = FontId::proportional(kit::META);
    let x = line.left() + NAME_X;
    let name = elide(ui, &r.name, &font, note.left() - 8.0 - x);
    ui.painter()
        .text(egui::pos2(x, mid), Align2::LEFT_CENTER, name, font, t.text);
    cancel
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

    fn transfer(id: u64, name: &str, outcome: Option<Result<(), String>>) -> TransferRow {
        TransferRow {
            id,
            name: name.into(),
            up: id.is_multiple_of(2),
            transferred: 340,
            total: 1000,
            outcome,
            cancelled: false,
        }
    }

    #[test]
    fn a_transfer_can_be_cancelled_and_finished_ones_cleared() {
        use egui_kittest::kittest::Queryable;
        let out = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let seen = out.clone();
        let mut fonts = false;
        let mut h = egui_kittest::Harness::new_ui(move |ui| {
            if !std::mem::replace(&mut fonts, true) {
                crate::fonts::install_fonts(ui.ctx());
                return;
            }
            let rows = [
                transfer(1, "a.cfg", Some(Ok(()))),
                transfer(2, "b.cfg", None),
            ];
            let cmds = transfers_list(ui, &rows, &crate::theme::DARK);
            seen.borrow_mut().extend(cmds);
        });
        h.run_steps(2);
        h.get_by_label("Cancel b.cfg").click();
        h.run_steps(2);
        assert!(matches!(out.borrow()[..], [TransferCmd::Cancel(2)]));
        h.get_by_label("Clear finished").click();
        h.run_steps(2);
        assert!(matches!(out.borrow()[..], [_, TransferCmd::ClearFinished]));
    }
}
