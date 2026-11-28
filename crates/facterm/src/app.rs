//! Top-level application state and frame layout.

use crate::connect::{ConnectDeps, KnownHostsFile, transport_for};
use crate::library::{LibraryState, import_summary};
use crate::persist::Debounce;
use crate::session::{PaneStatus, SessionRuntime};
use crate::settings::{FONT_DEFAULT, FONT_MAX, FONT_MIN, Settings};
use crate::shortcuts::{AppCommand, Os, take_commands};
use crate::theme::{self, Tokens};
use crate::ui::dialogs::{self, Answer, Modal, Pending};
use crate::ui::panes::{self, PaneEvent, PaneOpts};
use crate::ui::session_dialog::{self, Form, Outcome};
use crate::ui::sidebar::{self, SessionDrag, SidebarState, SidebarView};
use crate::ui::statusbar;
use crate::ui::tabbar::{self, TabBarAction, TabInfo};
use crate::ui::toolbar::{self, ToolbarState, ToolbarView};
use egui::{Align2, FontFamily, FontId, vec2};
use facterm_core::layout::{PaneId, PaneNode, Rect01, SplitDir, neighbour};
use facterm_core::profile::SessionProfile;
use facterm_core::store::{LoadOutcome, Store};
use facterm_core::transport::TermSize;
use facterm_core::workspace::{Tab, Workspace, WorkspaceState};
use facterm_term::model::Match;
use facterm_term::view;
use std::collections::HashMap;
use std::sync::Arc;

/// File name (without .json) of the saved workspaces and layout.
const WORKSPACES_FILE: &str = "workspaces";
const SAVE_QUIET: std::time::Duration = std::time::Duration::from_millis(300);

struct FindState {
    pane: PaneId,
    query: String,
    matches: Vec<Match>,
    active: Option<usize>,
    focus_input: bool,
}

pub struct FactermApp {
    _rt: tokio::runtime::Runtime,
    sessions: SessionRuntime,
    pub(crate) library: LibraryState,
    known_hosts: Arc<KnownHostsFile>,
    pub(crate) state: WorkspaceState,
    store: Store,
    pub(crate) settings: Settings,
    saved_settings: Settings,
    layout_save: Debounce,
    /// False when the layout file exists but could not be read: never save over it.
    layout_writable: bool,
    settings_writable: bool,
    /// A one-line notice shown above the panes (e.g. a layout file that could not be read).
    notice: Option<String>,
    os: Os,
    tokens: Tokens,
    smoke: crate::smoke::Smoke,
    /// Last known terminal size of each pane, used to start new sessions at the right size.
    sizes: HashMap<PaneId, TermSize>,
    grab_focus: Option<PaneId>,
    terminal_focused: bool,
    find: Option<FindState>,
    clipboard: Option<arboard::Clipboard>,
    sidebar_ui: SidebarState,
    toolbar_ui: ToolbarState,
    /// The open session dialog, if any.
    dialog: Option<Form>,
    /// The open confirm / prompt dialog, if any.
    modal: Option<Modal>,
}

/// Where a session dropped on a pane goes (baseline §9.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropZone {
    Left,
    Right,
    Top,
    Bottom,
    Center,
}

pub fn drop_zone(rect: egui::Rect, pos: egui::Pos2) -> DropZone {
    let fx = (pos.x - rect.left()) / rect.width().max(1.0);
    let fy = (pos.y - rect.top()) / rect.height().max(1.0);
    if fx < 0.25 {
        DropZone::Left
    } else if fx > 0.75 {
        DropZone::Right
    } else if fy < 0.25 {
        DropZone::Top
    } else if fy > 0.75 {
        DropZone::Bottom
    } else {
        DropZone::Center
    }
}

/// The part of `rect` a drop into `zone` would cover.
pub fn zone_preview(rect: egui::Rect, zone: DropZone) -> egui::Rect {
    let (w, h) = (rect.width() / 2.0, rect.height() / 2.0);
    match zone {
        DropZone::Left => egui::Rect::from_min_size(rect.min, vec2(w, rect.height())),
        DropZone::Right => {
            egui::Rect::from_min_size(rect.min + vec2(w, 0.0), vec2(w, rect.height()))
        }
        DropZone::Top => egui::Rect::from_min_size(rect.min, vec2(rect.width(), h)),
        DropZone::Bottom => {
            egui::Rect::from_min_size(rect.min + vec2(0.0, h), vec2(rect.width(), h))
        }
        DropZone::Center => rect,
    }
}

/// The local account name, used when quick connect has no `user@`.
fn local_user() -> String {
    std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .unwrap_or_default()
}

impl FactermApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> FactermApp {
        crate::fonts::install_fonts(&cc.egui_ctx);
        let store = Store::new(
            std::env::var_os("FACTERM_DATA_DIR")
                .map(std::path::PathBuf::from)
                .unwrap_or_else(Store::default_dir),
        );
        let mut notices = Vec::new();
        let settings_out = store.load::<Settings>(Settings::FILE);
        let settings_writable = !matches!(settings_out, LoadOutcome::Failed { .. });
        match &settings_out {
            LoadOutcome::Failed { error, .. } => notices.push(format!(
                "Settings could not be read ({error}). Changes will not be saved this session."
            )),
            LoadOutcome::Recovered { moved_to, .. } => notices.push(format!(
                "Your settings could not be read and were moved to {}.",
                moved_to.display()
            )),
            _ => {}
        }
        let settings = settings_out.into_value().normalized();
        let mut layout_writable = true;
        let (mut state, notice) = match store.load::<WorkspaceState>(WORKSPACES_FILE) {
            LoadOutcome::Loaded(s) | LoadOutcome::Missing(s) => (s, None),
            LoadOutcome::Failed { value, error } => {
                layout_writable = false;
                (
                    value,
                    Some(format!(
                        "Your saved layout could not be read ({error}). It was left untouched, and layout changes will not be saved this session."
                    )),
                )
            }
            LoadOutcome::Recovered { value, moved_to } => (
                value,
                Some(format!(
                    "Your saved layout could not be read and was moved to {}.",
                    moved_to.display()
                )),
            ),
        };
        state.repair();
        notices.extend(notice);

