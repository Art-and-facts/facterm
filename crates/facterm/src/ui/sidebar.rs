//! Sessions sidebar: search, folder tree, drag and drop, keyboard, menus
//! (baseline §9.4).

use crate::session::PaneStatus;
use crate::theme::Tokens;
use egui::{Align2, FontFamily, FontId, Key, Sense, vec2};
use facterm_core::library::{Library, folder_ancestors, matches_filter, natural_cmp};
use facterm_core::profile::{SessionKind, SessionProfile};
use std::collections::{BTreeSet, HashMap};

pub const HEADER_H: f32 = 32.0;
pub const ROW_H: f32 = 28.0;
pub const FOOTER_H: f32 = 24.0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    Folder {
        path: String,
        name: String,
        depth: usize,
        count: usize,
        open: bool,
    },
    Session {
        id: String,
        depth: usize,
    },
}

impl Row {
    pub fn depth(&self) -> usize {
        match self {
            Row::Folder { depth, .. } | Row::Session { depth, .. } => *depth,
        }
    }
}

/// The hover / selection fill of a row: inset, so it reads as a rounded pill.
pub fn row_fill_rect(row: egui::Rect) -> egui::Rect {
    row.shrink2(vec2(6.0, 1.0))
}

fn parent_of(path: &str) -> &str {
    path.rsplit_once('/').map(|(p, _)| p).unwrap_or("")
}

