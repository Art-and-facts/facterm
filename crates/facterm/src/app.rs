//! Top-level application state and frame layout.

use crate::connect::{ConnectDeps, KnownHostsFile, transport_for};
use crate::library::{LibraryState, import_summary};
use crate::persist::Debounce;
use crate::session::{PaneStatus, SessionRuntime};
use crate::settings::{FONT_DEFAULT, FONT_MAX, FONT_MIN, Settings};
use crate::shortcuts::{AppCommand, Os, take_commands};
use crate::theme::{self, Tokens};
use crate::ui::panes::{self, PaneEvent, PaneOpts};
use crate::ui::tabbar::{self, TabBarAction, TabInfo};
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
        };
        if app.smoke.input.is_some() || app.smoke.layout.is_some() {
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
        }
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
        let btn = egui::Rect::from_center_size(c - vec2(0.0, 30.0), vec2(180.0, 30.0));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(btn));
        if child
            .add_sized(btn.size(), egui::Button::new("Local terminal"))
            .clicked()
        {
            self.new_local_tab();
        }
        let rows = [
            (AppCommand::NewLocalTab, "New local terminal"),
            (AppCommand::SplitRight, "Split right"),
            (AppCommand::SplitDown, "Split down"),
            (AppCommand::Find, "Find in terminal"),
            (AppCommand::ToggleZoom, "Maximize pane"),
        ];
        for (i, (cmd, what)) in rows.iter().enumerate() {
            let y = c.y + 20.0 + i as f32 * 22.0;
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
                    Some(TabBarAction::ToggleTheme) => {
                        self.settings.theme =
                            theme::toggle(self.settings.theme, theme::os_dark(&ctx));
                    }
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
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(t.background))
            .show(ui, |ui| {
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