        // Secrets: the OS keychain, except for throwaway data folders (tests,
        // smoke runs), which use an encrypted file there.
        let (secrets, secret_notice) = if std::env::var_os("FACTERM_DATA_DIR").is_some() {
            facterm_core::secrets::open_store(store.dir(), false)
        } else {
            facterm_core::secrets::open_store(
                store.dir(),
                facterm_core::secrets::keychain_available(),
            )
        };
        notices.extend(secret_notice);
        let (mut library, lib_notice) =
            LibraryState::load(Store::new(store.dir().to_path_buf()), secrets);
        notices.extend(lib_notice);
        let (known_hosts, kh_notice) = KnownHostsFile::load(Store::new(store.dir().to_path_buf()));
        notices.extend(kh_notice);
        let mut settings = settings;
        if library.first_run {
            if let Some(dir) = facterm_core::import::netpet::netpet_dir()
                .filter(|d| d.join(facterm_core::import::netpet::FILE_NAME).is_file())
            {
                let mut kh = known_hosts.hosts.lock();
                match library.import_netpet(&dir, &mut kh) {
                    Ok(r) => {
                        if let Some(ai) = r.ai.clone() {
                            settings.ai = Some(crate::settings::AiPrefs {
                                provider: ai.provider,
                                model: ai.model,
                                base_url: ai.base_url,
                            });
                        }
                        notices.push(import_summary(&r));
                    }
                    Err(e) => notices.push(format!(
                        "Your sessions from the previous facterm (Electron) app could not be imported: {e}"
                    )),
                }
            } else {
                let _ = library.save();
            }
            known_hosts.save();
        }
        let notice = (!notices.is_empty()).then(|| notices.join(" "));
        let layout_json = serde_json::to_string(&state).unwrap_or_default();
        let tokens = theme::tokens(theme::resolve(settings.theme, theme::os_dark(&cc.egui_ctx)));
        theme::apply(&cc.egui_ctx, &tokens);
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("facterm-io")
            .enable_all()
            .build()
            .expect("tokio runtime");
        let sessions = SessionRuntime::new(rt.handle().clone(), cc.egui_ctx.clone());
        let mut app = FactermApp {
            _rt: rt,
            sessions,
            library,
            known_hosts: Arc::new(known_hosts),
            state,
            store,
            saved_settings: settings.clone(),
            settings,
            layout_save: Debounce::new(layout_json, SAVE_QUIET),
            layout_writable,
            settings_writable,
            notice,
            os: Os::current(),
            tokens,
            smoke: crate::smoke::Smoke::from_env(),
            sizes: HashMap::new(),
            grab_focus: None,
            terminal_focused: false,
            find: None,
            clipboard: arboard::Clipboard::new().ok(),
            sidebar_ui: SidebarState::default(),
            toolbar_ui: ToolbarState::default(),
            dialog: None,
            modal: None,
        };
        if let Some(name) = app.smoke.open.take() {
            let id = app
                .library
                .lib
                .profiles
                .iter()
                .find(|p| p.name == name)
                .map(|p| p.id.clone());
            if let Some(id) = id {
                app.open_profile(&id);
            }
        } else if app.smoke.input.is_some() || app.smoke.layout.is_some() {
            app.new_local_tab();
            if let Some(n) = app.smoke.layout {
                for i in 0..n {
                    app.split(if i % 2 == 0 {
                        SplitDir::Row
                    } else {
                        SplitDir::Col
                    });
                }
            }
        }
        app
    }

    fn ws(&self) -> &Workspace {
        &self.state.workspaces[self.state.active]
    }

    fn ws_mut(&mut self) -> &mut Workspace {
        let i = self.state.active;
        &mut self.state.workspaces[i]
    }

    fn active_tab(&self) -> Option<&Tab> {
        let ws = self.ws();
        ws.tabs.get(ws.active_tab)
    }

    fn active_tab_mut(&mut self) -> Option<&mut Tab> {
        let ws = self.ws_mut();
        let i = ws.active_tab;
        ws.tabs.get_mut(i)
    }

    fn focused_pane(&self) -> Option<PaneId> {
        self.active_tab().map(|t| t.focused)
    }

    fn size_hint(&self) -> TermSize {
        self.focused_pane()
            .and_then(|p| self.sizes.get(&p).copied())
            .unwrap_or_default()
    }

    fn start(&mut self, pane: PaneId, profile: &SessionProfile) {
        let size = self
            .sizes
            .get(&pane)
            .copied()
            .unwrap_or_else(|| self.size_hint());
        // Connect with the saved session as it is now, not the pane's snapshot.
        let profile = self.library.resolve(profile);
        let deps = ConnectDeps {
            library: &self.library.lib,
            secrets: self.library.secrets.as_ref(),
            host_keys: self.known_hosts.clone(),
        };
        let transport = transport_for(&profile, &deps).unwrap_or_else(crate::session::failed);
        self.sessions.start(pane, transport, size);
    }

    pub fn new_tab(&mut self, profile: SessionProfile) {
        let pane = PaneId(self.state.alloc_id());
        let id = self.state.alloc_id();
        self.start(pane, &profile);
        let explorer = matches!(profile.kind, facterm_core::profile::SessionKind::Ssh(_));
        let ws = self.ws_mut();
        ws.tabs.push(Tab {
            id,
            title: None,
            root: PaneNode::Leaf { pane, profile },
            focused: pane,
            zoomed: None,
            explorer,
        });
        ws.active_tab = ws.tabs.len() - 1;
        self.grab_focus = Some(pane);
    }

    pub fn new_local_tab(&mut self) {
        self.new_tab(SessionProfile::local_default());
    }

    fn split(&mut self, dir: SplitDir) {
        let Some(target) = self.focused_pane() else {
            self.new_local_tab();
            return;
        };
        self.split_pane(target, dir);
    }

    fn split_pane(&mut self, target: PaneId, dir: SplitDir) {
        let new = PaneId(self.state.alloc_id());
        let Some(tab) = self.active_tab_mut() else {
            return;
        };
        let Some(profile) = tab.root.profile(target).cloned() else {
            return;
        };
        if tab.root.split(target, dir, new, profile.clone(), false) {
            tab.focused = new;
            tab.zoomed = None;
            self.start(new, &profile);
            self.grab_focus = Some(new);
        }
    }

    fn close_pane(&mut self, pane: PaneId) {
        self.sessions.close(pane);
        self.sizes.remove(&pane);
        if self.find.as_ref().is_some_and(|f| f.pane == pane) {
            self.find = None;
        }
        let ws = self.ws_mut();
        let Some(ti) = ws.tabs.iter().position(|t| t.root.contains(pane)) else {
            return;
        };
        let tab = &mut ws.tabs[ti];
        let root = std::mem::replace(
            &mut tab.root,
            PaneNode::Leaf {
                pane: PaneId(0),
                profile: SessionProfile::local_default(),
            },
        );
        match root.remove(pane) {
            Some(rest) => {
                tab.root = rest;
                if tab.zoomed == Some(pane) {
                    tab.zoomed = None;
                }
                if tab.focused == pane {
                    tab.focused = tab.root.leaves()[0];
                }
                let f = tab.focused;
                self.grab_focus = Some(f);
            }
            None => self.remove_tab(ti),
        }
    }

    fn remove_tab(&mut self, ti: usize) {
        let ws = self.ws_mut();
        if ti >= ws.tabs.len() {
            return;
        }
        let tab = ws.tabs.remove(ti);
        if ws.active_tab >= ws.tabs.len() {
            ws.active_tab = ws.tabs.len().saturating_sub(1);
        } else if ws.active_tab > ti {
            ws.active_tab -= 1;
        }
        for p in tab.root.leaves() {
            self.sessions.close(p);
            self.sizes.remove(&p);
        }
        if self.find.as_ref().is_some_and(|f| {
            !self
                .state
                .workspaces
                .iter()
                .any(|w| w.tabs.iter().any(|t| t.root.contains(f.pane)))
        }) {
            self.find = None;
        }
        self.grab_focus = self.focused_pane();
    }

    fn select_tab(&mut self, i: usize) {
        let ws = self.ws_mut();
        if i < ws.tabs.len() {
            ws.active_tab = i;
            self.grab_focus = self.focused_pane();
        }
    }

    fn connect(&mut self, pane: PaneId) {
        let profile = self
            .ws()
            .tabs
            .iter()
            .find_map(|t| t.root.profile(pane).cloned());
        if let Some(p) = profile {
            self.start(pane, &p);
            if let Some(tab) = self.active_tab_mut()
                && tab.root.contains(pane)
            {
                tab.focused = pane;
            }
            self.grab_focus = Some(pane);
        }
    }

    fn copy(&mut self, ctx: &egui::Context, pane: PaneId) {
        if let Some(m) = self.sessions.model(pane)
            && let Some(text) = view::selection_text(&m.lock())
        {
            ctx.copy_text(text);
        }
    }

    fn read_clipboard(&mut self) -> Option<String> {
        if self.clipboard.is_none() {
            self.clipboard = arboard::Clipboard::new().ok();
        }
        self.clipboard
            .as_mut()?
            .get_text()
            .ok()
            .filter(|s| !s.is_empty())
    }

    fn paste(&mut self, pane: PaneId) {
        let Some(text) = self.read_clipboard() else {
            return;
        };
        let Some(model) = self.sessions.model(pane) else {
            return;
        };
        if !matches!(self.sessions.status(pane), PaneStatus::Connected) {
            return;
        }
        let mode = model.lock().mode();
        self.sessions
            .input(pane, facterm_term::keys::encode_paste(&text, mode));
    }

    fn open_find(&mut self, pane: PaneId) {
        match &mut self.find {
            Some(f) if f.pane == pane => f.focus_input = true,
            _ => {
                self.find = Some(FindState {
                    pane,
                    query: String::new(),
                    matches: Vec::new(),
                    active: None,
                    focus_input: true,
                })
            }
        }
    }

    fn close_find(&mut self) {
        if let Some(f) = self.find.take() {
            self.grab_focus = Some(f.pane);
        }
    }

    fn refresh_find(&mut self) {
        let Some(f) = &mut self.find else { return };
        let Some(model) = self.sessions.model(f.pane) else {
            f.matches.clear();
            f.active = None;
            return;
        };
        f.matches = model.lock().find(&f.query, false);
        f.active = if f.matches.is_empty() {
            None
        } else {
            Some(f.matches.len() - 1)
        };
        Self::reveal_match(&model, f);
    }

    fn step_find(&mut self, forward: bool) {
        let Some(f) = &mut self.find else { return };
        if f.matches.is_empty() {
            return;
        }
        let n = f.matches.len();
        let cur = f.active.unwrap_or(n - 1);
        // Matches are oldest first; "next" goes towards older output, like a reverse search.
        f.active = Some(if forward {
            (cur + n - 1) % n
        } else {
            (cur + 1) % n
        });
        if let Some(model) = self.sessions.model(f.pane) {
            Self::reveal_match(&model, f);
        }
    }

    fn reveal_match(
        model: &std::sync::Arc<parking_lot::Mutex<facterm_term::model::TermModel>>,
        f: &FindState,
    ) {
        let Some(m) = f.active.map(|i| f.matches[i]) else {
            return;
        };
        let mut model = model.lock();
        let rows = model.size().rows as i32;
        let offset = model.display_offset() as i32;
        let row = m.line + offset;
        if row < 0 || row >= rows {
            // Scroll so the match sits a few rows from the top.
            let wanted = (-m.line + 3).clamp(0, i32::MAX);
            model.scroll(wanted - offset);
        }
    }

    fn run(&mut self, ctx: &egui::Context, cmd: AppCommand) {
        use AppCommand::*;
        let focused = self.focused_pane();
        match cmd {
            NewLocalTab => self.new_local_tab(),
            SplitRight => self.split(SplitDir::Row),
            SplitDown => self.split(SplitDir::Col),
            ClosePane => {
                if let Some(p) = focused {
                    self.close_pane(p);
                }
            }
            CloseTab => {
                let i = self.ws().active_tab;
                self.remove_tab(i);
            }
            NextTab | PrevTab => {
                let ws = self.ws();
                let n = ws.tabs.len();
                if n > 0 {
                    let i = if cmd == NextTab {
                        (ws.active_tab + 1) % n
                    } else {
                        (ws.active_tab + n - 1) % n
                    };
                    self.select_tab(i);
                }
            }
            GotoTab(i) => self.select_tab(i),
            Focus(dir) => {
                if let Some(tab) = self.active_tab_mut()
                    && tab.zoomed.is_none()
                {
                    let rects = tab.root.rects(Rect01::FULL);
                    if let Some(n) = neighbour(&rects, tab.focused, dir) {
                        tab.focused = n;
                        self.grab_focus = Some(n);
                    }
                }
            }
            ToggleZoom => {
                if let Some(tab) = self.active_tab_mut()
                    && tab.root.leaves().len() > 1
                {
                    tab.zoomed = if tab.zoomed.is_some() {
                        None
                    } else {
                        Some(tab.focused)
                    };
                    let f = tab.focused;
                    self.grab_focus = Some(f);
                }
            }
            FontBigger => self.settings.font_size = (self.settings.font_size + 1.0).min(FONT_MAX),
            FontSmaller => self.settings.font_size = (self.settings.font_size - 1.0).max(FONT_MIN),
            FontReset => self.settings.font_size = FONT_DEFAULT,
            Copy => {
                if let Some(p) = focused {
                    self.copy(ctx, p);
                }
            }
            Paste => {
                if let Some(p) = focused {
                    self.paste(p);
                }
            }
            Find => {
                if let Some(p) = focused {
                    self.open_find(p);
                }
            }
            Clear => {
                if let Some(p) = focused
                    && let Some(m) = self.sessions.model(p)
                {
                    view::clear(&mut m.lock());
                }
            }
            NewSession => self.dialog = Some(Form::new("")),
            QuickConnect => self.toolbar_ui.focus_quick = true,
            Reconnect => {
                if let Some(p) = focused {
                    self.connect(p);
                }
            }
            ToggleSidebar => {
                self.settings.sidebar = !self.settings.sidebar;
                if self.settings.sidebar {
                    self.sidebar_ui.focus_search = true;
                }
            }
            ToggleExplorer => {
                if let Some(tab) = self.active_tab_mut() {
                    tab.explorer = !tab.explorer;
                }
            }
        }
    }

    /// Open a saved session in a new tab.
    fn open_profile(&mut self, id: &str) {
        if let Some(p) = self.library.lib.get(id).cloned() {
            self.new_tab(p);
        }
    }

    /// Split `target` and open the saved session `id` in the new pane.
    fn open_split(&mut self, target: Option<PaneId>, id: &str, dir: SplitDir, fresh_first: bool) {
        let Some(profile) = self.library.lib.get(id).cloned() else {
            return;
        };
        let Some(target) = target.or_else(|| self.focused_pane()) else {
            self.new_tab(profile);
            return;
        };
        let new = PaneId(self.state.alloc_id());
        let Some(tab) = self.active_tab_mut() else {
            return;
        };
        if tab
            .root
            .split(target, dir, new, profile.clone(), fresh_first)
        {
            tab.focused = new;
            tab.zoomed = None;
            self.start(new, &profile);
            self.grab_focus = Some(new);
        }
    }

    fn quick_connect(&mut self, q: facterm_core::library::QuickTarget) {
        let profile = SessionProfile {
            id: format!("quick-{}", facterm_core::library::new_id()),
            name: q.host.clone(),
            folder: String::new(),
            color: None,
            kind: facterm_core::profile::SessionKind::Ssh(facterm_core::profile::SshProfile {
                host: q.host,
                port: q.port,
                username: q.user.unwrap_or_else(local_user),
                ..Default::default()
            }),
        };
        self.new_tab(profile);
    }

    fn note(&mut self, msg: String) {
        self.notice = Some(match self.notice.take() {
            Some(old) if !old.contains(&msg) => format!("{old} {msg}"),
            _ => msg,
        });
    }

    fn handle_sidebar(&mut self, actions: Vec<sidebar::Action>) {
        use sidebar::Action as A;
        for a in actions {
            let r = match a {
                A::Open(id) => {
                    self.open_profile(&id);
                    Ok(())
                }
                A::OpenSplit(id, dir) => {
                    self.open_split(None, &id, dir, false);
                    Ok(())
                }
                A::Edit(id) => {
                    if let Some(p) = self.library.lib.get(&id) {
                        use facterm_core::secrets::Secret;
                        let pw = self.library.secret(&id, Secret::Password).is_some();
                        let pp = self.library.secret(&id, Secret::Passphrase).is_some();
                        self.dialog = Some(Form::from_profile(p, pw, pp));
                    }
                    Ok(())
                }
                A::Duplicate(id) => self.library.duplicate(&id).map(|_| ()),
                A::Delete(id) => {
                    if let Some(p) = self.library.lib.get(&id) {
                        self.modal = Some(Modal::confirm(
                            &format!("Delete “{}”?", p.name),
                            "The saved session is removed. Open tabs stay open.",
                            "Delete",
                            true,
                            Pending::DeleteSession(id),
                        ));
                    }
                    Ok(())
                }
                A::NewSession { folder } => {
                    self.dialog = Some(Form::new(&folder));
                    Ok(())
                }
                A::NewFolder { parent } => {
                    self.modal = Some(Modal::prompt(
                        if parent.is_empty() {
                            "New folder"
                        } else {
                            "New subfolder"
                        },
                        "Folder name",
                        "",
                        Pending::NewFolder { parent },
                    ));
                    Ok(())
                }
                A::RenameFolder(path) => {
                    let leaf = path.rsplit('/').next().unwrap_or(&path).to_string();
                    self.modal = Some(Modal::prompt(
                        "Rename folder",
                        "Folder name",
                        &leaf,
                        Pending::RenameFolder(path),
                    ));
                    Ok(())
                }
                A::DeleteFolder(path) => {
                    let leaf = path.rsplit('/').next().unwrap_or(&path).to_string();
                    self.modal = Some(Modal::confirm(
                        &format!("Delete folder “{leaf}”?"),
                        "Sessions inside are kept and moved up one level.",
                        "Delete folder",
                        true,
                        Pending::DeleteFolder(path),
                    ));
                    Ok(())
                }
                A::Move { id, folder } => self.library.move_profile(&id, &folder),
                A::ExpandedChanged => Ok(()),
            };
            if let Err(e) = r {
                self.note(e);
            }
        }
    }

    fn handle_answer(&mut self, then: Pending, value: Option<String>) {
        let join = |parent: &str, name: &str| {
            if parent.is_empty() {
                name.to_string()
            } else {
                format!("{parent}/{name}")
            }
        };
        let r = match (then, value) {
            (Pending::DeleteSession(id), _) => self.library.delete_profile(&id),
            (Pending::DeleteFolder(path), _) => self.library.delete_folder(&path),
            (Pending::NewFolder { parent }, Some(name)) => {
                self.library.create_folder(&join(&parent, &name))
            }
            (Pending::RenameFolder(path), Some(name)) => {
                let parent = path.rsplit_once('/').map(|(p, _)| p).unwrap_or("");
                self.library.rename_folder(&path, &join(parent, &name))
            }
            _ => Ok(()),
        };
        if let Err(e) = r {
            self.note(e);
        }
    }

    /// Session dialog and confirm/prompt dialogs, drawn over everything.
    fn dialogs(&mut self, ctx: &egui::Context) {
        let t = self.tokens;
        if let Some(form) = &mut self.dialog {
            match session_dialog::show(
                ctx,
                form,
                &self.library.lib,
                self.library.secrets.kind(),
                &t,
            ) {
                Some(Outcome::Cancel) => self.dialog = None,
                Some(Outcome::Save { connect }) => {
                    let form = self.dialog.take().expect("dialog open");
                    let id = form
                        .id
                        .clone()
                        .unwrap_or_else(facterm_core::library::new_id);
                    let profile = form.to_profile(id);
                    if let Err(e) = self.library.save_profile(
                        profile.clone(),
                        form.password.edit(),
                        form.passphrase.edit(),
                    ) {
                        self.note(e);
                    }
                    if connect {
                        self.new_tab(profile);
                    }
                }
                None => {}
            }
        }
        if let Some(m) = &mut self.modal {
            match dialogs::show(ctx, m, &t) {
                Some(Answer::Cancel) => self.modal = None,
                Some(Answer::Ok(then, value)) => {
                    self.modal = None;
                    self.handle_answer(then, value);
                }
                None => {}
            }
        }
    }

    /// A sidebar session dragged over the panes: preview, then open on release.
    fn session_drop(&mut self, ctx: &egui::Context, rects: &[(PaneId, egui::Rect)]) {
        if !egui::DragAndDrop::has_payload_of_type::<SessionDrag>(ctx) {
            return;
        }
        let Some(pos) = ctx.pointer_latest_pos() else {
            return;
        };
        let zoomed = self.active_tab().is_some_and(|t| t.zoomed.is_some());
        let hit = rects.iter().find(|(_, r)| r.contains(pos)).copied();
        let Some((pane, rect)) = hit else { return };
        let zone = if zoomed {
            DropZone::Center
        } else {
            drop_zone(rect, pos)
        };
        let t = self.tokens;
        let painter = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique("drop-preview"),
        ));
        let preview = zone_preview(rect, zone);
        painter.rect_filled(preview, 4.0, t.primary.gamma_multiply(0.25));
        painter.rect_stroke(
            preview,
            4.0,
            egui::Stroke::new(1.5, t.primary),
            egui::StrokeKind::Inside,
        );
        if ctx.input(|i| i.pointer.any_released())
            && let Some(d) = egui::DragAndDrop::take_payload::<SessionDrag>(ctx)
        {
            match zone {
                DropZone::Center => self.open_profile(&d.0),
                DropZone::Left => self.open_split(Some(pane), &d.0, SplitDir::Row, true),
                DropZone::Right => self.open_split(Some(pane), &d.0, SplitDir::Row, false),
                DropZone::Top => self.open_split(Some(pane), &d.0, SplitDir::Col, true),
                DropZone::Bottom => self.open_split(Some(pane), &d.0, SplitDir::Col, false),
            }
        }
    }

    /// Best status of every saved profile across all open panes.
    fn profile_statuses(&self) -> HashMap<String, PaneStatus> {
        let mut out: HashMap<String, PaneStatus> = HashMap::new();
        for t in self.state.workspaces.iter().flat_map(|w| w.tabs.iter()) {
            for pane in t.root.leaves() {
                if let Some(p) = t.root.profile(pane) {
                    let s = self.sessions.status(pane);
                    let best = sidebar::best_status(out.get(&p.id), &s);
                    out.insert(p.id.clone(), best);
                }
            }
        }
        out
    }

    fn all_pane_statuses(&self) -> Vec<PaneStatus> {
        self.state
            .workspaces
            .iter()
            .flat_map(|w| w.tabs.iter())
            .flat_map(|t| t.root.leaves())
            .map(|p| self.sessions.status(p))
            .collect()
    }

    fn handle_pane_event(&mut self, ctx: &egui::Context, ev: PaneEvent) {
        match ev {
            PaneEvent::Focus(p) => {
                if let Some(tab) = self.active_tab_mut() {
                    tab.focused = p;
                }
            }
            PaneEvent::Close(p) => self.close_pane(p),
            PaneEvent::Connect(p) => self.connect(p),
            PaneEvent::Input(p, bytes) => self.sessions.input(p, bytes),
            PaneEvent::Resize(p, s) => {
                self.sizes.insert(p, s);
                self.sessions.resize(p, s);
            }
            PaneEvent::SplitRight(p) => self.split_pane(p, SplitDir::Row),
            PaneEvent::SplitDown(p) => self.split_pane(p, SplitDir::Col),
            PaneEvent::Copy(p) => self.copy(ctx, p),
            PaneEvent::Paste(p) => self.paste(p),
            PaneEvent::SelectAll(p) => {
                if let Some(m) = self.sessions.model(p) {
                    view::select_all(&mut m.lock());
                }
            }
            PaneEvent::Clear(p) => {
                if let Some(m) = self.sessions.model(p) {
                    view::clear(&mut m.lock());
                }
            }
            PaneEvent::Find(p) => self.open_find(p),
            PaneEvent::Bell(_) => {}
            PaneEvent::RemoteClipboard(text) => {
                if let Some(t) = crate::settings::clipboard_from_remote(
                    self.settings.osc52_clipboard,
                    Some(text),
                ) {
                    ctx.copy_text(t);
                }
            }
        }
    }

    fn update_theme(&mut self, ctx: &egui::Context) {
        let dark = theme::resolve(self.settings.theme, theme::os_dark(ctx));
        if dark != self.tokens.dark {
            self.tokens = theme::tokens(dark);
            theme::apply(ctx, &self.tokens);
        }
    }

    fn layout_json(&self) -> String {
        serde_json::to_string(&self.state).unwrap_or_default()
    }

    /// Write the typed state (pretty, versioned); the debouncer only decides when.
    fn write_layout(&mut self) {
        if !self.layout_writable {
            return;
        }
        if let Err(e) = self.store.save(WORKSPACES_FILE, &self.state) {
            self.notice = Some(format!("Could not save the layout: {e:#}"));
        }
    }

    fn persist(&mut self, ctx: &egui::Context) {
        if self.settings_writable && self.settings != self.saved_settings {
            self.settings = self.settings.clone().normalized();
            match self.store.save(Settings::FILE, &self.settings) {
                Ok(()) => self.saved_settings = self.settings.clone(),
                Err(e) => self.notice = Some(format!("Could not save settings: {e:#}")),
            }
        }
        if self
            .layout_save
            .observe(self.layout_json(), std::time::Instant::now())
            .is_some()
        {
            self.write_layout();
        }
        if self.layout_save.is_pending() {
            ctx.request_repaint_after(SAVE_QUIET);
        }
    }

    fn tab_infos(&self) -> Vec<TabInfo> {
        self.ws()
            .tabs
            .iter()
            .map(|t| {
                let profile = t.root.profile(t.focused);
                let live_title = self
                    .sessions
                    .model(t.focused)
                    .and_then(|m| m.lock().title())
                    .filter(|s| !s.trim().is_empty());
                TabInfo {
                    title: t
                        .title
                        .clone()
                        .or(live_title)
                        .or_else(|| profile.map(|p| p.name.clone()))
                        .unwrap_or_else(|| "Terminal".into()),
                    type_label: profile.map(|p| p.type_label()).unwrap_or(""),
                    status: self.sessions.status(t.focused),
                    extra: t.root.leaves().len().saturating_sub(1),
                    color: profile.and_then(|p| p.color),
                }
            })
            .collect()
    }

    fn welcome(&mut self, ui: &mut egui::Ui) {
        let t = self.tokens;
        let rect = ui.available_rect_before_wrap();
        ui.painter().rect_filled(rect, 0.0, t.background);
        let c = rect.center();
        ui.painter().text(
            c - vec2(0.0, 110.0),
            Align2::CENTER_CENTER,
            "facterm",
            FontId::new(
                30.0,
                FontFamily::Name(crate::fonts::FAMILY_UI_MEDIUM.into()),
            ),
            t.foreground,
        );
        ui.painter().text(
            c - vec2(0.0, 78.0),
            Align2::CENTER_CENTER,
            "Terminal and network toolkit",
            FontId::new(13.0, FontFamily::Proportional),
            t.muted_fg,
        );
        let btn = egui::Rect::from_center_size(c - vec2(95.0, 30.0), vec2(180.0, 30.0));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(btn));
        if child
            .add_sized(btn.size(), egui::Button::new("Local terminal"))
            .clicked()
        {
            self.new_local_tab();
        }
        let btn2 = egui::Rect::from_center_size(c + vec2(95.0, -30.0), vec2(180.0, 30.0));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(btn2));
        if child
            .add_sized(btn2.size(), egui::Button::new("New session…"))
            .clicked()
        {
            self.dialog = Some(Form::new(""));
        }
        let rows = [
            (AppCommand::NewSession, "New saved session"),
            (AppCommand::QuickConnect, "Quick connect"),
            (AppCommand::ToggleSidebar, "Show / hide sessions"),
            (AppCommand::NewLocalTab, "New local terminal"),
            (AppCommand::SplitRight, "Split right"),
            (AppCommand::SplitDown, "Split down"),
            (AppCommand::Find, "Find in terminal"),
            (AppCommand::ToggleZoom, "Maximize pane"),
        ];
        for (i, (cmd, what)) in rows.iter().enumerate() {
            let y = c.y + 14.0 + i as f32 * 22.0;
            let f = FontId::new(12.0, FontFamily::Proportional);
            ui.painter().text(
                egui::pos2(c.x - 10.0, y),
                Align2::RIGHT_CENTER,
                *what,
                f.clone(),
                t.muted_fg,
            );
            ui.painter().text(
                egui::pos2(c.x + 10.0, y),
                Align2::LEFT_CENTER,
                crate::shortcuts::label(*cmd, self.os),
                FontId::new(
                    12.0,
                    FontFamily::Name(facterm_term::view::FAMILY_MONO.into()),
                ),
                t.foreground,
            );
        }
        ui.allocate_rect(rect, egui::Sense::hover());
    }

    fn find_bar(&mut self, ui: &mut egui::Ui, rects: &[(PaneId, egui::Rect)]) {
        let Some(f) = &mut self.find else { return };
        let Some((_, rect)) = rects.iter().find(|(p, _)| *p == f.pane) else {
            return;
        };
        let mut changed = false;
        let mut step: Option<bool> = None;
        let mut close = false;
        egui::Area::new(egui::Id::unique("find-bar"))
            .fixed_pos(rect.right_top() + vec2(-330.0, 6.0))
            .order(egui::Order::Foreground)
            .show(ui.ctx(), |ui| {
                egui::Frame::popup(ui.style())
                    .inner_margin(4.0)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let edit = ui.add(
                                egui::TextEdit::singleline(&mut f.query)
                                    .hint_text("Find")
                                    .desired_width(176.0),
                            );
                            if f.focus_input {
                                edit.request_focus();
                                f.focus_input = false;
                            }
                            changed |= edit.changed();
                            if edit.has_focus() {
                                ui.input(|i| {
                                    if i.key_pressed(egui::Key::Enter) {
                                        step = Some(!i.modifiers.shift);
                                    }
                                    if i.key_pressed(egui::Key::Escape) {
                                        close = true;
                                    }
                                });
                            } else if edit.lost_focus()
                                && ui.input(|i| i.key_pressed(egui::Key::Enter))
                            {
                                step = Some(!ui.input(|i| i.modifiers.shift));
                                f.focus_input = true;
                            }
                            let count = match (f.active, f.matches.len()) {
                                (_, 0) if !f.query.is_empty() => "0/0".to_string(),
                                (Some(a), n) => format!("{}/{}", n - a, n),
                                _ => String::new(),
                            };
                            ui.label(egui::RichText::new(count).small());
                            if ui.small_button("▲").clicked() {
                                step = Some(true);
                            }
                            if ui.small_button("▼").clicked() {
                                step = Some(false);
                            }
                            if ui.small_button("×").clicked() {
                                close = true;
                            }
                        });
                    });
            });
        if close {
            self.close_find();
        } else if changed {
            self.refresh_find();
        } else if let Some(fwd) = step {
            self.step_find(fwd);
        }
    }
}