fn leaf_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// The visible rows: folders (sorted) then sessions (sorted) at each level.
/// While filtering, folders without matches are hidden and all are open.
pub fn rows(lib: &Library, filter: &str, expanded: Option<&BTreeSet<String>>) -> Vec<Row> {
    let filtering = !filter.trim().is_empty();
    let matching: Vec<&SessionProfile> = lib
        .profiles
        .iter()
        .filter(|p| !filtering || matches_filter(p, filter))
        .collect();
    let mut folders: BTreeSet<String> = lib.folders.iter().cloned().collect();
    for p in &lib.profiles {
        folders.extend(folder_ancestors(&p.folder));
    }
    let count = |f: &str| {
        let prefix = format!("{f}/");
        matching
            .iter()
            .filter(|p| p.folder == f || p.folder.starts_with(&prefix))
            .count()
    };
    let mut out = Vec::new();
    #[allow(clippy::too_many_arguments)]
    fn walk(
        out: &mut Vec<Row>,
        parent: &str,
        depth: usize,
        folders: &BTreeSet<String>,
        matching: &[&SessionProfile],
        count: &dyn Fn(&str) -> usize,
        filtering: bool,
        expanded: Option<&BTreeSet<String>>,
    ) {
        let mut children: Vec<&String> = folders
            .iter()
            .filter(|f| parent_of(f) == parent && !f.is_empty())
            .collect();
        children.sort_by(|a, b| natural_cmp(leaf_name(a), leaf_name(b)));
        for f in children {
            let n = count(f);
            if filtering && n == 0 {
                continue;
            }
            let open = filtering || expanded.is_none_or(|e| e.contains(f.as_str()));
            out.push(Row::Folder {
                path: f.clone(),
                name: leaf_name(f).to_string(),
                depth,
                count: n,
                open,
            });
            if open {
                walk(
                    out,
                    f,
                    depth + 1,
                    folders,
                    matching,
                    count,
                    filtering,
                    expanded,
                );
            }
        }
        let mut sessions: Vec<&&SessionProfile> =
            matching.iter().filter(|p| p.folder == parent).collect();
        sessions.sort_by(|a, b| natural_cmp(&a.name, &b.name));
        for p in sessions {
            out.push(Row::Session {
                id: p.id.clone(),
                depth,
            });
        }
    }
    walk(
        &mut out, "", 0, &folders, &matching, &count, filtering, expanded,
    );
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Nav {
    None,
    Expand(String),
    Collapse(String),
    Open { id: String, split: bool },
    Edit(String),
    Delete(String),
    FocusSearch,
}

/// The list's keyboard behaviour (baseline §9.4 key table).
pub fn key_nav(
    rows: &[Row],
    sel: Option<usize>,
    key: Key,
    alt_or_shift: bool,
) -> (Option<usize>, Nav) {
    if rows.is_empty() {
        return (
            None,
            if key == Key::Slash {
                Nav::FocusSearch
            } else {
                Nav::None
            },
        );
    }
    let last = rows.len() - 1;
    let cur = sel.map(|s| s.min(last));
    let down = Some(cur.map_or(0, |c| (c + 1).min(last)));
    match key {
        Key::ArrowDown => (down, Nav::None),
        Key::ArrowUp => (Some(cur.map_or(0, |c| c.saturating_sub(1))), Nav::None),
        Key::Home => (Some(0), Nav::None),
        Key::End => (Some(last), Nav::None),
        Key::Slash => (cur, Nav::FocusSearch),
        _ => {
            let Some(c) = cur else {
                return (None, Nav::None);
            };
            match (&rows[c], key) {
                (
                    Row::Folder {
                        path, open: false, ..
                    },
                    Key::ArrowRight,
                ) => (Some(c), Nav::Expand(path.clone())),
                (_, Key::ArrowRight) => (down, Nav::None),
                (
                    Row::Folder {
                        path, open: true, ..
                    },
                    Key::ArrowLeft,
                ) => (Some(c), Nav::Collapse(path.clone())),
                (r, Key::ArrowLeft) => {
                    let d = r.depth();
                    let parent = rows[..c]
                        .iter()
                        .rposition(|x| matches!(x, Row::Folder { depth, .. } if *depth < d));
                    (parent.or(Some(c)), Nav::None)
                }
                (Row::Folder { path, open, .. }, Key::Enter) => (
                    Some(c),
                    if *open {
                        Nav::Collapse(path.clone())
                    } else {
                        Nav::Expand(path.clone())
                    },
                ),
                (Row::Session { id, .. }, Key::Enter) => (
                    Some(c),
                    Nav::Open {
                        id: id.clone(),
                        split: alt_or_shift,
                    },
                ),
                (Row::Session { id, .. }, Key::F2) => (Some(c), Nav::Edit(id.clone())),
                (Row::Session { id, .. }, Key::Delete | Key::Backspace) => {
                    (Some(c), Nav::Delete(id.clone()))
                }
                _ => (Some(c), Nav::None),
            }
        }
    }
}

/// Panes that are connected or connecting.
pub fn open_count(statuses: impl IntoIterator<Item = PaneStatus>) -> usize {
    statuses
        .into_iter()
        .filter(|s| matches!(s, PaneStatus::Connected | PaneStatus::Connecting))
        .count()
}

/// Best status across a profile's panes: connected > connecting > error > other.
pub fn best_status(a: Option<&PaneStatus>, b: &PaneStatus) -> PaneStatus {
    fn rank(s: &PaneStatus) -> u8 {
        match s {
            PaneStatus::Connected => 3,
            PaneStatus::Connecting => 2,
            PaneStatus::Error(_) => 1,
            _ => 0,
        }
    }
    match a {
        Some(a) if rank(a) >= rank(b) => a.clone(),
        _ => b.clone(),
    }
}

// ------------------------------------------------------------------ drawing

/// Payload while a session row is dragged.
#[derive(Debug, Clone)]
pub struct SessionDrag(pub String);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Open(String),
    OpenSplit(String, facterm_core::layout::SplitDir),
    Edit(String),
    Duplicate(String),
    Delete(String),
    NewSession {
        folder: String,
    },
    NewFolder {
        parent: String,
    },
    RenameFolder(String),
    DeleteFolder(String),
    Move {
        id: String,
        folder: String,
    },
    ExpandedChanged,
    /// Close the sidebar.
    Hide,
}

#[derive(Default)]
pub struct SidebarState {
    pub filter: String,
    /// Selected row, by identity (survives re-sorting).
    selected: Option<Row>,
    pub focus_search: bool,
    list_has_focus: bool,
}

pub struct SidebarView<'a> {
    pub lib: &'a Library,
    pub statuses: &'a HashMap<String, PaneStatus>,
    /// Profile id of the active pane, when connected or connecting.
    pub active: Option<&'a str>,
    pub open_panes: usize,
    pub t: &'a Tokens,
    /// Drawn inside the Hosts screen, which has its own header and search.
    pub embedded: bool,
}

impl SidebarState {
    /// Select the first visible row and give the list the keyboard.
    pub fn focus_first(&mut self, lib: &Library, expanded: &Option<Vec<String>>) {
        self.selected = rows(lib, &self.filter, expanded_set(expanded).as_ref())
            .first()
            .cloned();
        self.list_has_focus = true;
    }

