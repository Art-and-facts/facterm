//! The Hosts home screen. It is not a workspace tab: `FactermApp::home` says
//! whether it shows instead of the active workspace's terminals.

use crate::shortcuts::AppCommand;

/// What just happened, for deciding whether Home shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HomeEvent {
    Launch,
    ShowHome,
    SelectTab,
    NewTab,
    RemovedTab,
    NextPrev,
    GotoWorkspace,
}

/// Whether Home shows after `ev`, given whether it showed before and whether
/// the (now) active workspace has any terminal tab.
pub fn home_after(home: bool, ev: HomeEvent, has_tabs: bool) -> bool {
    use HomeEvent::*;
    match ev {
        Launch | GotoWorkspace => !has_tabs,
        ShowHome => true,
        SelectTab | NewTab => false,
        RemovedTab => home || !has_tabs,
        NextPrev => !has_tabs,
    }
}

/// Commands that act on the active terminal tab: running one from Home shows
/// that tab first.
pub fn targets_terminal(cmd: AppCommand) -> bool {
    use AppCommand::*;
    matches!(
        cmd,
        SplitRight
            | SplitDown
            | ClosePane
            | CloseTab
            | Focus(_)
            | ToggleZoom
            | Find
            | Clear
            | Reconnect
            | ExportOutput
            | QuickScan
            | AnalyzeDevice
            | ToggleExplorer
            | ToggleMultiExec
            | MoveTabLeft
            | MoveTabRight
    )
}

// ---------------------------------------------------------------------------
// Hosts screen

use crate::session::PaneStatus;
use crate::theme::{RADIUS_M, RADIUS_S, Tokens};
use crate::ui::session_dialog::FormKind;
use crate::ui::sidebar::{self, SidebarState, SidebarView};
use crate::ui::{icons, kit};
use egui::{Align2, CornerRadius, FontFamily, FontId, Key, Rect, Sense, Stroke, vec2};
use facterm_core::library::{
    Library, QuickTarget, matches_filter, natural_cmp, parse_quick_connect,
};
use facterm_core::profile::TagColor;
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HomeView {
    Grid,
    List,
}

/// Libraries this big open in list mode unless the user chose otherwise.
pub const LIST_THRESHOLD: usize = 60;
pub const CARD_W: f32 = 220.0;
pub const CARD_H: f32 = 64.0;
pub const GAP: f32 = 12.0;
pub const PAD: f32 = 24.0;

/// The stored choice wins; otherwise grid for small libraries, list for big ones.
pub fn default_view(stored: Option<HomeView>, host_count: usize) -> HomeView {
    stored.unwrap_or(if host_count >= LIST_THRESHOLD {
        HomeView::List
    } else {
        HomeView::Grid
    })
}

