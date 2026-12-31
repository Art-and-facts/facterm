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
use crate::shortcuts::Tool;
use crate::theme::{RADIUS_M, RADIUS_S, Tokens};
use crate::ui::session_dialog::FormKind;
use crate::ui::sidebar::{self, SidebarState, SidebarView};
use crate::ui::{icons, kit};
use egui::{Align2, FontId, Key, Rect, Sense, vec2};
use facterm_core::library::{
    Library, QuickTarget, matches_filter, natural_cmp, parse_quick_connect,
};
use facterm_core::profile::{SessionProfile, TagColor};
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
/// Most hosts the "Recent" section shows.
pub const MAX_RECENTS: usize = 4;
const TILE_H: f32 = 36.0;
const TILE_MIN_W: f32 = 156.0;
const TILE_GAP: f32 = 8.0;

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

/// The selection after an arrow key in a grid `cols` wide. Items are numbered
/// through `sections` (their lengths, top to bottom), and each section starts
/// a new line.
pub fn grid_nav(i: usize, sections: &[usize], cols: usize, key: GridKey) -> usize {
    let len: usize = sections.iter().sum();
    if len == 0 {
        return 0;
    }
    let cols = cols.max(1);
    let i = i.min(len - 1);
    match key {
        GridKey::Left => i.saturating_sub(1),
        GridKey::Right => (i + 1).min(len - 1),
        GridKey::Up | GridKey::Down => {
            // Every line as (its first item, how many it holds).
            let mut lines = Vec::new();
            let mut from = 0;
            for n in sections {
                let end = from + n;
                while from < end {
                    let w = cols.min(end - from);
                    lines.push((from, w));
                    from += w;
                }
            }
            let at = lines.partition_point(|(from, _)| *from <= i) - 1;
            let col = i - lines[at].0;
            let to = if key == GridKey::Up {
                at.checked_sub(1)
            } else {
                Some(at + 1)
            };
            match to.and_then(|l| lines.get(l)) {
                Some((from, w)) => from + col.min(w - 1),
                None => i,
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
pub fn looks_like_address(s: &str) -> bool {
    s.contains(['@', ':', '.'])
}

fn host_entry(p: &SessionProfile) -> Entry {
    Entry::Host {
        id: p.id.clone(),
        name: p.name.clone(),
        sub: crate::ui::statusbar::endpoint(p),
        folder: p.folder.clone(),
        icon: icons::for_kind(&p.kind),
        color: p.color,
    }
}

/// The last opened hosts that still exist, newest first.
pub fn recent_entries(lib: &Library, recents: &[String]) -> Vec<Entry> {
    recents
        .iter()
        .filter_map(|id| lib.get(id))
        .take(MAX_RECENTS)
        .map(host_entry)
        .collect()
}

/// What the grid shows: with a search, matching hosts from every folder (and a
/// "Connect to" entry when the text parses as `[user@]host[:port]`); without,
/// the folders and hosts directly in `folder`.
pub fn entries(lib: &Library, folder: &str, search: &str) -> Vec<Entry> {
    let search = search.trim();
    if !search.is_empty() {
        let mut hosts: Vec<&SessionProfile> = lib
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
    let mut hosts: Vec<&SessionProfile> =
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
    /// Opens a tool window.
    Tool(Tool),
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
    /// The keyboard moved the selection: bring its card into view.
    reveal: bool,
}

pub struct HomeArgs<'a> {
    pub lib: &'a Library,
    pub statuses: &'a HashMap<String, PaneStatus>,
    pub view: HomeView,
    pub active: Option<&'a str>,
    pub open_panes: usize,
    /// Profile ids of the last opened hosts, newest first.
    pub recents: &'a [String],
    pub t: &'a Tokens,
    /// A dialog or window is open over Home: it gets the keyboard.
    pub blocked: bool,
}

/// The quick start tiles, in the order of their number keys.
const TILES: [(char, &str); 6] = [
    (icons::HARD_DRIVE, "New SSH host"),
    (icons::TERMINAL, "Local terminal"),
    (icons::USB, "Serial console"),
    (icons::PLUGS, "Telnet"),
    (icons::NETWORK, "Network tools"),
    (icons::IMPORT, "Import sessions"),
];

fn tile_action(i: usize) -> Action {
    match i {
        0 => Action::NewKind(FormKind::Ssh),
        1 => Action::NewKind(FormKind::Local),
        2 => Action::NewKind(FormKind::Serial),
        3 => Action::NewKind(FormKind::Telnet),
        4 => Action::Tool(Tool::NetTools),
        _ => Action::Import,
    }
}

/// The tile whose number key was pressed this frame. On layouts where digits
/// need Shift (AZERTY) the unshifted key in that place counts too.
fn tile_key(ui: &egui::Ui) -> Option<usize> {
    let digit = |k: Key| {
        [
            Key::Num1,
            Key::Num2,
            Key::Num3,
            Key::Num4,
            Key::Num5,
            Key::Num6,
        ]
        .iter()
        .position(|d| *d == k)
    };
    ui.input(|i| {
        i.events.iter().find_map(|e| match e {
            egui::Event::Key {
                key,
                physical_key,
                pressed: true,
                repeat: false,
                modifiers: m,
            } if !(m.alt || m.ctrl || m.command || m.mac_cmd) => {
                digit(*key).or_else(|| physical_key.filter(|_| !m.shift).and_then(digit))
            }
            _ => None,
        })
    })
}

fn tiles(ui: &mut egui::Ui, t: &Tokens, out: &mut Vec<Action>) {
    let w = ui.available_width();
    // Six, three or two in a line, so that no tile is left alone.
    let cols = [6, 3, 2]
        .into_iter()
        .find(|n| (w + TILE_GAP) / *n as f32 - TILE_GAP >= TILE_MIN_W)
        .unwrap_or(1);
    let tile_w = (w + TILE_GAP) / cols as f32 - TILE_GAP;
    let lines = TILES.len().div_ceil(cols) as f32;
    let (area, _) = ui.allocate_exact_size(
        vec2(w, lines * (TILE_H + TILE_GAP) - TILE_GAP),
        Sense::hover(),
    );
    for (i, (icon, label)) in TILES.into_iter().enumerate() {
        let at = vec2(
            (i % cols) as f32 * (tile_w + TILE_GAP),
            (i / cols) as f32 * (TILE_H + TILE_GAP),
        );
        let rect = Rect::from_min_size(area.min + at, vec2(tile_w, TILE_H));
        let resp = ui.interact(rect, ui.scope_id().with(("tile", i)), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
        let k = ui.ctx().animate_bool_with_time(
            resp.id.with("h"),
            resp.hovered(),
            kit::anim_time(ui.ctx()),
        );
        let p = ui.painter();
        p.rect_filled(rect, RADIUS_S, t.selected().gamma_multiply(0.7 * k));
        let line = if resp.has_focus() { t.ring() } else { t.border };
        kit::hairline(p, rect, RADIUS_S, line);
        let mid = rect.center().y;
        icons::paint(
            p,
            egui::pos2(rect.left() + 20.0, mid),
            icon,
            kit::ICON,
            t.text_dim,
        );
        let cap = kit::keycap(
            p,
            egui::pos2(rect.right() - 8.0, mid),
            &(i + 1).to_string(),
            t,
        );
        let font = FontId::proportional(kit::BODY);
        let x = rect.left() + 36.0;
        let text = sidebar::elide(ui, label, &font, cap.left() - 8.0 - x);
        ui.painter()
            .text(egui::pos2(x, mid), Align2::LEFT_CENTER, text, font, t.text);
        if resp.clicked() {
            out.push(tile_action(i));
        }
    }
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
    let empty = a.lib.profiles.is_empty() && a.lib.folders.is_empty();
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
        ui.label(egui::RichText::new("Hosts").font(kit::semibold(24.0)));
        if !empty {
            ui.add_space(2.0);
            ui.label(
                egui::RichText::new(a.lib.profiles.len().to_string())
                    .size(14.0)
                    .color(t.text_dim),
            );
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let caret = kit::icon_button(
                ui,
                icons::CARET_DOWN,
                "New session of another type",
                false,
                t,
            );
            egui::Popup::menu(&caret).show(|ui| new_kind_menu(ui, t, &mut out));
            ui.spacing_mut().item_spacing.x = 12.0;
            // The empty library has its own "New host" in the middle.
            if !empty && kit::primary_button_icon(ui, icons::PLUS, "New host", t).clicked() {
                out.push(Action::NewKind(FormKind::Ssh));
            }
            let mut view = a.view;
            if kit::segmented_icons(
                ui,
                &mut view,
                &[
                    (HomeView::List, icons::LIST, "List"),
                    (HomeView::Grid, icons::GRID, "Cards"),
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

    let searching = !side.filter.trim().is_empty();
    let as_list = a.view == HomeView::List;
    // Where the tiles and the recent hosts show. The list has no folders to enter.
    let at_root = !searching && (as_list || st.folder.is_empty());
    if at_root
        && keys_ok
        && !typing
        && !search_keys
        && !egui::Popup::is_any_open(ui.ctx())
        && let Some(i) = tile_key(ui)
    {
        out.push(tile_action(i));
    }
    if empty && !searching {
        tiles(ui, t, &mut out);
        empty_state(ui, t, &mut out);
        return out;
    }

    let mut list = if at_root {
        recent_entries(a.lib, a.recents)
    } else {
        Vec::new()
    };
    let n_recent = list.len();
    if !as_list || searching {
        list.append(&mut entries(a.lib, &st.folder, &side.filter));
    }
    // A host can be there twice: as a recent one and in its place.
    let only_host = |list: &[Entry]| {
        let mut hosts = list.iter().filter_map(|e| match e {
            Entry::Host { id, .. } => Some((id, e)),
            _ => None,
        });
        let (id, first) = hosts.next()?;
        hosts.all(|(other, _)| other == id).then(|| first.clone())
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
            None if !as_list && !list.is_empty() => {
                st.selected = Some(0);
                st.grid_focus = true;
                if !searching {
                    // This Enter only moves into the grid: the first card may
                    // be a recent host, and opening it takes a second one.
                    ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Enter));
                }
            }
            None => {}
        }
        st.search_was_focused = false;
    }

    // The arrows cover the cards; in list mode those are the recent hosts,
    // and the tree below them has its own keys.
    let sections = sections(&list, n_recent, searching);
    let cards = if as_list && searching { 0 } else { list.len() };
    let cols = columns(full.width());
    if as_list && side.has_focus() {
        st.grid_focus = false;
        st.selected = None;
    }
    let mut to_tree = false;

    // Breadcrumb.
    if !as_list && !searching && !st.folder.is_empty() {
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
            if crumb(ui, "All hosts", false).clicked() {
                st.folder.clear();
                st.selected = None;
            }
            let folder = st.folder.clone();
            let parts: Vec<&str> = folder.split('/').filter(|p| !p.is_empty()).collect();
            for (i, part) in parts.iter().enumerate() {
                ui.label(icons::rich(icons::CARET_RIGHT, 11.0).color(t.text_dim));
                let path = parts[..=i].join("/");
                if crumb(ui, part, i + 1 == parts.len()).clicked() {
                    st.folder = path;
                    st.selected = None;
                }
            }
        });
        ui.add_space(8.0);
    }

    // Keyboard in the grid. Down from the search moves into it.
    if s_down && cards == 0 {
        to_tree = as_list;
    } else if s_down {
        st.selected = Some(0);
        st.grid_focus = true;
        st.reveal = true;
        side.set_focus(false);
        st.search_was_focused = false;
        ui.ctx().memory_mut(|m| m.surrender_focus(search_id));
    } else if keys_ok
        && !typing
        && !s_esc
        && (st.grid_focus || !(search_keys || (as_list && side.has_focus())))
    {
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
                let lens: Vec<usize> = sections.iter().map(|(_, n)| *n).collect();
                let to = st.selected.map_or(0, |cur| grid_nav(cur, &lens, cols, k));
                to_tree |= as_list && k == GridKey::Down && st.selected == Some(to);
                st.selected = Some(to);
                st.reveal = true;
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
        if let Some(e) = st
            .selected
            .filter(|i| *i < cards)
            .and_then(|i| list.get(i))
            .cloned()
        {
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
        if cmd_up && !as_list && !searching && !st.folder.is_empty() {
            st.folder = parent(&st.folder).to_string();
            st.selected = None;
        }
    }
    if st.selected.is_some_and(|i| i >= cards) {
        st.selected = cards.checked_sub(1);
    }

    let card_w = ((full.width() - 2.0 * PAD - GAP * (cols as f32 - 1.0)) / cols as f32).max(120.0);
    if as_list {
        if to_tree {
            st.grid_focus = false;
            st.selected = None;
            side.focus_first(a.lib, expanded);
            // The tree reads this frame's keys too: this one is spent.
            ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::ArrowDown));
            ui.ctx().memory_mut(|m| m.surrender_focus(search_id));
        }
        if at_root {
            tiles(ui, t, &mut out);
            ui.add_space(12.0);
            card_grid(ui, &list, &sections, cols, card_w, st, a, &mut out);
            if n_recent > 0 {
                kit::section_header(ui, "Hosts", t);
            }
        } else if let Some(e @ Entry::Quick(_)) = list.first() {
            card(
                ui,
                usize::MAX,
                e,
                card_w.max(CARD_W * 2.0).min(inner.width()),
                st,
                a,
                &mut out,
            );
            ui.add_space(8.0);
        }
        if st.grid_focus {
            side.set_focus(false);
        }
        let view = SidebarView {
            lib: a.lib,
            statuses: a.statuses,
            active: a.active,
            open_panes: a.open_panes,
            t,
            embedded: true,
        };
        // A dialog owns the keyboard: the tree gets it back afterwards.
        let had_focus = side.has_focus();
        if a.blocked {
            side.set_focus(false);
        }
        // The plates line up with the tiles, their inset hangs outside.
        let area = ui.available_rect_before_wrap().expand2(vec2(6.0, 0.0));
        let acts = ui
            .scope_builder(egui::UiBuilder::new().max_rect(area), |ui| {
                side.show(ui, &view, expanded)
            })
            .inner;
        if a.blocked && had_focus {
            side.set_focus(true);
        }
        out.extend(acts.into_iter().map(Action::Session));
        return out;
    }

    egui::ScrollArea::vertical()
        .id_salt("home-grid")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if at_root {
                tiles(ui, t, &mut out);
                ui.add_space(12.0);
            }
            if searching && !list.iter().any(|e| matches!(e, Entry::Host { .. })) {
                ui.label(
                    egui::RichText::new(format!("No saved host matches “{}”.", side.filter.trim()))
                        .color(t.text_dim),
                );
                ui.add_space(8.0);
            }
            card_grid(ui, &list, &sections, cols, card_w, st, a, &mut out);
            ui.add_space(PAD - GAP);
        });
    out
}