    /// True while the session list (not the search box) owns the keyboard.
    pub fn has_focus(&self) -> bool {
        self.list_has_focus
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        v: &SidebarView,
        expanded: &mut Option<Vec<String>>,
    ) -> Vec<Action> {
        let t = v.t;
        let mut actions = Vec::new();
        let small = FontId::new(10.5, FontFamily::Proportional);
        let font = FontId::new(12.5, FontFamily::Proportional);

        if !v.embedded {
            // Header.
            let (hdr, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), HEADER_H + 4.0), Sense::hover());
            ui.painter().text(
                hdr.left_center() + vec2(14.0, 0.0),
                Align2::LEFT_CENTER,
                "HOSTS",
                FontId::new(
                    10.5,
                    FontFamily::Name(crate::fonts::FAMILY_UI_SEMIBOLD.into()),
                ),
                t.text_dim,
            );
            let btn = |x: f32, icon: char, tip: &str| {
                let r =
                    egui::Rect::from_center_size(egui::pos2(x, hdr.center().y), vec2(26.0, 26.0));
                let resp = ui.interact(r, ui.scope_id().with(("hdr", tip)), Sense::click());
                super::kit::paint_icon_button(ui, r, &resp, icon, false, true, t);
                resp.on_hover_text(tip).clicked()
            };
            if btn(hdr.right() - 20.0, super::icons::SIDEBAR, "Hide sidebar") {
                actions.push(Action::Hide);
            }
            if btn(hdr.right() - 48.0, super::icons::PLUS, "New session") {
                actions.push(Action::NewSession {
                    folder: String::new(),
                });
            }
            if btn(hdr.right() - 76.0, super::icons::FOLDER_PLUS, "New folder") {
                actions.push(Action::NewFolder {
                    parent: String::new(),
                });
            }
        }

        let mut search_focused = false;
        // Search.
        let rows_now = rows(v.lib, &self.filter, expanded_set(expanded).as_ref());
        if !v.embedded {
            let search = ui
                .horizontal(|ui| {
                    ui.add_space(10.0);
                    let mut inner =
                        ui.new_child(egui::UiBuilder::new().max_rect(egui::Rect::from_min_size(
                            ui.cursor().min,
                            vec2(ui.available_width() - 10.0, 30.0),
                        )));
                    let r = super::kit::search_field(
                        &mut inner,
                        &mut self.filter,
                        "Filter",
                        egui::Id::unique("session-search"),
                        t,
                    );
                    ui.allocate_space(vec2(ui.available_width() - 10.0, 30.0));
                    r
                })
                .inner;
            if self.focus_search {
                search.request_focus();
                self.focus_search = false;
            }
            search_focused = search.has_focus();
            if search.has_focus() {
                let (esc, down, enter) = ui.input(|i| {
                    (
                        i.key_pressed(Key::Escape),
                        i.key_pressed(Key::ArrowDown),
                        i.key_pressed(Key::Enter),
                    )
                });
                if esc {
                    self.filter.clear();
                }
                if down || enter {
                    let visible = rows(v.lib, &self.filter, expanded_set(expanded).as_ref());
                    self.selected = visible.first().cloned();
                    search.surrender_focus();
                    self.list_has_focus = true;
                    let sessions: Vec<&Row> = visible
                        .iter()
                        .filter(|r| matches!(r, Row::Session { .. }))
                        .collect();
                    if enter
                        && sessions.len() == 1
                        && let Row::Session { id, .. } = sessions[0]
                    {
                        actions.push(Action::Open(id.clone()));
                    }
                }
            } else if search.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                // Enter in an empty search box: nothing to do.
            }
        }
        ui.add_space(4.0);
        let rows_now = if self.filter.is_empty() {
            rows_now
        } else {
            rows(v.lib, &self.filter, expanded_set(expanded).as_ref())
        };

        // List.
        let footer_h = if v.embedded { 0.0 } else { FOOTER_H };
        let list_h = (ui.available_height() - footer_h).max(0.0);
        let list_rect =
            egui::Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), list_h));
        let list_resp = ui.interact(list_rect, ui.scope_id().with("list-bg"), Sense::click());
        let mut toggle: Option<String> = None;
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(list_rect));
        egui::ScrollArea::vertical()
            .id_salt("sessions-list")
            .auto_shrink([false, false])
            .show(&mut child, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                if rows_now.is_empty() {
                    ui.add_space(12.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.add_space(10.0);
                        ui.label(
                            egui::RichText::new(if self.filter.is_empty() {
                                "No saved sessions yet. Use + to add an SSH host or a local shell."
                            } else {
                                "No sessions match."
                            })
                            .color(t.text_dim)
                            .size(11.5),
                        );
                    });
                }
                for row in &rows_now {
                    let (rect, resp) = ui.allocate_exact_size(
                        vec2(ui.available_width(), ROW_H),
                        Sense::click_and_drag(),
                    );
                    let selected = self.selected.as_ref() == Some(row);
                    match row {
                        Row::Folder {
                            path,
                            name,
                            depth,
                            count,
                            open,
                        } => {
                            let hovering_drop = resp.dnd_hover_payload::<SessionDrag>().is_some();
                            let fill = row_fill_rect(rect);
                            let r = crate::theme::RADIUS_S;
                            if hovering_drop {
                                ui.painter().rect_filled(fill, r, t.accent.gamma_multiply(0.25));
                                ui.painter().rect_stroke(
                                    fill,
                                    r,
                                    egui::Stroke::new(1.0, t.accent),
                                    egui::StrokeKind::Inside,
                                );
                            } else if selected {
                                ui.painter().rect_filled(fill, r, t.selected());
                            } else if resp.hovered() {
                                ui.painter().rect_filled(fill, r, t.hover);
                            }
                            let x = rect.left() + 12.0 + *depth as f32 * 16.0;
                            super::icons::paint(
                                ui.painter(),
                                egui::pos2(x + 4.0, rect.center().y),
                                if *open { super::icons::CARET_DOWN } else { super::icons::CARET_RIGHT },
                                11.0,
                                t.text_dim,
                            );
                            super::icons::paint_fill(
                                ui.painter(),
                                egui::pos2(x + 20.0, rect.center().y),
                                super::icons::FOLDER,
                                14.0,
                                t.accent.gamma_multiply(0.85),
                            );
                            ui.painter().text(
                                egui::pos2(x + 32.0, rect.center().y),
                                Align2::LEFT_CENTER,
                                name,
                                font.clone(),
                                t.text,
                            );
                            ui.painter().text(
                                rect.right_center() - vec2(14.0, 0.0),
                                Align2::RIGHT_CENTER,
                                count.to_string(),
                                small.clone(),
                                t.text_dim,
                            );
                            if let Some(d) = resp.dnd_release_payload::<SessionDrag>() {
                                actions.push(Action::Move {
                                    id: d.0.clone(),
                                    folder: path.clone(),
                                });
                                if !open {
                                    toggle = Some(path.clone());
                                }
                            }
                            if resp.clicked() {
                                self.selected = Some(row.clone());
                                self.list_has_focus = true;
                                toggle = Some(path.clone());
                            }
                            let path_c = path.clone();
                            resp.context_menu(|ui| {
                                use super::{icons as ic, kit::menu_item};
                                if menu_item(ui, Some(ic::PLUS), "New session here…", None, t).clicked() {
                                    actions.push(Action::NewSession {
                                        folder: path_c.clone(),
                                    });
                                }
                                if menu_item(ui, Some(ic::FOLDER_PLUS), "New subfolder…", None, t).clicked() {
                                    actions.push(Action::NewFolder {
                                        parent: path_c.clone(),
                                    });
                                }
                                if menu_item(ui, Some(ic::PENCIL), "Rename…", Some("F2"), t).clicked() {
                                    actions.push(Action::RenameFolder(path_c.clone()));
                                }
                                ui.separator();
                                if menu_item(ui, Some(ic::TRASH), "Delete folder…", None, t).clicked() {
                                    actions.push(Action::DeleteFolder(path_c.clone()));
                                }
                            });
                        }
                        Row::Session { id, depth } => {
                            let Some(p) = v.lib.get(id) else { continue };
                            let active = v.active == Some(id.as_str());
                            let fill = row_fill_rect(rect);
                            if selected || active {
                                ui.painter().rect_filled(fill, crate::theme::RADIUS_S, t.selected());
                            } else if resp.hovered() {
                                ui.painter().rect_filled(fill, crate::theme::RADIUS_S, t.hover);
                            }
                            if let Some(c) = p.color {
                                let [r, g, b] = c.rgb();
                                ui.painter().rect_filled(
                                    egui::Rect::from_min_max(
                                        egui::pos2(fill.left() + 3.0, fill.top() + 6.0),
                                        egui::pos2(fill.left() + 6.0, fill.bottom() - 6.0),
                                    ),
                                    1.5,
                                    egui::Color32::from_rgb(r, g, b),
                                );
                            }
                            let x = rect.left() + 12.0 + *depth as f32 * 16.0 + 14.0;
                            super::icons::paint(
                                ui.painter(),
                                egui::pos2(x + 4.0, rect.center().y),
                                super::icons::for_kind(&p.kind),
                                14.0,
                                if active { t.accent } else { t.text_dim },
                            );
                            if let Some(st) = v.statuses.get(id)
                                && !matches!(st, PaneStatus::Idle | PaneStatus::Closed)
                            {
                                let c = egui::pos2(x + 9.0, rect.center().y + 5.0);
                                let ring = if selected || active {
                                    t.surface
                                } else if resp.hovered() {
                                    t.hover
                                } else {
                                    t.surface
                                };
                                ui.painter().circle_filled(c, 5.0, ring);
                                super::kit::status_dot(ui.painter(), c, Some(st), t);
                            }
                            let x = x + 8.0;
                            let (badge, badge_color) = match &p.kind {
                                SessionKind::Ssh(s) => (s.host.clone(), t.text_dim),
                                SessionKind::Telnet(s) => (s.host.clone(), t.text_dim),
                                SessionKind::Serial(s) => (
                                    s.port.clone().unwrap_or_else(|| "serial".into()),
                                    t.text_dim,
                                ),
                                SessionKind::Local { .. } => ("local".to_string(), t.text_dim),
                                SessionKind::Sim { .. } => ("sim".to_string(), t.warning),
                                SessionKind::Rdp(r) => (r.host.clone(), t.text_dim),
                                SessionKind::Vnc(v) => (v.host.clone(), t.text_dim),
                                SessionKind::Web(_) => ("web".to_string(), t.text_dim),
                                SessionKind::Unsupported { kind_name, .. } => {
                                    (kind_name.clone(), t.text_dim.gamma_multiply(0.6))
                                }
                            };
                            let badge_w = ui.fonts_mut(|f| {
                                f.layout_no_wrap(badge.clone(), small.clone(), badge_color)
                                    .size()
                                    .x
                            });
                            let name_max = (rect.right() - 14.0 - badge_w - 8.0) - (x + 12.0);
                            let name = elide(ui, &p.name, &font, name_max);
                            ui.painter().text(
                                egui::pos2(x + 12.0, rect.center().y),
                                Align2::LEFT_CENTER,
                                name,
                                font.clone(),
                                t.text,
                            );
                            ui.painter().text(
                                rect.right_center() - vec2(14.0, 0.0),
                                Align2::RIGHT_CENTER,
                                badge,
                                small.clone(),
                                badge_color,
                            );
                            resp.dnd_set_drag_payload(SessionDrag(id.clone()));
                            if resp.double_clicked() {
                                actions.push(Action::Open(id.clone()));
                            } else if resp.clicked() {
                                self.selected = Some(row.clone());
                                self.list_has_focus = true;
                            }
                            let tip = match &p.kind {
                                SessionKind::Ssh(s) => {
                                    format!("{}\n{}@{}:{}", p.name, s.username, s.host, s.port)
                                }
                                SessionKind::Telnet(s) => {
                                    format!("{}\ntelnet {}:{}", p.name, s.host, s.port)
                                }
                                SessionKind::Serial(s) => format!(
                                    "{}\n{} {}",
                                    p.name,
                                    s.port.as_deref().unwrap_or("port chosen when connecting"),
                                    s.summary()
                                ),
                                SessionKind::Local { .. } => format!("{}\nLocal shell", p.name),
                                SessionKind::Sim { .. } => {
                                    format!("{}\nSIMULATED device (no network)", p.name)
                                }
                                SessionKind::Rdp(_) | SessionKind::Vnc(_) | SessionKind::Web(_) => format!(
                                    "{}\n{}",
                                    p.name,
                                    super::statusbar::endpoint(p)
                                ),
                                SessionKind::Unsupported { kind_name, host, .. } => format!(
                                    "{}\nImported {kind_name} session {host} (facterm cannot open it)",
                                    p.name
                                ),
                            };
                            let resp = resp.on_hover_text_at_pointer(tip);
                            let idc = id.clone();
                            resp.context_menu(|ui| {
                                use facterm_core::layout::SplitDir;
                                use super::icons as ic;
                                let mut item = |ui: &mut egui::Ui, icon: char, label: &str, key: Option<&str>, a: Action| {
                                    if super::kit::menu_item(ui, Some(icon), label, key, t).clicked() {
                                        actions.push(a);
                                    }
                                };
                                item(ui, ic::PLUG, "Connect", Some("Enter"), Action::Open(idc.clone()));
                                item(
                                    ui,
                                    ic::SPLIT_H,
                                    "Open in split right",
                                    None,
                                    Action::OpenSplit(idc.clone(), SplitDir::Row),
                                );
                                item(
                                    ui,
                                    ic::SPLIT_V,
                                    "Open in split down",
                                    None,
                                    Action::OpenSplit(idc.clone(), SplitDir::Col),
                                );
                                ui.separator();
                                item(ui, ic::PENCIL, "Edit…", Some("F2"), Action::Edit(idc.clone()));
                                item(ui, ic::COPY, "Duplicate", None, Action::Duplicate(idc.clone()));
                                ui.separator();
                                if super::kit::menu_item(ui, Some(ic::TRASH), "Delete…", Some("Delete"), t).clicked() {
                                    actions.push(Action::Delete(idc.clone()));
                                }
                            });
                        }
                    }
                }
            });
        ui.allocate_rect(list_rect, Sense::hover());

        // Background: drop to top level, menu, click to clear selection.
        if let Some(d) = list_resp.dnd_release_payload::<SessionDrag>() {
            actions.push(Action::Move {
                id: d.0.clone(),
                folder: String::new(),
            });
        }
        if list_resp.clicked() {
            self.selected = None;
        }
        list_resp.context_menu(|ui| {
            if ui.button("New session…").clicked() {
                actions.push(Action::NewSession {
                    folder: String::new(),
                });
                ui.close();
            }
            if ui.button("New folder…").clicked() {
                actions.push(Action::NewFolder {
                    parent: String::new(),
                });
                ui.close();
            }
        });

        // Keyboard while the list is focused (search box not focused).
        if self.list_has_focus && !search_focused && !ui.ctx().egui_wants_keyboard_input() {
            let idx = self
                .selected
                .as_ref()
                .and_then(|s| rows_now.iter().position(|r| r == s));
            let keys: Vec<(Key, bool)> = ui.input(|i| {
                i.events
                    .iter()
                    .filter_map(|e| match e {
                        egui::Event::Key {
                            key,
                            pressed: true,
                            modifiers,
                            ..
                        } if !modifiers.command && !modifiers.ctrl => {
                            Some((*key, modifiers.alt || modifiers.shift))
                        }
                        _ => None,
                    })
                    .collect()
            });
            for (key, alt) in keys {
                let (sel, nav) = key_nav(&rows_now, idx, key, alt);
                self.selected = sel.and_then(|i| rows_now.get(i).cloned());
                match nav {
                    Nav::None => {}
                    Nav::Expand(p) | Nav::Collapse(p) => toggle = Some(p),
                    Nav::Open { id, split: false } => actions.push(Action::Open(id)),
                    Nav::Open { id, split: true } => {
                        actions.push(Action::OpenSplit(id, facterm_core::layout::SplitDir::Row))
                    }
                    Nav::Edit(id) => actions.push(Action::Edit(id)),
                    Nav::Delete(id) => actions.push(Action::Delete(id)),
                    Nav::FocusSearch => self.focus_search = true,
                }
            }
        }
        if ui.input(|i| i.pointer.any_pressed()) && !ui.rect_contains_pointer(ui.max_rect()) {
            self.list_has_focus = false;
        }

        // Opening a session hands the keyboard to its terminal.
        if actions
            .iter()
            .any(|a| matches!(a, Action::Open(_) | Action::OpenSplit(..)))
        {
            self.list_has_focus = false;
        }
        if let Some(p) = toggle {
            let all: Vec<String> = all_folders(v.lib);
            let set = expanded.get_or_insert_with(|| all.clone());
            if let Some(i) = set.iter().position(|x| *x == p) {
                set.remove(i);
            } else {
                set.push(p);
            }
            actions.push(Action::ExpandedChanged);
        }

        if !v.embedded {
            // Footer.
            let (foot, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), FOOTER_H), Sense::hover());
            ui.painter().line_segment(
                [foot.left_top(), foot.right_top()],
                egui::Stroke::new(1.0, t.border),
            );
            ui.painter().text(
                foot.left_center() + vec2(14.0, 0.0),
                Align2::LEFT_CENTER,
                format!("{} saved · {} open", v.lib.profiles.len(), v.open_panes),
                small.clone(),
                t.text_dim,
            );
        }
        actions
    }
}