/// How many cards fit across `width` (at least one).
pub fn columns(width: f32) -> usize {
    (((width - 2.0 * PAD + GAP) / (CARD_W + GAP)).floor() as usize).max(1)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GridKey {
    Up,
    Down,
    Left,
    Right,
}

/// The selection after an arrow key in a grid of `len` items, `cols` wide.
pub fn grid_nav(i: usize, len: usize, cols: usize, key: GridKey) -> usize {
    if len == 0 {
        return 0;
    }
    let cols = cols.max(1);
    let i = i.min(len - 1);
    match key {
        GridKey::Left => i.saturating_sub(1),
        GridKey::Right => (i + 1).min(len - 1),
        GridKey::Up => i.checked_sub(cols).unwrap_or(i),
        GridKey::Down => {
            let next_row_start = (i / cols + 1) * cols;
            if next_row_start < len {
                (i + cols).min(len - 1)
            } else {
                i
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Entry {
    Quick(QuickTarget),
    Folder {
        path: String,
        name: String,
        count: usize,
    },
    Host {
        id: String,
        name: String,
        sub: String,
        folder: String,
        icon: char,
        color: Option<TagColor>,
    },
}

fn leaf(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn parent(path: &str) -> &str {
    path.rsplit_once('/').map(|(p, _)| p).unwrap_or("")
}

/// Whether `path` is a folder: created explicitly, or implied by a host in it
/// or below it. The root ("") always exists.
pub fn folder_exists(lib: &Library, path: &str) -> bool {
    if path.is_empty() || lib.folders.iter().any(|f| f == path) {
        return true;
    }
    let prefix = format!("{path}/");
    lib.profiles
        .iter()
        .any(|p| p.folder == path || p.folder.starts_with(&prefix))
}

/// Text that reads as an address rather than a search word.
fn looks_like_address(s: &str) -> bool {
    s.contains(['@', ':', '.'])
}

/// What the grid shows: with a search, matching hosts from every folder (and a
/// "Connect to" entry when the text parses as `[user@]host[:port]`); without,
/// the folders and hosts directly in `folder`.
pub fn entries(lib: &Library, folder: &str, search: &str) -> Vec<Entry> {
    let host_entry = |p: &facterm_core::profile::SessionProfile| Entry::Host {
        id: p.id.clone(),
        name: p.name.clone(),
        sub: crate::ui::statusbar::endpoint(p),
        folder: p.folder.clone(),
        icon: icons::for_kind(&p.kind),
        color: p.color,
    };
    let search = search.trim();
    if !search.is_empty() {
        let mut hosts: Vec<&facterm_core::profile::SessionProfile> = lib
            .profiles
            .iter()
            .filter(|p| matches_filter(p, search))
            .collect();
        hosts.sort_by(|a, b| natural_cmp(&a.name, &b.name));
        let quick = parse_quick_connect(search).map(Entry::Quick);
        let mut out = Vec::with_capacity(hosts.len() + 1);
        let quick_first = looks_like_address(search);
        if quick_first && let Some(q) = quick.clone() {
            out.push(q);
        }
        out.extend(hosts.into_iter().map(host_entry));
        if !quick_first && let Some(q) = quick {
            out.push(q);
        }
        return out;
    }
    let mut folders: std::collections::BTreeSet<&str> =
        lib.folders.iter().map(String::as_str).collect();
    let ancestors: Vec<String> = lib
        .profiles
        .iter()
        .flat_map(|p| facterm_core::library::folder_ancestors(&p.folder))
        .collect();
    folders.extend(ancestors.iter().map(String::as_str));
    let mut subs: Vec<&str> = folders
        .into_iter()
        .filter(|f| !f.is_empty() && parent(f) == folder)
        .collect();
    subs.sort_by(|a, b| natural_cmp(leaf(a), leaf(b)));
    let mut out: Vec<Entry> = subs
        .into_iter()
        .map(|f| {
            let prefix = format!("{f}/");
            Entry::Folder {
                path: f.to_string(),
                name: leaf(f).to_string(),
                count: lib
                    .profiles
                    .iter()
                    .filter(|p| p.folder == f || p.folder.starts_with(&prefix))
                    .count(),
            }
        })
        .collect();
    let mut hosts: Vec<&facterm_core::profile::SessionProfile> =
        lib.profiles.iter().filter(|p| p.folder == folder).collect();
    hosts.sort_by(|a, b| natural_cmp(&a.name, &b.name));
    out.extend(hosts.into_iter().map(host_entry));
    out
}

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// A session action shared with the sidebar (open, edit, delete…).
    Session(sidebar::Action),
    Quick(QuickTarget),
    NewKind(FormKind),
    Import,
    SetView(HomeView),
}

#[derive(Default)]
pub struct HomeState {
    /// The folder shown in grid mode ("" is the root).
    pub folder: String,
    selected: Option<usize>,
    pub focus_search: bool,
    grid_focus: bool,
    /// The search had the keyboard last frame (egui drops focus on Enter and
    /// Escape before we see the key).
    search_was_focused: bool,
}

pub struct HomeArgs<'a> {
    pub lib: &'a Library,
    pub statuses: &'a HashMap<String, PaneStatus>,
    pub view: HomeView,
    pub active: Option<&'a str>,
    pub open_panes: usize,
    pub t: &'a Tokens,
    /// A dialog or window is open over Home: it gets the keyboard.
    pub blocked: bool,
}

fn semibold(size: f32) -> FontId {
    FontId::new(
        size,
        FontFamily::Name(crate::fonts::FAMILY_UI_SEMIBOLD.into()),
    )
}

pub fn show(
    ui: &mut egui::Ui,
    st: &mut HomeState,
    side: &mut SidebarState,
    a: &HomeArgs,
    expanded: &mut Option<Vec<String>>,
) -> Vec<Action> {
    let t = a.t;
    let mut out = Vec::new();
    let full = ui.max_rect();
    ui.painter().rect_filled(full, 0.0, t.surface);
    if !folder_exists(a.lib, &st.folder) {
        st.folder.clear();
    }
    let inner = full.shrink2(vec2(PAD, 0.0));
    let mut ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    let ui = &mut ui;
    ui.add_space(20.0);

    // Header: title, count, view switch, New host.
    ui.horizontal(|ui| {
        kit::title(ui, "Hosts");
        ui.add_space(4.0);
        ui.label(
            egui::RichText::new(a.lib.profiles.len().to_string())
                .size(14.0)
                .color(t.text_dim),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let caret = kit::icon_button(
                ui,
                icons::CARET_DOWN,
                "New session of another type",
                false,
                t,
            );
            egui::Popup::menu(&caret).show(|ui| new_kind_menu(ui, t, &mut out));
            ui.spacing_mut().item_spacing.x = 2.0;
            if kit::primary_button_icon(ui, icons::PLUS, "New host", t).clicked() {
                out.push(Action::NewKind(FormKind::Ssh));
            }
            ui.spacing_mut().item_spacing.x = 12.0;
            let mut view = a.view;
            if kit::segmented(
                ui,
                &mut view,
                &[
                    (HomeView::List, Some(icons::LIST), ""),
                    (HomeView::Grid, Some(icons::GRID), ""),
                ],
                t,
            ) {
                out.push(Action::SetView(view));
            }
        });
    });
    ui.add_space(12.0);

    // Search (also quick connect).
    let search_id = egui::Id::unique("home-search");
    let search = kit::search_field(
        ui,
        &mut side.filter,
        "Search hosts, or connect to user@host[:port]",
        search_id,
        t,
    );
    let typing = ui.ctx().memory(|m| m.focused().is_some());
    let keys_ok = !a.blocked;
    if keys_ok && (st.focus_search || (!typing && ui.input(|i| i.key_pressed(Key::Slash)))) {
        search.request_focus();
        st.focus_search = false;
    }
    if search.changed() {
        st.selected = None;
    }
    let search_keys = keys_ok && (search.has_focus() || st.search_was_focused);
    st.search_was_focused = search.has_focus();
    if search.has_focus() {
        st.grid_focus = false;
    }
    let (s_enter, s_down, s_esc) = if search_keys {
        ui.input(|i| {
            (
                i.key_pressed(Key::Enter),
                i.key_pressed(Key::ArrowDown),
                i.key_pressed(Key::Escape),
            )
        })
    } else {
        (false, false, false)
    };
    if s_esc {
        if side.filter.is_empty() {
            st.grid_focus = true;
            st.search_was_focused = false;
            ui.ctx().memory_mut(|m| m.surrender_focus(search_id));
        } else {
            side.filter.clear();
            st.selected = None;
            search.request_focus();
            st.search_was_focused = true;
        }
    }
    ui.add_space(14.0);

    if a.lib.profiles.is_empty() && side.filter.trim().is_empty() && a.lib.folders.is_empty() {
        empty_state(ui, t, &mut out);
        return out;
    }

    let searching = !side.filter.trim().is_empty();
    let list = if a.view == HomeView::Grid || searching {
        entries(a.lib, &st.folder, &side.filter)
    } else {
        Vec::new()
    };
    let only_host = |list: &[Entry]| {
        let mut hosts = list.iter().filter(|e| matches!(e, Entry::Host { .. }));
        match (hosts.next(), hosts.next()) {
            (Some(h), None) => Some(h.clone()),
            _ => None,
        }
    };
    // Enter in the search: connect to the address, or to the only match.
    if s_enter {
        let target = list
            .first()
            .filter(|e| matches!(e, Entry::Quick(_)))
            .cloned()
            .or_else(|| only_host(&list));
        match target {
            Some(e) => activate(&e, st, &mut out),
            None if a.view == HomeView::Grid && !list.is_empty() => {
                st.selected = Some(0);
                st.grid_focus = true;
            }
            None => {}
        }
        st.search_was_focused = false;
    }

    if a.view == HomeView::List {
        if let Some(Entry::Quick(q)) = list.first() {
            let w = ui.available_width() - 2.0 * PAD;
            ui.horizontal(|ui| {
                ui.add_space(0.0);
                let e = Entry::Quick(q.clone());
                card(ui, usize::MAX, &e, w.min(CARD_W * 2.0), st, a, &mut out);
            });
            ui.add_space(10.0);
        }
        if s_down {
            side.focus_first(a.lib, expanded);
            ui.ctx().memory_mut(|m| m.surrender_focus(search_id));
        }
        let view = SidebarView {
            lib: a.lib,
            statuses: a.statuses,
            active: a.active,
            open_panes: a.open_panes,
            t,
            embedded: true,
        };
        let acts = if a.blocked {
            // Draw only: a dialog owns the keyboard.
            let mut copy = Vec::new();
            for act in side.show(ui, &view, expanded) {
                if !matches!(act, sidebar::Action::ExpandedChanged) {
                    copy.push(act);
                }
            }
            copy
        } else {
            side.show(ui, &view, expanded)
        };
        out.extend(acts.into_iter().map(Action::Session));
        return out;
    }

    // Breadcrumb.
    if !searching {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let crumb = |ui: &mut egui::Ui, label: &str, current: bool| {
                let text = egui::RichText::new(label).size(12.5).color(if current {
                    t.text
                } else {
                    t.text_dim
                });
                ui.add(egui::Label::new(text).sense(if current {
                    Sense::hover()
                } else {
                    Sense::click()
                }))
            };
            if crumb(ui, "All hosts", st.folder.is_empty()).clicked() {
                st.folder.clear();
                st.selected = None;
            }
            if !st.folder.is_empty() {
                let folder = st.folder.clone();
                let parts: Vec<&str> = folder.split('/').collect();
                for (i, part) in parts.iter().enumerate() {
                    ui.label(icons::rich(icons::CARET_RIGHT, 11.0).color(t.text_dim));
                    let path = parts[..=i].join("/");
                    if crumb(ui, part, i + 1 == parts.len()).clicked() {
                        st.folder = path;
                        st.selected = None;
                    }
                }
            }
        });
        ui.add_space(8.0);
    }

    // Keyboard in the grid. Down from the search moves into it.
    let cols = columns(full.width());
    if s_down && !list.is_empty() {
        st.selected = Some(0);
        st.grid_focus = true;
        st.search_was_focused = false;
        ui.ctx().memory_mut(|m| m.surrender_focus(search_id));
    } else if keys_ok && st.grid_focus && !typing && !s_esc {
        let (cmd_up, keys) = ui.input(|i| {
            let cmd = i.modifiers.command;
            (
                cmd && i.key_pressed(Key::ArrowUp),
                [
                    (!cmd && i.key_pressed(Key::ArrowUp), GridKey::Up),
                    (i.key_pressed(Key::ArrowDown), GridKey::Down),
                    (i.key_pressed(Key::ArrowLeft), GridKey::Left),
                    (i.key_pressed(Key::ArrowRight), GridKey::Right),
                ],
            )
        });
        for (pressed, k) in keys {
            if pressed {
                let cur = st.selected.unwrap_or(0);
                st.selected = Some(if st.selected.is_none() {
                    0
                } else {
                    grid_nav(cur, list.len(), cols, k)
                });
            }
        }
        // Delete and Backspace delete, as in the tree (⌫ is the Mac delete key).
        let (enter, f2, del) = ui.input(|i| {
            (
                i.key_pressed(Key::Enter),
                i.key_pressed(Key::F2),
                i.key_pressed(Key::Delete) || i.key_pressed(Key::Backspace),
            )
        });
        if let Some(e) = st.selected.and_then(|i| list.get(i)).cloned() {
            if enter {
                activate(&e, st, &mut out);
            } else if f2 {
                match e {
                    Entry::Host { id, .. } => out.push(Action::Session(sidebar::Action::Edit(id))),
                    Entry::Folder { path, .. } => {
                        out.push(Action::Session(sidebar::Action::RenameFolder(path)))
                    }
                    Entry::Quick(_) => {}
                }
            } else if del {
                match e {
                    Entry::Host { id, .. } => {
                        out.push(Action::Session(sidebar::Action::Delete(id)))
                    }
                    Entry::Folder { path, .. } => {
                        out.push(Action::Session(sidebar::Action::DeleteFolder(path)))
                    }
                    Entry::Quick(_) => {}
                }
            }
        }
        if cmd_up && !searching && !st.folder.is_empty() {
            st.folder = parent(&st.folder).to_string();
            st.selected = None;
        }
    }
    if st.selected.is_some_and(|i| i >= list.len()) {
        st.selected = list.len().checked_sub(1);
    }

    // The grid.
    let card_w = ((full.width() - 2.0 * PAD - GAP * (cols as f32 - 1.0)) / cols as f32).max(120.0);
    egui::ScrollArea::vertical()
        .id_salt("home-grid")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let mut i = 0;
            let mut section =
                |ui: &mut egui::Ui, label: &str, from: usize, to: usize, i: &mut usize| {
                    if from >= to {
                        return;
                    }
                    kit::section_header(ui, label, t);
                    ui.add_space(2.0);
                    let rows = (to - from).div_ceil(cols);
                    for r in 0..rows {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = GAP;
                            for c in 0..cols {
                                let idx = from + r * cols + c;
                                if idx >= to {
                                    break;
                                }
                                card(ui, idx, &list[idx], card_w, st, a, &mut out);
                                *i += 1;
                            }
                        });
                        ui.add_space(GAP - ui.spacing().item_spacing.y);
                    }
                    ui.add_space(8.0);
                };
            let n_quick = list
                .iter()
                .take_while(|e| matches!(e, Entry::Quick(_)))
                .count();
            let n_folders = list
                .iter()
                .filter(|e| matches!(e, Entry::Folder { .. }))
                .count();
            let tail_quick = matches!(list.last(), Some(Entry::Quick(_))) && n_quick == 0;
            let hosts_end = if tail_quick {
                list.len() - 1
            } else {
                list.len()
            };
            if n_quick > 0 {
                section(ui, "Connect", 0, n_quick, &mut i);
            }
            section(ui, "Groups", n_quick, n_quick + n_folders, &mut i);
            section(
                ui,
                if searching { "Results" } else { "Hosts" },
                n_quick + n_folders,
                hosts_end,
                &mut i,
            );
            if tail_quick {
                section(ui, "Connect", hosts_end, list.len(), &mut i);
            }
            if searching && list.is_empty() {
                ui.add_space(24.0);
                ui.label(egui::RichText::new("No host matches.").color(t.text_dim));
            }
        });
    out
}