/// The titled groups of `list`, top to bottom, with their lengths.
fn sections(list: &[Entry], n_recent: usize, searching: bool) -> Vec<(&'static str, usize)> {
    let mut out: Vec<(&'static str, usize)> = Vec::new();
    for (i, e) in list.iter().enumerate() {
        let title = match e {
            _ if i < n_recent => "Recent",
            Entry::Quick(_) => "Connect",
            Entry::Folder { .. } => "Folders",
            Entry::Host { .. } if searching => "Results",
            Entry::Host { .. } => "Hosts",
        };
        match out.last_mut() {
            Some((last, n)) if *last == title => *n += 1,
            _ => out.push((title, 1)),
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn card_grid(
    ui: &mut egui::Ui,
    list: &[Entry],
    sections: &[(&str, usize)],
    cols: usize,
    card_w: f32,
    st: &mut HomeState,
    a: &HomeArgs,
    out: &mut Vec<Action>,
) {
    let mut idx = 0;
    for (title, n) in sections {
        kit::section_header(ui, title, a.t);
        let end = idx + n;
        while idx < end {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = GAP;
                for _ in 0..cols.min(end - idx) {
                    card(ui, idx, &list[idx], card_w, st, a, out);
                    idx += 1;
                }
            });
            ui.add_space(GAP - ui.spacing().item_spacing.y);
        }
        ui.add_space(8.0);
    }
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
    if selected && st.reveal {
        resp.scroll_to_me(None);
        st.reveal = false;
    }
    let k = ui.ctx().animate_bool_with_time(
        resp.id.with("h"),
        resp.hovered(),
        kit::anim_time(ui.ctx()),
    );
    let p = ui.painter();
    p.rect_filled(rect, RADIUS_M, t.selected().gamma_multiply(0.7 * k));
    let line = if selected || resp.has_focus() {
        t.ring()
    } else {
        t.border
    };
    kit::hairline(p, rect, RADIUS_M, line);
    let icon_at = rect.left_center() + vec2(26.0, 0.0);
    let text_x = rect.left() + 48.0;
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
            icons::FOLDER,
            t.text_dim,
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
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, &name));
    icons::paint(p, icon_at, icon, 20.0, tint);
    // Room at the right for the status dot or the chevron.
    let marked = status.is_some() || matches!(e, Entry::Folder { .. });
    let max_w = rect.right() - text_x - if marked { 28.0 } else { 14.0 };
    let name_font = kit::medium(kit::BODY);
    let name = sidebar::elide(ui, &name, &name_font, max_w);
    ui.painter().text(
        egui::pos2(text_x, rect.center().y - 9.0),
        Align2::LEFT_CENTER,
        name,
        name_font,
        t.text,
    );
    let sub_font = FontId::proportional(kit::META);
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
            rect.right_center() - vec2(16.0, 0.0),
            Some(s),
            t,
        );
    }
    if matches!(e, Entry::Folder { .. }) {
        icons::paint(
            ui.painter(),
            rect.right_center() - vec2(16.0, 0.0),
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
    // Icon, sentence and button, centred in what is left of the screen.
    ui.add_space(((ui.available_height() - 120.0) / 2.0).max(24.0));
    ui.vertical_centered(|ui| {
        ui.label(icons::rich(icons::HARD_DRIVES, 28.0).color(t.text_dim));
        ui.add_space(6.0);
        ui.label(
            egui::RichText::new(
                "No hosts yet. Save the devices you connect to and they show here.",
            )
            .size(kit::BODY)
            .color(t.text_dim),
        );
        ui.add_space(10.0);
        if kit::primary_button_icon(ui, icons::PLUS, "New host", t).clicked() {
            out.push(Action::NewKind(FormKind::Ssh));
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
        let one = &[10][..];
        assert_eq!(grid_nav(1, one, 4, Down), 5);
        assert_eq!(
            grid_nav(6, one, 4, Down),
            9,
            "partial last row: go to its end"
        );
        assert_eq!(grid_nav(9, one, 4, Down), 9);
        assert_eq!(grid_nav(5, one, 4, Up), 1);
        assert_eq!(grid_nav(2, one, 4, Up), 2);
        assert_eq!(grid_nav(0, one, 4, Left), 0);
        assert_eq!(grid_nav(3, one, 4, Right), 4);
        assert_eq!(grid_nav(9, one, 4, Right), 9);
        assert_eq!(grid_nav(0, &[], 4, Down), 0);
    }

    #[test]
    fn grid_nav_keeps_the_column_across_sections() {
        use GridKey::*;
        // Lines: 0 1 | 2 3 4 | 5 6 7 8 | 9
        let s = &[2, 3, 5][..];
        assert_eq!(grid_nav(1, s, 4, Down), 3);
        assert_eq!(grid_nav(4, s, 4, Down), 7);
        assert_eq!(grid_nav(4, s, 4, Up), 1, "short line: its last card");
        assert_eq!(grid_nav(5, s, 4, Up), 2);
        assert_eq!(grid_nav(8, s, 4, Down), 9);
        assert_eq!(grid_nav(1, s, 4, Right), 2);
    }

    #[test]
    fn recents_keep_their_order_and_skip_deleted_hosts() {
        let l = lib(["a", "b", "c", "d", "e"]
            .map(|id| host(id, id, "Lab"))
            .to_vec());
        let ids = |recents: &[&str]| -> Vec<String> {
            let recents: Vec<String> = recents.iter().map(|s| s.to_string()).collect();
            recent_entries(&l, &recents)
                .into_iter()
                .map(|e| match e {
                    Entry::Host { id, .. } => id,
                    other => panic!("{other:?}"),
                })
                .collect()
        };
        assert_eq!(ids(&["c", "gone", "a"]), ["c", "a"]);
        assert_eq!(
            ids(&["gone", "e", "d", "c", "b", "a"]),
            ["e", "d", "c", "b"]
        );
        assert!(ids(&["gone"]).is_empty());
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
        run_with(&lib(), &[], frames, st, side, view, blocked)
    }

    fn run_with(
        l: &Library,
        recents: &[&str],
        frames: Vec<Vec<Event>>,
        st: &mut HomeState,
        side: &mut SidebarState,
        view: HomeView,
        blocked: bool,
    ) -> Vec<Action> {
        let ctx = egui::Context::default();
        crate::fonts::install_fonts(&ctx);
        let recents: Vec<String> = recents.iter().map(|s| s.to_string()).collect();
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
                    lib: l,
                    statuses: &statuses,
                    view,
                    active: None,
                    open_panes: 0,
                    recents: &recents,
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

    fn press(k: Key) -> Vec<Event> {
        vec![key(k, Modifiers::NONE)]
    }

    fn open(id: &str) -> Action {
        Action::Session(sidebar::Action::Open(id.into()))
    }

    #[test]
    fn digits_open_the_tiles() {
        for view in [HomeView::Grid, HomeView::List] {
            let acts = run(
                [
                    Key::Num1,
                    Key::Num2,
                    Key::Num3,
                    Key::Num4,
                    Key::Num5,
                    Key::Num6,
                    Key::Num7,
                ]
                .map(press)
                .to_vec(),
                &mut HomeState::default(),
                &mut SidebarState::default(),
                view,
                false,
            );
            assert_eq!(
                acts,
                [
                    Action::NewKind(FormKind::Ssh),
                    Action::NewKind(FormKind::Local),
                    Action::NewKind(FormKind::Serial),
                    Action::NewKind(FormKind::Telnet),
                    Action::Tool(Tool::NetTools),
                    Action::Import,
                ]
            );
        }
    }

    #[test]
    fn digits_of_an_azerty_keyboard_open_the_tiles_unshifted() {
        let e = Event::Key {
            key: Key::Quote,
            physical_key: Some(Key::Num3),
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        let acts = run(
            vec![vec![e]],
            &mut HomeState::default(),
            &mut SidebarState::default(),
            HomeView::Grid,
            false,
        );
        assert_eq!(acts, [Action::NewKind(FormKind::Serial)]);
    }

    #[test]
    fn digits_are_text_in_the_search_and_belong_to_an_open_dialog() {
        let mut st = HomeState {
            focus_search: true,
            ..Default::default()
        };
        let digit = vec![Event::Text("2".into()), key(Key::Num2, Modifiers::NONE)];
        let mut side = SidebarState::default();
        let acts = run(
            vec![vec![], digit.clone()],
            &mut st,
            &mut side,
            HomeView::Grid,
            false,
        );
        assert!(acts.is_empty(), "{acts:?}");
        assert_eq!(side.filter, "2");

        let acts = run(
            vec![digit],
            &mut HomeState::default(),
            &mut SidebarState::default(),
            HomeView::Grid,
            true,
        );
        assert!(acts.is_empty(), "{acts:?}");
    }

    #[test]
    fn digits_do_nothing_inside_a_folder() {
        let mut st = HomeState {
            folder: "Lab".into(),
            ..Default::default()
        };
        let acts = run(
            vec![press(Key::Num1)],
            &mut st,
            &mut SidebarState::default(),
            HomeView::Grid,
            false,
        );
        assert!(acts.is_empty(), "{acts:?}");
    }

    #[test]
    fn arrows_go_through_recents_then_folders_then_hosts() {
        // Lines: recent "b" and "a" | folder "Lab" | host "web".
        let after = |keys: &[Key]| {
            let mut st = HomeState {
                focus_search: true,
                ..Default::default()
            };
            let frames = std::iter::once(vec![])
                .chain(keys.iter().map(|k| press(*k)))
                .collect();
            let acts = run_with(
                &lib(),
                &["b", "gone", "a"],
                frames,
                &mut st,
                &mut SidebarState::default(),
                HomeView::Grid,
                false,
            );
            (acts, st.folder)
        };
        use Key::{ArrowDown, ArrowRight, ArrowUp, Enter};
        assert_eq!(after(&[ArrowDown, Enter]).0, [open("b")]);
        assert_eq!(after(&[ArrowDown, ArrowRight, Enter]).0, [open("a")]);
        assert_eq!(after(&[ArrowDown, ArrowDown, Enter]).1, "Lab");
        assert_eq!(
            after(&[ArrowDown, ArrowDown, ArrowDown, Enter]).0,
            [open("c")]
        );
        assert_eq!(
            after(&[ArrowDown, ArrowDown, ArrowUp, Enter]).0,
            [open("b")]
        );
    }

    #[test]
    fn enter_in_an_empty_search_does_not_open_a_recent_host() {
        let mut st = HomeState {
            focus_search: true,
            ..Default::default()
        };
        let acts = run_with(
            &lib(),
            &["b", "a"],
            vec![vec![], press(Key::Enter), vec![]],
            &mut st,
            &mut SidebarState::default(),
            HomeView::Grid,
            false,
        );
        assert!(acts.is_empty(), "{acts:?}");
        assert_eq!(st.selected, Some(0));
    }

    #[test]
    fn list_arrows_go_from_the_recents_into_the_tree() {
        let after = |keys: &[Key]| {
            let mut st = HomeState {
                focus_search: true,
                ..Default::default()
            };
            let frames = std::iter::once(vec![])
                .chain(keys.iter().map(|k| press(*k)))
                .collect();
            run_with(
                &lib(),
                &["b"],
                frames,
                &mut st,
                &mut SidebarState::default(),
                HomeView::List,
                false,
            )
        };
        use Key::{ArrowDown, End, Enter};
        assert_eq!(after(&[ArrowDown, Enter]), [open("b")]);
        // The first Down past the recents lands on the tree's first row.
        assert_eq!(
            after(&[ArrowDown, ArrowDown, Enter]),
            [Action::Session(sidebar::Action::ExpandedChanged)]
        );
        assert_eq!(after(&[ArrowDown, ArrowDown, End, Enter]), [open("c")]);
    }

    #[test]
    fn list_keys_ignored_while_a_dialog_is_open() {
        let mut side = SidebarState::default();
        side.focus_first(&lib(), &None);
        let acts = run(
            vec![press(Key::End), press(Key::Enter), press(Key::Delete)],
            &mut HomeState::default(),
            &mut side,
            HomeView::List,
            true,
        );
        assert!(acts.is_empty(), "{acts:?}");
        assert!(side.has_focus(), "the tree gets the keyboard back");
    }

    #[test]
    fn an_empty_library_offers_the_tiles_and_one_new_host_button() {
        use egui_kittest::kittest::Queryable;
        let acts = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let seen = acts.clone();
        let (l, statuses) = (Library::default(), HashMap::new());
        let (mut st, mut side, mut expanded) = (
            HomeState::default(),
            SidebarState::default(),
            None::<Vec<String>>,
        );
        let mut fonts = false;
        let mut h = egui_kittest::Harness::builder()
            .with_size(vec2(1000.0, 700.0))
            .build_ui(move |ui| {
                if !std::mem::replace(&mut fonts, true) {
                    crate::fonts::install_fonts(ui.ctx());
                    return;
                }
                let a = HomeArgs {
                    lib: &l,
                    statuses: &statuses,
                    view: HomeView::Grid,
                    active: None,
                    open_panes: 0,
                    recents: &[],
                    t: &DARK,
                    blocked: false,
                };
                seen.borrow_mut()
                    .extend(show(ui, &mut st, &mut side, &a, &mut expanded));
            });
        h.run_steps(2);
        h.get_by_label("New host"); // fails when there are two
        h.get_by_label("Network tools").click();
        h.run_steps(2);
        assert_eq!(*acts.borrow(), [Action::Tool(Tool::NetTools)]);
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