fn all_folders(lib: &Library) -> Vec<String> {
    let mut set: BTreeSet<String> = lib.folders.iter().cloned().collect();
    for p in &lib.profiles {
        set.extend(folder_ancestors(&p.folder));
    }
    set.into_iter().collect()
}

fn expanded_set(e: &Option<Vec<String>>) -> Option<BTreeSet<String>> {
    e.as_ref().map(|v| v.iter().cloned().collect())
}

/// Shorten `s` with an ellipsis to fit `max` points.
pub fn elide(ui: &egui::Ui, s: &str, font: &FontId, max: f32) -> String {
    let w = |s: &str| {
        ui.fonts_mut(|f| {
            f.layout_no_wrap(s.to_string(), font.clone(), egui::Color32::WHITE)
                .size()
                .x
        })
    };
    if w(s) <= max {
        return s.to_string();
    }
    let mut out: String = s.to_string();
    while !out.is_empty() && w(&format!("{out}…")) > max {
        out.pop();
    }
    format!("{}…", out.trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;
    use facterm_core::profile::{SessionProfile, SshProfile};

    fn p(id: &str, name: &str, folder: &str) -> SessionProfile {
        SessionProfile {
            id: id.into(),
            name: name.into(),
            folder: folder.into(),
            color: None,
            kind: SessionKind::Ssh(SshProfile {
                host: "10.0.0.1".into(),
                ..SshProfile::default()
            }),
            ..Default::default()
        }
    }

    fn lib() -> Library {
        let mut l = Library::default();
        l.upsert(p("1", "sw10", "Lab"));
        l.upsert(p("2", "sw2", "Lab"));
        l.upsert(p("3", "core", "Lab/Core"));
        l.upsert(p("4", "zeta", ""));
        l.create_folder("Empty");
        l
    }

    fn names(rows: &[Row], l: &Library) -> Vec<String> {
        rows.iter()
            .map(|r| match r {
                Row::Folder { name, .. } => format!("[{name}]"),
                Row::Session { id, .. } => l.get(id).unwrap().name.clone(),
            })
            .collect()
    }

    #[test]
    fn rows_sorted_numeric_and_nested() {
        let l = lib();
        let r = rows(&l, "", None);
        assert_eq!(
            names(&r, &l),
            vec!["[Empty]", "[Lab]", "[Core]", "core", "sw2", "sw10", "zeta"]
        );
        assert_eq!(r[2].depth(), 1);
        assert!(matches!(&r[1], Row::Folder { count: 3, .. }));
    }

    #[test]
    fn collapsed_folders_hide_children() {
        let l = lib();
        let expanded: BTreeSet<String> = ["Empty".to_string()].into_iter().collect();
        let r = rows(&l, "", Some(&expanded));
        assert_eq!(names(&r, &l), vec!["[Empty]", "[Lab]", "zeta"]);
    }

    #[test]
    fn rows_filter_hides_empty_folders_and_expands_all() {
        let l = lib();
        let none: BTreeSet<String> = BTreeSet::new();
        let r = rows(&l, "core", Some(&none));
        assert_eq!(names(&r, &l), vec!["[Lab]", "[Core]", "core"]);
        assert!(matches!(
            &r[0],
            Row::Folder {
                count: 1,
                open: true,
                ..
            }
        ));
    }

    #[test]
    fn key_nav_left_jumps_to_parent() {
        let l = lib();
        let r = rows(&l, "", None);
        // "core" (index 3) → its folder "Core" (index 2).
        assert_eq!(key_nav(&r, Some(3), Key::ArrowLeft, false).0, Some(2));
        // "sw2" (index 4, in Lab) → "Lab" (index 1).
        assert_eq!(key_nav(&r, Some(4), Key::ArrowLeft, false).0, Some(1));
        // Open folder collapses first.
        assert_eq!(
            key_nav(&r, Some(1), Key::ArrowLeft, false).1,
            Nav::Collapse("Lab".into())
        );
    }

    #[test]
    fn key_nav_right_expands_then_moves() {
        let l = lib();
        let expanded: BTreeSet<String> = BTreeSet::new();
        let r = rows(&l, "", Some(&expanded));
        assert_eq!(
            key_nav(&r, Some(1), Key::ArrowRight, false),
            (Some(1), Nav::Expand("Lab".into()))
        );
        let r = rows(&l, "", None);
        assert_eq!(key_nav(&r, Some(1), Key::ArrowRight, false).0, Some(2));
    }

    #[test]
    fn key_nav_actions() {
        let l = lib();
        let r = rows(&l, "", None);
        assert_eq!(key_nav(&r, None, Key::ArrowDown, false).0, Some(0));
        assert_eq!(key_nav(&r, Some(6), Key::ArrowDown, false).0, Some(6));
        assert_eq!(key_nav(&r, Some(3), Key::End, false).0, Some(6));
        assert_eq!(
            key_nav(&r, Some(6), Key::Enter, true).1,
            Nav::Open {
                id: "4".into(),
                split: true
            }
        );
        assert_eq!(
            key_nav(&r, Some(6), Key::F2, false).1,
            Nav::Edit("4".into())
        );
        assert_eq!(
            key_nav(&r, Some(6), Key::Delete, false).1,
            Nav::Delete("4".into())
        );
        assert_eq!(key_nav(&r, Some(0), Key::Slash, false).1, Nav::FocusSearch);
        assert_eq!(key_nav(&[], None, Key::ArrowDown, false), (None, Nav::None));
    }

    #[test]
    fn open_count_counts_panes() {
        use PaneStatus::*;
        assert_eq!(
            open_count([
                Connected,
                Connected,
                Connecting,
                Idle,
                Closed,
                Error("x".into())
            ]),
            3
        );
    }

    #[test]
    fn best_status_prefers_connected() {
        use PaneStatus::*;
        assert_eq!(best_status(Some(&Error("e".into())), &Connected), Connected);
        assert_eq!(best_status(Some(&Connected), &Idle), Connected);
        assert_eq!(best_status(None, &Idle), Idle);
    }
}

#[cfg(test)]
mod style_tests {
    use super::*;

    #[test]
    fn rows_are_28_and_fills_inset() {
        assert_eq!(ROW_H, 28.0);
        let r = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), vec2(200.0, 28.0));
        let f = row_fill_rect(r);
        assert_eq!(f.left(), 6.0);
        assert_eq!(f.right(), 194.0);
        assert_eq!(f.height(), 26.0);
    }
}