fn new_kind_menu(ui: &mut egui::Ui, t: &Tokens, out: &mut Vec<Action>) {
    ui.set_min_width(200.0);
    for (k, icon, text) in [
        (FormKind::Ssh, icons::HARD_DRIVE, "SSH"),
        (FormKind::Telnet, icons::PLUGS, "Telnet"),
        (FormKind::Serial, icons::USB, "Serial"),
        (FormKind::Sim, icons::FLASK, "Simulated device"),
        (FormKind::Local, icons::TERMINAL, "Local terminal"),
    ] {
        if kit::menu_item(ui, Some(icon), text, None, t).clicked() {
            out.push(Action::NewKind(k));
        }
    }
}

fn activate(e: &Entry, st: &mut HomeState, out: &mut Vec<Action>) {
    match e {
        Entry::Host { id, .. } => out.push(Action::Session(sidebar::Action::Open(id.clone()))),
        Entry::Folder { path, .. } => {
            st.folder = path.clone();
            st.selected = None;
        }
        Entry::Quick(q) => out.push(Action::Quick(q.clone())),
    }
}

fn tag_rgb(c: TagColor) -> egui::Color32 {
    let [r, g, b] = c.rgb();
    egui::Color32::from_rgb(r, g, b)
}

fn card(
    ui: &mut egui::Ui,
    idx: usize,
    e: &Entry,
    w: f32,
    st: &mut HomeState,
    a: &HomeArgs,
    out: &mut Vec<Action>,
) {
    let t = a.t;
    let (rect, resp) = ui.allocate_exact_size(vec2(w, CARD_H), Sense::click_and_drag());
    let selected = st.selected == Some(idx);
    let hovered = resp.hovered();
    let k = ui
        .ctx()
        .animate_bool_with_time(resp.id.with("h"), hovered, 0.12);
    let p = ui.painter();
    p.rect_filled(
        rect,
        CornerRadius::same(RADIUS_M),
        if t.dark { t.card } else { t.window },
    );
    let border = if selected {
        Stroke::new(1.5, t.accent)
    } else if k > 0.0 {
        Stroke::new(1.0, t.accent.gamma_multiply(0.4 * k))
    } else if t.dark {
        Stroke::NONE
    } else {
        Stroke::new(1.0, t.border)
    };
    p.rect_stroke(
        rect,
        CornerRadius::same(RADIUS_M),
        border,
        egui::StrokeKind::Inside,
    );
    let sq = Rect::from_center_size(
        rect.left_center() + vec2(14.0 + 18.0, 0.0),
        vec2(36.0, 36.0),
    );
    let text_x = sq.right() + 12.0;
    let (icon, tint, name, sub, status): (
        char,
        egui::Color32,
        String,
        String,
        Option<&PaneStatus>,
    ) = match e {
        Entry::Host {
            id,
            name,
            sub,
            folder,
            icon,
            color,
        } => {
            let tint = color.map(tag_rgb).unwrap_or(t.text_dim);
            let sub = if folder.is_empty() || *folder == st.folder {
                sub.clone()
            } else {
                format!("{sub} · {folder}")
            };
            (*icon, tint, name.clone(), sub, a.statuses.get(id))
        }
        Entry::Folder { name, count, .. } => (
            icons::FOLDER_SIMPLE,
            t.accent,
            name.clone(),
            if *count == 1 {
                "1 host".into()
            } else {
                format!("{count} hosts")
            },
            None,
        ),
        Entry::Quick(q) => (
            icons::LIGHTNING,
            t.accent,
            match &q.user {
                Some(u) => format!("Connect to {u}@{}", q.host),
                None => format!("Connect to {}", q.host),
            },
            format!("SSH · port {}", q.port),
            None,
        ),
    };
    p.rect_filled(
        sq,
        CornerRadius::same(RADIUS_S + 2),
        tint.gamma_multiply(0.16),
    );
    if matches!(e, Entry::Folder { .. }) {
        icons::paint_fill(p, sq.center(), icon, 18.0, tint);
    } else {
        icons::paint(p, sq.center(), icon, 18.0, tint);
    }
    let max_w = rect.right() - text_x - 18.0;
    let name_font = semibold(13.0);
    let name = sidebar::elide(ui, &name, &name_font, max_w);
    ui.painter().text(
        egui::pos2(text_x, rect.center().y - 9.0),
        Align2::LEFT_CENTER,
        name,
        name_font,
        t.text,
    );
    let sub_font = FontId::proportional(11.5);
    let sub = sidebar::elide(ui, &sub, &sub_font, max_w);
    ui.painter().text(
        egui::pos2(text_x, rect.center().y + 9.0),
        Align2::LEFT_CENTER,
        sub,
        sub_font,
        t.text_dim,
    );
    if let Some(s) = status {
        kit::status_dot(
            ui.painter(),
            rect.right_top() + vec2(-12.0, 12.0),
            Some(s),
            t,
        );
    }
    if matches!(e, Entry::Folder { .. }) {
        icons::paint(
            ui.painter(),
            rect.right_center() - vec2(14.0, 0.0),
            icons::CARET_RIGHT,
            12.0,
            t.text_dim,
        );
    }

    if let Entry::Host { id, .. } = e {
        resp.dnd_set_drag_payload(sidebar::SessionDrag(id.clone()));
    }
    if resp.clicked() {
        st.selected = Some(idx);
        st.grid_focus = true;
        st.search_was_focused = false;
        ui.ctx().memory_mut(|m| {
            if let Some(f) = m.focused() {
                m.surrender_focus(f);
            }
        });
    }
    if resp.double_clicked() {
        activate(e, st, out);
    }
    resp.context_menu(|ui| match e {
        Entry::Host { id, .. } => {
            if kit::menu_item(ui, Some(icons::PLUG), "Connect", Some("Enter"), t).clicked() {
                out.push(Action::Session(sidebar::Action::Open(id.clone())));
            }
            if kit::menu_item(ui, Some(icons::PENCIL), "Edit…", Some("F2"), t).clicked() {
                out.push(Action::Session(sidebar::Action::Edit(id.clone())));
            }
            if kit::menu_item(ui, Some(icons::COPY), "Duplicate", None, t).clicked() {
                out.push(Action::Session(sidebar::Action::Duplicate(id.clone())));
            }
            ui.separator();
            if kit::menu_item(ui, Some(icons::TRASH), "Delete", Some("Delete"), t).clicked() {
                out.push(Action::Session(sidebar::Action::Delete(id.clone())));
            }
        }
        Entry::Folder { path, .. } => {
            if kit::menu_item(ui, Some(icons::PLUS), "New session here…", None, t).clicked() {
                out.push(Action::Session(sidebar::Action::NewSession {
                    folder: path.clone(),
                }));
            }
            if kit::menu_item(ui, Some(icons::FOLDER_PLUS), "New folder…", None, t).clicked() {
                out.push(Action::Session(sidebar::Action::NewFolder {
                    parent: path.clone(),
                }));
            }
            if kit::menu_item(ui, Some(icons::PENCIL), "Rename…", Some("F2"), t).clicked() {
                out.push(Action::Session(sidebar::Action::RenameFolder(path.clone())));
            }
            ui.separator();
            if kit::menu_item(ui, Some(icons::TRASH), "Delete folder…", None, t).clicked() {
                out.push(Action::Session(sidebar::Action::DeleteFolder(path.clone())));
            }
        }
        Entry::Quick(_) => {}
    });
}