impl eframe::App for FactermApp {
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        // Clipboard shortcuts are disabled in eframe so Ctrl+C reaches shells.
        // Re-create them for text fields (anything that is not a terminal).
        if self.terminal_focused {
            return;
        }
        let mut out = Vec::with_capacity(raw.events.len());
        for e in std::mem::take(&mut raw.events) {
            if let egui::Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } = &e
            {
                let cmd = modifiers.command && !modifiers.alt;
                match (key, cmd) {
                    (egui::Key::C, true) => {
                        out.push(egui::Event::Copy);
                        continue;
                    }
                    (egui::Key::X, true) => {
                        out.push(egui::Event::Cut);
                        continue;
                    }
                    (egui::Key::V, true) => {
                        if let Some(text) = self.read_clipboard() {
                            out.push(egui::Event::Paste(text.replace("\r\n", "\n")));
                        }
                        continue;
                    }
                    _ => {}
                }
            }
            out.push(e);
        }
        raw.events = out;
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.smoke.tick(&ctx);
        for cmd in take_commands(&ctx, self.os) {
            self.run(&ctx, cmd);
        }
        self.update_theme(&ctx);
        let t = self.tokens;

        // Toolbar (full width).
        let tab_view = self.active_tab().map(|tab| {
            let panes = tab.root.leaves().len();
            (panes, tab.zoomed.is_some(), tab.explorer)
        });
        let tv = ToolbarView {
            has_pane: tab_view.is_some(),
            panes: tab_view.map_or(0, |v| v.0),
            zoomed: tab_view.is_some_and(|v| v.1),
            explorer_on: tab_view.is_some_and(|v| v.2),
            explorer_ok: tab_view.is_some(),
            find_on: self.find.is_some(),
            sidebar_on: self.settings.sidebar,
            dark: t.dark,
        };
        let mut tb_action = None;
        egui::Panel::top("toolbar")
            .exact_size(toolbar::HEIGHT)
            .frame(egui::Frame::new())
            .show(ui, |ui| tb_action = self.toolbar_ui.show(ui, &tv, &t));
        if let Some(a) = tb_action {
            use toolbar::Action as T;
            match a {
                T::NewSession => self.run(&ctx, AppCommand::NewSession),
                T::NewLocal => self.new_local_tab(),
                T::SplitRight => self.split(SplitDir::Row),
                T::SplitDown => self.split(SplitDir::Col),
                T::ToggleZoom => self.run(&ctx, AppCommand::ToggleZoom),
                T::ToggleExplorer => self.run(&ctx, AppCommand::ToggleExplorer),
                T::Find => self.run(&ctx, AppCommand::Find),
                T::ToggleSidebar => self.run(&ctx, AppCommand::ToggleSidebar),
                T::Quick(q) => self.quick_connect(q),
                T::ToggleTheme => {
                    self.settings.theme = theme::toggle(self.settings.theme, theme::os_dark(&ctx));
                }
                T::Settings => {}
            }
        }

        // Status bar (full width).
        let focused = self.focused_pane();
        let focused_profile = self
            .active_tab()
            .and_then(|tab| tab.root.profile(tab.focused).cloned());
        let status_info = statusbar::Info {
            pane: focused_profile
                .as_ref()
                .zip(focused)
                .map(|(p, pane)| (p, self.sessions.status(pane))),
            transfers: 0,
            size: focused
                .and_then(|p| self.sizes.get(&p))
                .map(|s| (s.cols, s.rows)),
            font: self.settings.font_size,
            tabs: self.ws().tabs.len(),
        };
        egui::Panel::bottom("statusbar")
            .exact_size(statusbar::HEIGHT)
            .frame(egui::Frame::new())
            .show(ui, |ui| statusbar::show(ui, &status_info, &t));

        // Sessions sidebar.
        if self.settings.sidebar {
            let statuses = self.profile_statuses();
            let active = focused_profile.as_ref().and_then(|p| {
                matches!(
                    statuses.get(&p.id),
                    Some(PaneStatus::Connected | PaneStatus::Connecting)
                )
                .then_some(p.id.clone())
            });
            let open = sidebar::open_count(self.all_pane_statuses());
            let mut actions = Vec::new();
            let resp = egui::Panel::left("sidebar")
                .resizable(true)
                .default_size(self.settings.sidebar_w)
                .size_range(crate::settings::SIDEBAR_W.0..=crate::settings::SIDEBAR_W.2)
                .frame(egui::Frame::new().fill(t.sidebar))
                .show(ui, |ui| {
                    let view = SidebarView {
                        lib: &self.library.lib,
                        statuses: &statuses,
                        active: active.as_deref(),
                        open_panes: open,
                        t: &t,
                    };
                    actions = self.sidebar_ui.show(ui, &view, &mut self.settings.expanded);
                });
            let w = resp.response.rect.width().round();
            if (w - self.settings.sidebar_w).abs() >= 1.0 {
                self.settings.sidebar_w = w;
            }
            self.handle_sidebar(actions);
        }

        let infos = self.tab_infos();
        let active = self.ws().active_tab;
        egui::Panel::top("tabbar")
            .exact_size(tabbar::HEIGHT)
            .frame(egui::Frame::new())
            .show(ui, |ui| {
                match tabbar::show(ui, &infos, active, &t, self.os) {
                    Some(TabBarAction::Select(i)) => self.select_tab(i),
                    Some(TabBarAction::Close(i)) => self.remove_tab(i),
                    Some(TabBarAction::New) => self.new_local_tab(),
                    Some(TabBarAction::DropSession(id)) => self.open_profile(&id),
                    None => {}
                }
            });

        if let Some(msg) = self.notice.clone() {
            egui::Panel::top("notice")
                .frame(
                    egui::Frame::new()
                        .fill(t.card)
                        .inner_margin(egui::Margin::symmetric(10, 6)),
                )
                .show(ui, |ui| {
                    // Button first (right-aligned) so long messages wrap instead of
                    // pushing it off-screen.
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("Dismiss").clicked() {
                            self.notice = None;
                        }
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.colored_label(t.warning, "●");
                            ui.add(egui::Label::new(msg).wrap());
                        });
                    });
                });
        }

        let mut frame_out = None;
        let mut central = egui::Rect::NOTHING;
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(t.background))
            .show(ui, |ui| {
                central = ui.max_rect();
                if self.active_tab().is_none() {
                    self.welcome(ui);
                    return;
                }
                let grab = self.grab_focus.take();
                let find = self
                    .find
                    .as_ref()
                    .map(|f| (f.pane, f.matches.clone(), f.active));
                let ws_i = self.state.active;
                let ti = self.state.workspaces[ws_i].active_tab;
                let opts = PaneOpts {
                    font_size: self.settings.font_size,
                    grab_focus: grab,
                    find: find.as_ref().map(|(p, m, a)| (*p, m.as_slice(), *a)),
                };
                let tab = &mut self.state.workspaces[ws_i].tabs[ti];
                frame_out = Some(panes::show(ui, tab, &self.sessions, &opts, &t));
            });

        if let Some(out) = &frame_out {
            self.session_drop(&ctx, &out.rects);
        } else if egui::DragAndDrop::has_payload_of_type::<SessionDrag>(&ctx)
            && ctx.input(|i| i.pointer.any_released())
            && let Some(d) = egui::DragAndDrop::take_payload::<SessionDrag>(&ctx)
            && ctx
                .pointer_latest_pos()
                .is_some_and(|p| central.contains(p))
        {
            // Dropped on the welcome screen.
            self.open_profile(&d.0);
        }
        if let Some(out) = frame_out {
            self.find_bar(ui, &out.rects);
            for ev in out.events {
                self.handle_pane_event(&ctx, ev);
            }
            // Smoke: type into the first pane once it is live.
            if let Some(p) = self.focused_pane()
                && self.sessions.status(p) == PaneStatus::Connected
                && let Some(text) = self.smoke.input.take()
            {
                self.sessions.input(p, text.into_bytes());
            }
        }

        self.dialogs(&ctx);
        self.persist(&ctx);

        let all_panes: Vec<egui::Id> = self
            .state
            .workspaces
            .iter()
            .flat_map(|w| w.tabs.iter())
            .flat_map(|t| t.root.leaves())
            .map(panes::pane_egui_id)
            .collect();
        self.terminal_focused = ctx
            .memory(|m| m.focused())
            .is_some_and(|id| all_panes.contains(&id));
    }

    fn on_exit(&mut self) {
        if self.layout_save.flush(self.layout_json()).is_some() {
            self.write_layout();
        }
        self.sessions.close_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drop_zones_follow_quarters() {
        let r = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), vec2(100.0, 100.0));
        assert_eq!(drop_zone(r, egui::pos2(10.0, 50.0)), DropZone::Left);
        assert_eq!(drop_zone(r, egui::pos2(90.0, 50.0)), DropZone::Right);
        assert_eq!(drop_zone(r, egui::pos2(50.0, 10.0)), DropZone::Top);
        assert_eq!(drop_zone(r, egui::pos2(50.0, 90.0)), DropZone::Bottom);
        assert_eq!(drop_zone(r, egui::pos2(50.0, 50.0)), DropZone::Center);
        assert_eq!(zone_preview(r, DropZone::Right).min.x, 50.0);
        assert_eq!(zone_preview(r, DropZone::Center), r);
    }
}