#[cfg(test)]
mod header_tests {
    use super::*;

    fn click_header(x_from_right: f32, embedded: bool) -> Vec<Action> {
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), vec2(240.0, 600.0));
        let at = egui::pos2(rect.right() - x_from_right, (HEADER_H + 4.0) / 2.0);
        let lib = Library::default();
        let statuses = HashMap::new();
        let mut state = SidebarState::default();
        let mut expanded = None;
        crate::ui::test_util::click_at(rect, at, |ui| {
            let v = SidebarView {
                lib: &lib,
                statuses: &statuses,
                active: None,
                open_panes: 0,
                t: &crate::theme::DARK,
                embedded,
            };
            state.show(ui, &v, &mut expanded)
        })
        .into_iter()
        .flatten()
        .collect()
    }

    #[test]
    fn header_has_a_hide_button() {
        assert!(click_header(20.0, false).contains(&Action::Hide));
    }

    #[test]
    fn header_new_buttons_still_work() {
        assert!(click_header(48.0, false).contains(&Action::NewSession {
            folder: String::new()
        }));
        assert!(click_header(76.0, false).contains(&Action::NewFolder {
            parent: String::new()
        }));
    }

    #[test]
    fn embedded_list_has_no_hide_button() {
        assert!(!click_header(20.0, true).contains(&Action::Hide));
    }
}