fn empty_state(ui: &mut egui::Ui, t: &Tokens, out: &mut Vec<Action>) {
    ui.add_space(80.0);
    ui.vertical_centered(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(72.0, 72.0), Sense::hover());
        ui.painter()
            .rect_filled(r, CornerRadius::same(18), t.accent.gamma_multiply(0.14));
        icons::paint(ui.painter(), r.center(), icons::HARD_DRIVES, 34.0, t.accent);
        ui.add_space(14.0);
        ui.label(egui::RichText::new("No hosts yet").font(semibold(16.0)));
        ui.add_space(4.0);
        ui.label(
            egui::RichText::new("Save the devices you connect to, or open a local terminal.")
                .color(t.text_dim),
        );
        ui.add_space(14.0);
        ui.horizontal(|ui| {
            let w = 260.0;
            ui.add_space(((ui.available_width() - w) / 2.0).max(0.0));
            if kit::primary_button_icon(ui, icons::PLUS, "New host", t).clicked() {
                out.push(Action::NewKind(FormKind::Ssh));
            }
            if kit::secondary_button_icon(ui, icons::TERMINAL, "Local terminal", t).clicked() {
                out.push(Action::NewKind(FormKind::Local));
            }
        });
        ui.add_space(10.0);
        if ui
            .link("Import sessions (MobaXterm, Remmina, Royal TS, OpenSSH)…")
            .clicked()
        {
            out.push(Action::Import);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shortcuts::AppCommand;

    use facterm_core::library::Library;
    use facterm_core::profile::SessionProfile;

    fn host(id: &str, name: &str, folder: &str) -> SessionProfile {
        let mut p = SessionProfile::local_default();
        p.id = id.into();
        p.name = name.into();
        p.folder = folder.into();
        p
    }

    fn lib(hosts: Vec<SessionProfile>) -> Library {
        let mut l = Library::default();
        for h in hosts {
            l.upsert(h);
        }
        l
    }

    #[test]
    fn folder_exists_counts_folders_implied_by_hosts() {
        let l = lib(vec![host("a", "sw", "Lab/Core")]);
        assert!(folder_exists(&l, ""));
        assert!(folder_exists(&l, "Lab"));
        assert!(folder_exists(&l, "Lab/Core"));
        assert!(!folder_exists(&l, "La"));
        assert!(!folder_exists(&l, "Lab/Co"));
        let mut l2 = Library::default();
        l2.create_folder("Empty");
        assert!(folder_exists(&l2, "Empty"));
    }

    #[test]
    fn default_view_threshold() {
        assert_eq!(default_view(None, 59), HomeView::Grid);
        assert_eq!(default_view(None, 60), HomeView::List);
        assert_eq!(default_view(Some(HomeView::Grid), 500), HomeView::Grid);
        assert_eq!(default_view(Some(HomeView::List), 3), HomeView::List);
    }

    #[test]
    fn columns_from_width() {
        assert_eq!(columns(268.0), 1);
        assert_eq!(columns(499.0), 1);
        assert_eq!(columns(500.0), 2);
        assert_eq!(columns(1200.0), 5);
        assert_eq!(columns(10.0), 1);
    }

    #[test]
    fn grid_nav_moves() {
        use GridKey::*;
        assert_eq!(grid_nav(1, 10, 4, Down), 5);
        assert_eq!(
            grid_nav(6, 10, 4, Down),
            9,
            "partial last row: go to its end"
        );
        assert_eq!(grid_nav(9, 10, 4, Down), 9);
        assert_eq!(grid_nav(5, 10, 4, Up), 1);
        assert_eq!(grid_nav(2, 10, 4, Up), 2);
        assert_eq!(grid_nav(0, 10, 4, Left), 0);
        assert_eq!(grid_nav(3, 10, 4, Right), 4);
        assert_eq!(grid_nav(9, 10, 4, Right), 9);
        assert_eq!(grid_nav(0, 0, 4, Down), 0);
    }

    #[test]
    fn entries_root_folders_first() {
        let l = lib(vec![
            host("a", "zeta", ""),
            host("b", "core", "Lab"),
            host("c", "edge", "Lab/Core"),
        ]);
        let e = entries(&l, "", "");
        assert!(matches!(&e[0], Entry::Folder { path, count: 2, .. } if path == "Lab"));
        assert!(matches!(&e[1], Entry::Host { id, .. } if id == "a"));
        assert_eq!(e.len(), 2);
        let inside = entries(&l, "Lab", "");
        assert!(matches!(&inside[0], Entry::Folder { path, count: 1, .. } if path == "Lab/Core"));
        assert!(matches!(&inside[1], Entry::Host { id, .. } if id == "b"));
    }

    #[test]
    fn entries_search_flattens_with_paths() {
        let l = lib(vec![
            host("a", "sw-1", ""),
            host("b", "sw-2", "Lab/Core"),
            host("c", "rtr", "Lab"),
        ]);
        let e = entries(&l, "Lab", "sw");
        let hosts: Vec<(&str, &str)> = e
            .iter()
            .filter_map(|x| match x {
                Entry::Host { id, folder, .. } => Some((id.as_str(), folder.as_str())),
                _ => None,
            })
            .collect();
        assert_eq!(hosts, vec![("a", ""), ("b", "Lab/Core")]);
        assert!(!e.iter().any(|x| matches!(x, Entry::Folder { .. })));
    }

    #[test]
    fn entries_search_quick_connect_first() {
        let l = lib(vec![host("a", "admin box", "")]);
        let e = entries(&l, "", "admin@10.0.0.1:2222");
        match &e[0] {
            Entry::Quick(q) => {
                assert_eq!(q.port, 2222);
                assert_eq!(q.host, "10.0.0.1");
                assert_eq!(q.user.as_deref(), Some("admin"));
            }
            other => panic!("{other:?}"),
        }
        // A plain word is first a search: saved hosts come before "Connect to".
        let e = entries(&l, "", "admin");
        assert!(matches!(e.first(), Some(Entry::Host { id, .. }) if id == "a"));
        assert!(matches!(e.last(), Some(Entry::Quick(q)) if q.host == "admin"));
    }

    #[test]
    fn entries_300_hosts_fast() {
        let mut hosts = Vec::new();
        for f in 0..30 {
            for h in 0..10 {
                hosts.push(host(
                    &format!("{f}-{h}"),
                    &format!("sw-{f}-{h}"),
                    &format!("Site{f}/Rack{}", h % 3),
                ));
            }
        }
        let l = lib(hosts);
        let start = std::time::Instant::now();
        for _ in 0..10 {
            let e = entries(&l, "", "sw");
            assert!(e.len() >= 300);
        }
        let per = start.elapsed() / 10;
        let limit = if cfg!(debug_assertions) { 50 } else { 5 };
        assert!(per.as_millis() < limit, "{per:?}");
    }

    #[test]
    fn home_rules() {
        use HomeEvent::*;
        assert!(home_after(false, Launch, false));
        assert!(!home_after(true, Launch, true));
        assert!(home_after(false, ShowHome, true));
        assert!(!home_after(true, SelectTab, true));
        assert!(!home_after(true, NewTab, true));
        assert!(home_after(false, RemovedTab, false), "last tab closed");
        assert!(!home_after(false, RemovedTab, true), "other tabs left");
        assert!(home_after(true, RemovedTab, true), "stays on Home");
        assert!(!home_after(true, NextPrev, true));
        assert!(home_after(true, NextPrev, false));
        assert!(home_after(false, GotoWorkspace, false));
        assert!(!home_after(true, GotoWorkspace, true));
    }

    #[test]
    fn terminal_commands_leave_home() {
        for c in [
            AppCommand::SplitRight,
            AppCommand::SplitDown,
            AppCommand::ClosePane,
            AppCommand::ToggleZoom,
            AppCommand::Find,
            AppCommand::Clear,
            AppCommand::Reconnect,
            AppCommand::ExportOutput,
            AppCommand::QuickScan,
            AppCommand::AnalyzeDevice,
            AppCommand::ToggleExplorer,
            AppCommand::ToggleMultiExec,
            AppCommand::CloseTab,
            AppCommand::MoveTabLeft,
            AppCommand::MoveTabRight,
        ] {
            assert!(targets_terminal(c), "{c:?}");
        }
        for c in [
            AppCommand::Copy,
            AppCommand::Paste,
            AppCommand::NewSession,
            AppCommand::QuickConnect,
            AppCommand::OpenPalette,
            AppCommand::ToggleAi,
            AppCommand::ShowHome,
            AppCommand::OpenSettings,
            AppCommand::ToggleTftp,
            AppCommand::ToggleHighlight,
            AppCommand::FontBigger,
        ] {
            assert!(!targets_terminal(c), "{c:?}");
        }
    }
}

#[cfg(test)]
mod keyboard_tests {
    use super::*;
    use crate::theme::DARK;
    use egui::{Event, Modifiers, RawInput};
    use facterm_core::profile::SessionProfile;

    fn key(k: Key, m: Modifiers) -> Event {
        Event::Key {
            key: k,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: m,
        }
    }

    fn lib() -> Library {
        let mut l = Library::default();
        for (id, name, folder) in [
            ("a", "core-sw", "Lab"),
            ("b", "edge", "Lab/Core"),
            ("c", "web", ""),
        ] {
            let mut p = SessionProfile::local_default();
            p.id = id.into();
            p.name = name.into();
            p.folder = folder.into();
            l.upsert(p);
        }
        l
    }

    /// Runs Home for one frame per entry of `frames`; returns every action.
    fn run(
        frames: Vec<Vec<Event>>,
        st: &mut HomeState,
        side: &mut SidebarState,
        view: HomeView,
        blocked: bool,
    ) -> Vec<Action> {
        let ctx = egui::Context::default();
        crate::fonts::install_fonts(&ctx);
        let l = lib();
        let statuses = HashMap::new();
        let mut expanded = None;
        let mut out = Vec::new();
        for events in std::iter::once(Vec::new()).chain(frames) {
            // Held modifiers come from ModifiersChanged, not from key events.
            let modifiers = events
                .iter()
                .find_map(|e| match e {
                    Event::Key { modifiers, .. } => Some(*modifiers),
                    _ => None,
                })
                .unwrap_or_default();
            let mut events = events;
            events.insert(0, Event::ModifiersChanged(modifiers));
            let input = RawInput {
                events,
                ..Default::default()
            };
            let mut o = ctx.run_ui(input, |ui| {
                let a = HomeArgs {
                    lib: &l,
                    statuses: &statuses,
                    view,
                    active: None,
                    open_panes: 0,
                    t: &DARK,
                    blocked,
                };
                out.extend(show(ui, st, side, &a, &mut expanded));
            });
            o.textures_delta.clear();
        }
        out
    }

    fn quick_connect_by_enter(view: HomeView) -> Vec<Action> {
        let mut st = HomeState {
            focus_search: true,
            ..Default::default()
        };
        let mut side = SidebarState::default();
        run(
            vec![
                vec![],
                vec![Event::Text("admin@10.0.0.1".into())],
                vec![key(Key::Enter, Modifiers::NONE)],
                vec![],
            ],
            &mut st,
            &mut side,
            view,
            false,
        )
    }

    fn is_quick(a: &[Action]) -> bool {
        a.iter().any(|x| matches!(x, Action::Quick(q) if q.host == "10.0.0.1" && q.user.as_deref() == Some("admin")))
    }

    #[test]
    fn enter_in_search_quick_connects_in_grid() {
        assert!(is_quick(&quick_connect_by_enter(HomeView::Grid)));
    }

    #[test]
    fn enter_in_search_quick_connects_in_list() {
        assert!(is_quick(&quick_connect_by_enter(HomeView::List)));
    }

    #[test]
    fn escape_clears_the_search_then_arrows_move_in_the_grid() {
        let mut st = HomeState {
            focus_search: true,
            ..Default::default()
        };
        let mut side = SidebarState::default();
        let acts = run(
            vec![
                vec![],
                vec![Event::Text("zzz".into())],
                vec![key(Key::Escape, Modifiers::NONE)],
                vec![],
                vec![key(Key::ArrowDown, Modifiers::NONE)],
                vec![key(Key::ArrowRight, Modifiers::NONE)],
                vec![key(Key::Enter, Modifiers::NONE)],
                vec![],
            ],
            &mut st,
            &mut side,
            HomeView::Grid,
            false,
        );
        assert_eq!(side.filter, "");
        // Root: folder "Lab", then host "web": Down selects the first, Right the host.
        assert!(
            acts.iter()
                .any(|a| *a == Action::Session(sidebar::Action::Open("c".into()))),
            "{acts:?}"
        );
    }

    #[test]
    fn grid_keys_ignored_while_a_dialog_is_open() {
        let mut st = HomeState {
            selected: Some(1),
            grid_focus: true,
            ..Default::default()
        };
        let mut side = SidebarState::default();
        let acts = run(
            vec![
                vec![key(Key::Enter, Modifiers::NONE)],
                vec![key(Key::Delete, Modifiers::NONE)],
                vec![Event::Text("/".into()), key(Key::Slash, Modifiers::NONE)],
            ],
            &mut st,
            &mut side,
            HomeView::Grid,
            true,
        );
        assert!(acts.is_empty(), "{acts:?}");
    }

    #[test]
    fn backspace_deletes_and_command_up_opens_the_parent() {
        let mut st = HomeState {
            selected: Some(1),
            grid_focus: true,
            ..Default::default()
        };
        let mut side = SidebarState::default();
        let acts = run(
            vec![vec![key(Key::Backspace, Modifiers::NONE)]],
            &mut st,
            &mut side,
            HomeView::Grid,
            false,
        );
        assert!(
            acts.contains(&Action::Session(sidebar::Action::Delete("c".into()))),
            "{acts:?}"
        );

        let mut st = HomeState {
            folder: "Lab/Core".into(),
            grid_focus: true,
            ..Default::default()
        };
        run(
            vec![vec![key(Key::ArrowUp, Modifiers::COMMAND)]],
            &mut st,
            &mut side,
            HomeView::Grid,
            false,
        );
        assert_eq!(st.folder, "Lab");
    }
}
