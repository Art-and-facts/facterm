//! Top-level application state and frame layout.

use crate::connect::{ConnectDeps, KnownHostsFile, transport_for};
use crate::library::{LibraryState, import_summary};
use crate::persist::Debounce;
use crate::session::{PaneStatus, SessionRuntime};
use crate::settings::{FONT_DEFAULT, FONT_MAX, FONT_MIN, Settings};
use crate::shortcuts::{AppCommand, Os, take_commands};
use crate::theme::{self, Tokens};
use crate::ui::dialogs::{self, Answer, Modal, Pending};
use crate::ui::explorer::{self, ExplorerState, TransferRow};
use crate::ui::notify::{self, Level};
use crate::ui::overview::{self, OverviewState};
use crate::ui::panes::{self, PaneDrag, PaneEvent, PaneOpts};
use crate::ui::session_dialog::{self, Form, Outcome};
use crate::ui::sidebar::{self, SessionDrag, SidebarState, SidebarView};
use crate::ui::statusbar;
use crate::ui::tabbar::{self, TabBarAction, TabInfo};
use egui::vec2;
use facterm_core::files::FileBackend;
use facterm_core::layout::{PaneId, PaneNode, Rect01, SplitDir, neighbour};
use facterm_core::profile::SessionProfile;
use facterm_core::store::{LoadOutcome, Store};
use facterm_core::transport::TermSize;
use facterm_core::workspace::{Tab, Workspace, WorkspaceState};
use facterm_term::model::Match;
use facterm_term::view;
use facterm_transports::transfers::{Direction, TransferEngine, TransferEvent, TransferState};
use std::collections::HashMap;
use std::sync::Arc;

/// File name (without .json) of the saved workspaces and layout.
const WORKSPACES_FILE: &str = "workspaces";
const SAVE_QUIET: std::time::Duration = std::time::Duration::from_millis(300);

/// How many closed tabs can be reopened.
const CLOSED_TABS: usize = 10;
/// Shortest time between two notifications for the same pane's bell.
const BELL_QUIET: std::time::Duration = std::time::Duration::from_secs(10);

/// A closed tab, as "Reopen closed tab" brings it back.
struct ClosedTab {
    /// Workspace id and place in it.
    ws: u64,
    at: usize,
    tab: Tab,
}

/// What was last seen of a pane, to tell what happened behind the user's back.
#[derive(Default)]
struct Watched {
    status: Option<PaneStatus>,
    /// [`SessionRuntime::output`] when the pane was last on screen.
    output: u64,
    bell: bool,
    last_bell: Option<std::time::Instant>,
}

impl Watched {
    /// Whether a bell may call the user now: a program can ring without end.
    fn may_ring(&mut self) -> bool {
        let quiet = self.last_bell.is_none_or(|t| t.elapsed() >= BELL_QUIET);
        if quiet {
            self.last_bell = Some(std::time::Instant::now());
        }
        quiet
    }
}

struct FindState {
    pane: PaneId,
    query: String,
    matches: Vec<Match>,
    active: Option<usize>,
    focus_input: bool,
}

pub struct FactermApp {
    _rt: tokio::runtime::Runtime,
    pub(crate) sessions: SessionRuntime,
    pub(crate) library: LibraryState,
    known_hosts: Arc<KnownHostsFile>,
    sims: crate::connect::SimStore,
    ai: crate::ai::AiUi,
    agent: Option<crate::agent::AgentRuntime>,
    show_agent_token: bool,
    /// The last import report, shown in a window.
    import_report: Option<String>,
    pub(crate) state: WorkspaceState,
    store: Store,
    pub(crate) settings: Settings,
    saved_settings: Settings,
    layout_save: Debounce,
    /// False when the layout file exists but could not be read: never save over it.
    layout_writable: bool,
    settings_writable: bool,
    pub(crate) notes: notify::Center,
    /// The overview of all tabs, while it shows.
    pub(crate) overview: Option<OverviewState>,
    closed: Vec<ClosedTab>,
    watched: HashMap<PaneId, Watched>,
    /// Panes on screen last frame.
    visible: Vec<PaneId>,
    /// Transfers finished out of sight: done, failed, last name. Reported
    /// once the pane has none left.
    finished: HashMap<PaneId, (usize, usize, String)>,
    os: Os,
    tokens: Tokens,
    smoke: crate::smoke::Smoke,
    /// Last known terminal size of each pane, used to start new sessions at the right size.
    pub(crate) sizes: HashMap<PaneId, TermSize>,
    grab_focus: Option<PaneId>,
    terminal_focused: bool,
    find: Option<FindState>,
    clipboard: Option<arboard::Clipboard>,
    pub(crate) sidebar_ui: SidebarState,
    /// The open session dialog, if any.
    pub(crate) dialog: Option<Form>,
    /// The open confirm / prompt dialog, if any.
    pub(crate) modal: Option<Modal>,
    pub(crate) settings_open: bool,
    /// The window is wide enough for the sidebar beside what is open.
    sidebar_fits: bool,
    serial_pick: Option<SerialPick>,
    tftp_open: bool,
    /// The Hosts home screen shows instead of the active workspace's tabs.
    pub(crate) home: bool,
    home_ui: crate::ui::home::HomeState,
    pub(crate) settings_section: crate::ui::settings::Section,
    tftp: Option<facterm_tftp::ServerHandle>,
    tftp_rx: Option<tokio::sync::broadcast::Receiver<facterm_tftp::TftpEvent>>,
    tftp_log: Vec<facterm_tftp::TftpEvent>,
    tftp_error: Option<String>,
    /// Compiled highlight rules and the settings they came from.
    highlighter: Option<(facterm_core::highlight::Highlighter, String)>,
    pub(crate) palette: Option<crate::ui::palette::Palette>,
    egui_ctx: egui::Context,
    /// File explorer state per pane (survives reconnects).
    explorers: HashMap<PaneId, ExplorerState>,
    transfers: TransferEngine,
    transfer_rx: tokio::sync::broadcast::Receiver<TransferEvent>,
    /// Transfer rows per owning pane.
    transfer_rows: Vec<(PaneId, TransferRow)>,
    /// Transfers waiting for "Replace" in the overwrite dialog.
    pending_jobs: Vec<Job>,
    /// Uploads whose remote conflicts are being checked.
    upload_checks: Arc<parking_lot::Mutex<Vec<UploadCheck>>>,
    /// Background SSH connections (tunnels, monitoring, automation, backups).
    headless: crate::headless::Pool,
    /// Tool windows open now.
    tools_open: Vec<crate::shortcuts::Tool>,
    tunnels_ui: crate::ui::tunnels::TunnelsUi,
    import_ui: crate::ui::import::ImportUi,
    nettools_ui: crate::ui::nettools::NetToolsUi,
    monitor_ui: crate::ui::monitoring::MonitorUi,
    automation_ui: crate::ui::automation::AutomationUi,
    backups_ui: crate::ui::backups::BackupsUi,
    audit: facterm_core::security::AuditLog,
    locked: bool,
    unlock_input: String,
    unlock_error: Option<String>,
    last_activity: std::time::Instant,
    security_ui: crate::ui::security::State,
    backup: Option<BackupDialog>,
    /// The authentication question shown now, with the typed answer.
    question: Option<(crate::headless::Question, String)>,
    remote: crate::remote::Remote,
    /// VNC viewers waiting for their SSH tunnel connection.
    pending_vnc: Vec<(SessionProfile, Option<String>)>,
}

/// "Which serial port?" for a session set to choose at connect time.
/// Passphrase entry for an encrypted export or a restore.
pub struct BackupDialog {
    restore: Option<(String, Vec<u8>)>,
    with_secrets: bool,
    pass: String,
    pass2: String,
    error: Option<String>,
}

pub struct SerialPick {
    pane: PaneId,
    profile: SessionProfile,
    ports: Vec<facterm_transports::serial::PortInfo>,
    choice: Option<String>,
}

/// One queued copy, ready for the transfer engine.
#[derive(Clone)]
pub struct Job {
    pane: PaneId,
    up: bool,
    src: Arc<dyn FileBackend>,
    src_path: String,
    dst: Arc<dyn FileBackend>,
    dst_dir: String,
    name: Option<String>,
}

pub struct UploadCheck {
    jobs: Vec<Job>,
    existing: Vec<String>,
}

/// The overwrite question (baseline §5).
fn overwrite_modal(existing: &[String]) -> Modal {
    let message = if existing.len() == 1 {
        format!(
            "“{}” already exists at the destination. Replacing it overwrites its contents.",
            existing[0]
        )
    } else {
        let mut list: Vec<String> = existing.iter().take(8).cloned().collect();
        if existing.len() > 8 {
            list.push("…".into());
        }
        format!(
            "{} items already exist at the destination:\n{}",
            existing.len(),
            list.join("\n")
        )
    };
    Modal::confirm(
        "Replace existing items?",
        &message,
        "Replace",
        true,
        Pending::Overwrite,
    )
}

/// The delete question for explorer items (baseline §9.7, list shown for every backend).
fn delete_modal(pane: PaneId, names: Vec<String>, any_dir: bool) -> Modal {
    let title = if names.len() == 1 {
        format!("Delete “{}”?", names[0])
    } else {
        format!("Delete {} items?", names.len())
    };
    let mut message = String::new();
    if any_dir {
        message.push_str("Folders are deleted with everything inside them. ");
    }
    message.push_str("This cannot be undone.");
    if names.len() > 1 {
        let mut list: Vec<String> = names.iter().take(6).cloned().collect();
        if names.len() > 6 {
            list.push("…".into());
        }
        message.push_str(&format!("\n\n{}", list.join("\n")));
    }
    Modal::confirm(
        &title,
        &message,
        "Delete",
        true,
        Pending::DeleteFiles(pane, names),
    )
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

impl DropZone {
    pub fn label(self) -> &'static str {
        match self {
            DropZone::Left => "Left",
            DropZone::Right => "Right",
            DropZone::Top => "Top",
            DropZone::Bottom => "Bottom",
            DropZone::Center => "Middle",
        }
    }
}

/// A one-line message as a title and the rest: "Could not save x: disk full"
/// reads as "Could not save x" over "disk full".
fn split_note(msg: &str) -> (String, String) {
    const LONGEST_TITLE: usize = 80;
    let cut = [": ", ". ", "\n"]
        .iter()
        .filter_map(|sep| msg.find(sep).map(|i| (i, sep.len())))
        .filter(|(i, _)| msg[..*i].chars().count() <= LONGEST_TITLE)
        .min();
    let (title, body) = match cut {
        Some((i, sep)) => (&msg[..i], msg[i + sep..].trim()),
        None => (msg.trim_end_matches('.'), ""),
    };
    (title.trim().to_string(), body.to_string())
}

/// Width kept for the terminals beside the side panels.
const MIN_TERMINALS: f32 = 400.0;

/// The widths a side panel may take of `free`, given its narrowest and widest.
fn room_for(free: f32, (min, _, max): (f32, f32, f32)) -> std::ops::RangeInclusive<f32> {
    min..=max.min(free - MIN_TERMINALS).max(min)
}

/// Whether to show a paste before sending it. `unprotected`: at least one
/// program it goes to would run each line as it arrives. Control characters
/// other than tabs and line ends can act as keys, and invisible ones can
/// disguise a command, so they always ask.
fn paste_needs_asking(text: &str, unprotected: bool) -> bool {
    let several = text.trim_end_matches(['\r', '\n']).contains(['\r', '\n']);
    let hidden = text
        .chars()
        .any(|c| facterm_mcp::gate::is_hidden(c) && !matches!(c, '\t' | '\r' | '\n'));
    hidden || (several && unprotected)
}

/// Bounces the dock icon or flashes the taskbar when the user is elsewhere.
fn ask_attention(ctx: &egui::Context, here: bool) {
    if !here {
        ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(
            egui::UserAttentionType::Informational,
        ));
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

/// This machine's address on the LAN (the route a packet to the internet
/// would take; nothing is sent).
fn lan_ip() -> Option<std::net::IpAddr> {
    let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("192.0.2.1:9").ok()?;
    s.local_addr()
        .ok()
        .map(|a| a.ip())
        .filter(|ip| !ip.is_unspecified())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TabClose {
    /// Close every tab except this one.
    Others(usize),
    /// Close the tabs after this one.
    ToRight(usize),
}

/// Remove tabs; returns the panes whose sessions must be closed.
pub fn close_tabs(ws: &mut Workspace, what: TabClose) -> Vec<PaneId> {
    let n = ws.tabs.len();
    let keep = |i: usize| match what {
        TabClose::Others(k) => i == k,
        TabClose::ToRight(k) => i <= k,
    };
    if matches!(what, TabClose::Others(k) | TabClose::ToRight(k) if k >= n) {
        return Vec::new();
    }
    let active_id = ws.tabs.get(ws.active_tab).map(|t| t.id);
    let mut gone = Vec::new();
    let mut kept = Vec::new();
    for (i, t) in ws.tabs.drain(..).enumerate() {
        if keep(i) {
            kept.push(t);
        } else {
            gone.extend(t.root.leaves());
        }
    }
    ws.tabs = kept;
    ws.active_tab = active_id
        .and_then(|id| ws.tabs.iter().position(|t| t.id == id))
        .unwrap_or(match what {
            TabClose::Others(_) => 0,
            TabClose::ToRight(k) => k,
        })
        .min(ws.tabs.len().saturating_sub(1));
    gone
}

/// Move tab `from` to index `to` (clamped); the active tab follows. Returns
/// the new index of the moved tab.
pub fn move_tab(ws: &mut Workspace, from: usize, to: usize) -> usize {
    let n = ws.tabs.len();
    if from >= n {
        return from;
    }
    let to = to.min(n - 1);
    let active_id = ws.tabs.get(ws.active_tab).map(|t| t.id);
    let t = ws.tabs.remove(from);
    ws.tabs.insert(to, t);
    if let Some(id) = active_id
        && let Some(i) = ws.tabs.iter().position(|t| t.id == id)
    {
        ws.active_tab = i;
    }
    to
}

/// `<name lowercased, spaces → ->.txt` for "Export terminal output".
pub fn export_file_name(session: &str) -> String {
    let base: String = session
        .trim()
        .to_lowercase()
        .chars()
        .map(|c| {
            if c.is_whitespace()
                || matches!(c, '/' | '\\' | ':' | '<' | '>' | '|' | '?' | '*' | '"')
            {
                '-'
            } else {
                c
            }
        })
        .collect();
    if base.is_empty() {
        "terminal.txt".into()
    } else {
        format!("{base}.txt")
    }
}

/// Every pane of a workspace (all tabs).
pub fn workspace_panes(ws: &Workspace) -> Vec<PaneId> {
    ws.tabs.iter().flat_map(|t| t.root.leaves()).collect()
}

/// Which panes receive input typed (or pasted) in `from`, per MultiExec.
pub fn input_targets(
    ws: &Workspace,
    src: facterm_core::input::Source,
    from: PaneId,
    live: &dyn Fn(PaneId) -> bool,
) -> Vec<PaneId> {
    facterm_core::input::route(src, from, &workspace_panes(ws), live, &ws.multiexec)
}

/// Show a folder in Finder / Explorer / the desktop's file manager.
fn open_in_file_manager(dir: &std::path::Path) {
    let program = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(windows) {
        "explorer"
    } else {
        "xdg-open"
    };
    let _ = std::process::Command::new(program).arg(dir).spawn();
}

/// The local account name, used when quick connect has no `user@`.
fn local_user() -> String {
    std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .unwrap_or_default()
}

impl FactermApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> FactermApp {
        #[cfg(target_os = "macos")]
        crate::about_panel::install();
        let throwaway = std::env::var_os("FACTERM_DATA_DIR").is_some();
        FactermApp::open(cc, crate::data_dir(), throwaway)
    }

    /// The app on the data folder `dir`. A `throwaway` folder (tests, smoke
    /// runs) keeps its secrets in an encrypted file there instead of the
    /// system keychain.
    pub fn open(
        cc: &eframe::CreationContext<'_>,
        dir: std::path::PathBuf,
        throwaway: bool,
    ) -> FactermApp {
        crate::fonts::install_fonts(&cc.egui_ctx);
        let store = Store::new(dir);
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

        let (secrets, secret_notice) = facterm_core::secrets::open_store(
            store.dir(),
            !throwaway && facterm_core::secrets::keychain_available(),
        );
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
                match library.import_netpet(&dir.join(facterm_core::import::netpet::FILE_NAME), &mut kh) {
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
            } else if !library.seed_if_fresh() {
                let _ = library.save();
            }
            known_hosts.save();
        }
        let mut notes = notify::Center::default();
        for n in notices {
            let (title, body) = split_note(&n);
            notes.push(Level::Warning, title, body, None);
        }
        let layout_json = serde_json::to_string(&state).unwrap_or_default();
        theme::set_tint(settings.tint);
        theme::set_accent(settings.accent);
        let tokens = theme::tokens(theme::resolve(settings.theme, theme::os_dark(&cc.egui_ctx)));
        theme::apply(&cc.egui_ctx, &tokens);
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("facterm-io")
            .enable_all()
            .build()
            .expect("tokio runtime");
        let sessions = SessionRuntime::new(rt.handle().clone(), cc.egui_ctx.clone());
        let headless = crate::headless::Pool::new(rt.handle().clone(), cc.egui_ctx.clone());
        let automation_ui = {
            let mut a = crate::ui::automation::AutomationUi::default();
            a.lib = store
                .load::<facterm_core::snippets::SnippetLibrary>(
                    facterm_core::snippets::SnippetLibrary::FILE,
                )
                .into_value();
            a.history = store
                .load::<facterm_core::snippets::RunHistory>(
                    facterm_core::snippets::RunHistory::FILE,
                )
                .into_value();
            a
        };
        let store_dir = store.dir().to_path_buf();
        let settings_lock_on_start = settings.lock_hash.is_some();
        let backups_ui = crate::ui::backups::BackupsUi::new(
            store
                .load::<facterm_core::confbackup::BackupConfig>(
                    facterm_core::confbackup::BackupConfig::FILE,
                )
                .into_value(),
            store.dir().join("config-backups"),
        );
        let remote = crate::remote::Remote::new(rt.handle().clone(), cc.egui_ctx.clone());
        let transfers = TransferEngine::new(2, rt.handle().clone());
        let transfer_rx = transfers.subscribe();
        {
            // Repaint whenever a transfer moves.
            let mut rx = transfers.subscribe();
            let ctx = cc.egui_ctx.clone();
            rt.spawn(async move {
                while let Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) =
                    rx.recv().await
                {
                    ctx.request_repaint();
                }
            });
        }
        let mut app = FactermApp {
            _rt: rt,
            sessions,
            library,
            known_hosts: Arc::new(known_hosts),
            sims: Default::default(),
            ai: crate::ai::AiUi::new(),
            agent: Some(crate::agent::AgentRuntime::new(
                store.dir(),
                settings.agent.approval_timeout_secs,
            )),
            show_agent_token: false,
            import_report: None,
            state,
            store,
            saved_settings: settings.clone(),
            settings,
            layout_save: Debounce::new(layout_json, SAVE_QUIET),
            layout_writable,
            settings_writable,
            notes,
            overview: None,
            closed: Vec::new(),
            watched: HashMap::new(),
            visible: Vec::new(),
            finished: HashMap::new(),
            os: Os::current(),
            tokens,
            smoke: crate::smoke::Smoke::from_env(),
            sizes: HashMap::new(),
            grab_focus: None,
            terminal_focused: false,
            find: None,
            clipboard: arboard::Clipboard::new().ok(),
            sidebar_ui: SidebarState::default(),
            dialog: None,
            modal: None,
            settings_open: false,
            sidebar_fits: true,
            serial_pick: None,
            tftp_open: false,
            home: false,
            home_ui: Default::default(),
            settings_section: Default::default(),
            tftp: None,
            tftp_rx: None,
            tftp_log: Vec::new(),
            tftp_error: None,
            highlighter: None,
            palette: None,
            egui_ctx: cc.egui_ctx.clone(),
            explorers: HashMap::new(),
            transfers,
            transfer_rx,
            transfer_rows: Vec::new(),
            pending_jobs: Vec::new(),
            upload_checks: Arc::new(parking_lot::Mutex::new(Vec::new())),
            headless,
            tools_open: Vec::new(),
            tunnels_ui: Default::default(),
            import_ui: Default::default(),
            nettools_ui: Default::default(),
            monitor_ui: Default::default(),
            automation_ui,
            backups_ui,
            audit: facterm_core::security::AuditLog::new(&store_dir),
            locked: settings_lock_on_start,
            unlock_input: String::new(),
            unlock_error: None,
            last_activity: std::time::Instant::now(),
            security_ui: Default::default(),
            backup: None,
            question: None,
            remote,
            pending_vnc: Vec::new(),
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
        } else if let Some(n) = app.smoke.tabs {
            for _ in 0..n {
                app.new_local_tab();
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
        if app.smoke.multi {
            app.ws_mut().multiexec.on = true;
        }
        if let Some(theme) = app.smoke.theme {
            app.settings.theme = theme;
        }
        app.home = crate::ui::home::home_after(
            false,
            crate::ui::home::HomeEvent::Launch,
            !app.ws().tabs.is_empty(),
        );
        if let Some(view) = app.smoke.view {
            use crate::smoke::View;
            match view {
                View::Home => app.home = true,
                View::HomeList => {
                    app.home = true;
                    app.settings.home_view = Some(crate::ui::home::HomeView::List);
                }
                View::Settings(sec) => {
                    app.settings_open = true;
                    app.settings_section = sec;
                }
                View::Session(kind) => {
                    let mut f = Form::new("");
                    f.kind = kind;
                    app.dialog = Some(f);
                }
                View::Tftp => app.tftp_open = true,
                View::Tool(tool) => app.open_tool(tool),
                View::Overview => {
                    let (ws, tab) = (app.state.active, app.ws().active_tab);
                    app.overview = Some(OverviewState::open_at(ws, tab));
                }
                View::Inbox => app.notes.open = true,
                View::Palette => {
                    app.palette = Some(crate::ui::palette::Palette::new(app.palette_items()));
                }
                View::Ai => app.ai.open = true,
                View::AboutPanel => {
                    #[cfg(target_os = "macos")]
                    crate::about_panel::press_menu_item();
                }
            }
        }
        app
    }

    fn set_home(&mut self, ev: crate::ui::home::HomeEvent) {
        let has_tabs = !self.ws().tabs.is_empty();
        self.home = crate::ui::home::home_after(self.home, ev, has_tabs);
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
        // Connect with the saved session as it is now, not the pane's snapshot.
        let profile = self.library.resolve(profile);
        if let facterm_core::profile::SessionKind::Serial(sp) = &profile.kind
            && sp.port.is_none()
        {
            // Ask which port first; the pane stays idle until then.
            self.sessions.close(pane);
            let ports = facterm_transports::serial::list_ports();
            self.serial_pick = Some(SerialPick {
                pane,
                choice: ports.first().map(|p| p.name.clone()),
                ports,
                profile,
            });
            return;
        }
        self.start_resolved(pane, &profile);
    }

    fn start_resolved(&mut self, pane: PaneId, profile: &SessionProfile) {
        let size = self
            .sizes
            .get(&pane)
            .copied()
            .unwrap_or_else(|| self.size_hint());
        let profile = profile.clone();
        let deps = ConnectDeps {
            library: &self.library.lib,
            secrets: self.library.secrets.as_ref(),
            host_keys: self.known_hosts.clone(),
            sims: &self.sims,
            host_key_policy: self.settings.host_key_policy,
        };
        let transport = transport_for(&profile, &deps).unwrap_or_else(crate::session::failed);
        let log = self.settings.log.wants(&profile.id).then(|| {
            let host = match &profile.kind {
                facterm_core::profile::SessionKind::Ssh(s) => s.host.clone(),
                facterm_core::profile::SessionKind::Telnet(t) => t.host.clone(),
                facterm_core::profile::SessionKind::Serial(s) => s.port.clone().unwrap_or_default(),
                facterm_core::profile::SessionKind::Sim { host, .. } => host.clone(),
                _ => "local".into(),
            };
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            crate::session::LogTarget {
                path: self
                    .settings
                    .log
                    .folder_path()
                    .join(facterm_core::logging::file_name(
                        &self.settings.log.template,
                        &profile.name,
                        &host,
                        now,
                    )),
                timestamps: self.settings.log.timestamps,
            }
        });
        self.sessions.start_logged(pane, transport, size, log);
    }

    pub fn new_tab(&mut self, profile: SessionProfile) {
        if self.open_remote(&profile) {
            return;
        }
        let pane = PaneId(self.state.alloc_id());
        let id = self.state.alloc_id();
        self.start(pane, &profile);
        let explorer = matches!(profile.kind, facterm_core::profile::SessionKind::Ssh(_));
        self.overview = None;
        let ws = self.ws_mut();
        ws.tabs.push(Tab {
            id,
            title: None,
            color: None,
            root: PaneNode::Leaf { pane, profile },
            focused: pane,
            zoomed: None,
            explorer,
        });
        ws.active_tab = ws.tabs.len() - 1;
        self.grab_focus = Some(pane);
        self.set_home(crate::ui::home::HomeEvent::NewTab);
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

    /// Ends a pane's session and forgets what was kept about it.
    fn drop_pane(&mut self, pane: PaneId) {
        self.sessions.close(pane);
        self.sizes.remove(&pane);
        self.explorers.remove(&pane);
        self.watched.remove(&pane);
        self.finished.remove(&pane);
        self.notes.forget(pane);
        if self.find.as_ref().is_some_and(|f| f.pane == pane) {
            self.find = None;
        }
    }

    /// Remembers a tab about to close, for "Reopen closed tab".
    fn remember_closed(&mut self, ws: u64, at: usize, tab: Tab) {
        self.closed.push(ClosedTab { ws, at, tab });
        if self.closed.len() > CLOSED_TABS {
            self.closed.remove(0);
        }
    }

    /// Brings the last closed tab back with its splits, name and colour, and
    /// connects its sessions again.
    fn reopen_tab(&mut self) {
        let Some(ClosedTab { ws, at, mut tab }) = self.closed.pop() else {
            self.info("No closed tab to reopen.".into());
            return;
        };
        // Its workspace may be gone: then it comes back in this one.
        if let Some(i) = self.state.workspaces.iter().position(|w| w.id == ws) {
            self.state.switch(i);
        }
        tab.id = self.state.alloc_id();
        let (focused, zoomed) = (tab.focused, tab.zoomed);
        let state = &mut self.state;
        tab.root.for_each_pane_mut(&mut |p| {
            let new = PaneId(state.alloc_id());
            // A device kept out of MultiExec stays out of it.
            let excluded = &mut state.workspaces[state.active].multiexec.excluded;
            if excluded.remove(p) {
                excluded.insert(new);
            }
            if *p == focused {
                tab.focused = new;
            }
            if Some(*p) == zoomed {
                tab.zoomed = Some(new);
            }
            *p = new;
        });
        let panes: Vec<(PaneId, SessionProfile)> = tab
            .root
            .leaves()
            .into_iter()
            .filter_map(|p| Some((p, tab.root.profile(p)?.clone())))
            .collect();
        let ws = self.ws_mut();
        let at = at.min(ws.tabs.len());
        ws.tabs.insert(at, tab);
        self.overview = None;
        self.select_tab(at);
        for (p, profile) in panes {
            self.start(p, &profile);
        }
    }

    /// Takes a pane out of its split into a tab of its own; its session goes on.
    fn pane_to_tab(&mut self, pane: PaneId) {
        let id = self.state.alloc_id();
        let ws = self.ws_mut();
        let Some(ti) = ws.tabs.iter().position(|t| t.root.contains(pane)) else {
            return;
        };
        let tab = &mut ws.tabs[ti];
        let (Some(profile), Some(rest)) = (
            tab.root.profile(pane).cloned(),
            tab.root.clone().remove(pane),
        ) else {
            return;
        };
        tab.root = rest;
        if tab.focused == pane {
            tab.focused = tab.root.leaves()[0];
        }
        if tab.zoomed == Some(pane) {
            tab.zoomed = None;
        }
        let explorer = tab.explorer;
        ws.tabs.insert(
            ti + 1,
            Tab {
                id,
                title: None,
                color: None,
                root: PaneNode::Leaf { pane, profile },
                focused: pane,
                zoomed: None,
                explorer,
            },
        );
        self.select_tab(ti + 1);
    }

    /// Shows `pane`, wherever it is.
    fn go_to(&mut self, pane: PaneId) {
        let found = self
            .state
            .workspaces
            .iter()
            .enumerate()
            .find_map(|(w, ws)| {
                let t = ws.tabs.iter().position(|t| t.root.contains(pane))?;
                Some((w, t))
            });
        if let Some((w, t)) = found {
            self.show_tab(w, t, Some(pane));
        }
    }

    fn show_tab(&mut self, ws: usize, tab: usize, pane: Option<PaneId>) {
        self.overview = None;
        self.state.switch(ws);
        if let Some(p) = pane
            && let Some(t) = self.ws_mut().tabs.get_mut(tab)
            && t.root.contains(p)
        {
            t.focused = p;
            if t.zoomed.is_some_and(|z| z != p) {
                t.zoomed = None;
            }
        }
        self.select_tab(tab);
    }

    /// The name a pane goes by: its session's.
    fn pane_name(&self, pane: PaneId) -> String {
        self.state
            .workspaces
            .iter()
            .flat_map(|w| &w.tabs)
            .find_map(|t| t.root.profile(pane))
            .map_or_else(|| "Terminal".into(), |p| p.name.clone())
    }

    fn close_pane(&mut self, pane: PaneId) {
        let ws = self.ws_mut();
        let Some(ti) = ws.tabs.iter().position(|t| t.root.contains(pane)) else {
            return;
        };
        if ws.tabs[ti].root.leaves().len() == 1 {
            self.remove_tab(ti);
            return;
        }
        self.drop_pane(pane);
        let tab = &mut self.ws_mut().tabs[ti];
        let root = std::mem::replace(
            &mut tab.root,
            PaneNode::Leaf {
                pane: PaneId(0),
                profile: SessionProfile::local_default(),
            },
        );
        if let Some(rest) = root.remove(pane) {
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
    }

    fn remove_tab(&mut self, ti: usize) {
        let ws = self.ws_mut();
        if ti >= ws.tabs.len() {
            return;
        }
        let tab = ws.tabs.remove(ti);
        let ws_id = ws.id;
        if ws.active_tab >= ws.tabs.len() {
            ws.active_tab = ws.tabs.len().saturating_sub(1);
        } else if ws.active_tab > ti {
            ws.active_tab -= 1;
        }
        for p in tab.root.leaves() {
            self.drop_pane(p);
        }
        self.remember_closed(ws_id, ti, tab);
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
        self.set_home(crate::ui::home::HomeEvent::RemovedTab);
    }

    fn select_tab(&mut self, i: usize) {
        let ws = self.ws_mut();
        if i < ws.tabs.len() {
            ws.active_tab = i;
            self.grab_focus = self.focused_pane();
            self.set_home(crate::ui::home::HomeEvent::SelectTab);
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

    /// Live panes a paste in `pane` goes to (all of MultiExec's when it is on).
    fn paste_targets(&self, pane: PaneId) -> Vec<PaneId> {
        let sessions = &self.sessions;
        let live = |p: PaneId| matches!(sessions.status(p), PaneStatus::Connected);
        input_targets(self.ws(), facterm_core::input::Source::Paste, pane, &live)
    }

    fn paste(&mut self, pane: PaneId) {
        let Some(text) = self.read_clipboard() else {
            return;
        };
        let targets = self.paste_targets(pane);
        let unprotected = targets.iter().any(|p| {
            self.sessions
                .model(*p)
                .is_some_and(|m| !m.lock().mode().bracketed_paste)
        });
        if self.settings.paste_guard && paste_needs_asking(&text, unprotected) {
            let target = match targets.as_slice() {
                [one] => self.pane_name(*one),
                many => format!("{} sessions", many.len()),
            };
            self.modal = Some(dialogs::paste_modal(targets, &target, text));
            return;
        }
        self.paste_text(&targets, &text);
    }

    fn paste_text(&mut self, targets: &[PaneId], text: &str) {
        for &p in targets {
            if self.sessions.status(p) != PaneStatus::Connected {
                continue;
            }
            // Each pane gets the paste encoded for its own mode (bracketed or not).
            if let Some(model) = self.sessions.model(p) {
                let mode = model.lock().mode();
                self.sessions
                    .input(p, facterm_term::keys::encode_paste(text, mode));
            }
        }
    }

    /// Typed bytes from `from`, fanned out by MultiExec.
    fn type_input(&mut self, from: PaneId, bytes: Vec<u8>) {
        let sessions = &self.sessions;
        let live = |p: PaneId| p == from || matches!(sessions.status(p), PaneStatus::Connected);
        let targets = input_targets(
            self.ws(),
            facterm_core::input::Source::Keyboard,
            from,
            &live,
        );
        for p in targets {
            self.sessions.input(p, bytes.clone());
        }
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

    pub(crate) fn run(&mut self, ctx: &egui::Context, cmd: AppCommand) {
        use AppCommand::*;
        if self.home && crate::ui::home::targets_terminal(cmd) && !self.ws().tabs.is_empty() {
            self.home = false;
        }
        if self.overview.is_some()
            && (crate::ui::home::targets_terminal(cmd)
                || matches!(
                    cmd,
                    ShowHome
                        | QuickConnect
                        | GotoWorkspace(_)
                        | GotoTab(_)
                        | NextTab
                        | PrevTab
                        | PrevPrompt
                        | NextPrompt
                ))
        {
            self.overview = None;
        }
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
            NextTab | PrevTab if self.home => {
                // From Home, go to the workspace's active tab.
                self.set_home(crate::ui::home::HomeEvent::NextPrev);
                self.grab_focus = self.focused_pane();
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
            QuickConnect => {
                self.set_home(crate::ui::home::HomeEvent::ShowHome);
                self.home_ui.focus_search = true;
            }
            Reconnect => {
                if let Some(p) = focused {
                    self.connect(p);
                }
            }
            ToggleSidebar if self.settings.sidebar && !self.sidebar_fits => {
                self.info(
                    "No room for the sidebar. Widen the window, or close the files or the assistant."
                        .into(),
                );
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
            MoveTabLeft | MoveTabRight => {
                let ws = self.ws_mut();
                let i = ws.active_tab;
                let to = if cmd == MoveTabLeft {
                    i.saturating_sub(1)
                } else {
                    i + 1
                };
                move_tab(ws, i, to);
            }
            ExportOutput => {
                if let Some(p) = focused {
                    self.export_output(p);
                }
            }
            ToggleAi => self.ai.open = !self.ai.open,
            QuickScan => {
                if let Some(p) = focused {
                    self.quick_scan(p);
                }
            }
            AnalyzeDevice => {
                if let Some(p) = focused {
                    self.analyze(ctx, p);
                }
            }
            GotoWorkspace(i) => {
                if i < self.state.workspaces.len() {
                    self.state.switch(i);
                    self.grab_focus = self.focused_pane();
                    self.set_home(crate::ui::home::HomeEvent::GotoWorkspace);
                }
            }
            OpenPalette => {
                self.palette = Some(crate::ui::palette::Palette::new(self.palette_items()));
            }
            ToggleMultiExec => {
                let mx = &mut self.ws_mut().multiexec;
                mx.on = !mx.on;
            }
            ShowHome => self.set_home(crate::ui::home::HomeEvent::ShowHome),
            ToggleHighlight => self.settings.highlight = !self.settings.highlight,
            ToggleTftp => self.tftp_open = !self.tftp_open,
            OpenTool(tool) if !self.tools_open.contains(&tool) => self.open_tool(tool),
            OpenTool(tool) => {
                if let Some(i) = self.tools_open.iter().position(|t| *t == tool) {
                    self.tools_open.remove(i);
                } else {
                    self.tools_open.push(tool);
                }
            }
            OpenSettings => self.settings_open = true,
            ToggleOverview => {
                self.overview = match self.overview {
                    Some(_) => {
                        self.grab_focus = self.focused_pane();
                        None
                    }
                    None => Some(OverviewState::open_at(
                        self.state.active,
                        self.ws().active_tab,
                    )),
                };
            }
            ToggleInbox => self.notes.open = !self.notes.open,
            ReopenTab => self.reopen_tab(),
            RenameTab => {
                if !self.ws().tabs.is_empty() {
                    self.ask_rename_tab(self.ws().active_tab);
                }
            }
            PrevPrompt | NextPrompt => {
                if let Some(m) = focused.and_then(|p| self.sessions.model(p)) {
                    m.lock().jump_prompt(cmd == PrevPrompt);
                }
            }
        }
    }

    fn ask_rename_tab(&mut self, i: usize) {
        if let Some(tab) = self.ws().tabs.get(i) {
            let now = tab.title.clone().unwrap_or_default();
            self.modal = Some(Modal::prompt(
                "Rename tab",
                "Name (empty: follow the session)",
                &now,
                Pending::RenameTab(tab.id),
            ));
        }
    }

    /// Open a saved session in a new tab.
    fn open_profile(&mut self, id: &str) {
        if let Some(p) = self.library.lib.get(id).cloned() {
            self.settings.remember(id);
            self.new_tab(p);
        }
    }

    /// Split `target` and open the saved session `id` in the new pane.
    fn open_split(&mut self, target: Option<PaneId>, id: &str, dir: SplitDir, fresh_first: bool) {
        let Some(profile) = self.library.lib.get(id).cloned() else {
            return;
        };
        self.settings.remember(id);
        if self.open_remote(&profile) {
            return;
        }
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
            ..Default::default()
        };
        self.new_tab(profile);
    }

    /// Tells the user about something that went wrong or needs a look.
    fn note(&mut self, msg: String) {
        let (title, body) = split_note(&msg);
        self.notes.push(Level::Warning, title, body, None);
    }

    /// Tells the user about something that went as asked.
    fn info(&mut self, msg: String) {
        let (title, body) = split_note(&msg);
        self.notes.push(Level::Info, title, body, None);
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
                        let mut f = Form::from_profile(p, pw, pp);
                        f.log = self.settings.log.sessions.get(&id).copied();
                        f.proxy_password.stored =
                            self.library.secret(&id, Secret::ProxyPassword).is_some();
                        if matches!(f.kind, crate::ui::session_dialog::FormKind::Serial) {
                            f.ports = facterm_transports::serial::list_ports()
                                .into_iter()
                                .map(|p| p.name)
                                .collect();
                        }
                        self.dialog = Some(f);
                    }
                    Ok(())
                }
                A::Duplicate(id) => self.library.duplicate(&id).map(|_| ()),
                A::Delete(id) => {
                    if let Some(p) = self.library.lib.get(&id) {
                        let users = self.library.jump_dependents(&id);
                        let mut message =
                            "The saved session is removed. Open tabs stay open.".to_string();
                        if !users.is_empty() {
                            message.push_str(&format!(
                                "\n\nThese sessions use it as a jump host and will not connect until you choose another one:\n{}",
                                users.join("\n")
                            ));
                        }
                        self.modal = Some(Modal::confirm(
                            &format!("Delete “{}”?", p.name),
                            &message,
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
                A::Hide => {
                    self.settings.sidebar = false;
                    Ok(())
                }
            };
            if let Err(e) = r {
                self.note(e);
            }
        }
    }

    pub(crate) fn handle_answer(&mut self, then: Pending, value: Option<String>) {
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
            (Pending::DeleteFiles(pane, names), _) => {
                if let (Some(fs), Some(st)) =
                    (self.sessions.files(pane), self.explorers.get_mut(&pane))
                {
                    let rt = self.sessions.runtime();
                    let ctx = self.egui_ctx.clone();
                    let c = explorer::Ctx {
                        fs: &fs,
                        rt: &rt,
                        egui: &ctx,
                    };
                    let paths: Vec<String> = names.iter().map(|n| st.full(n)).collect();
                    let fs2 = fs.clone();
                    st.op(&c, None, async move {
                        for p in paths {
                            fs2.remove(&p).await?;
                        }
                        Ok(())
                    });
                }
                Ok(())
            }
            (Pending::NewWorkspace, Some(name)) => {
                let i = self.state.add(&name);
                self.state.switch(i);
                Ok(())
            }
            (Pending::RenameWorkspace(i), Some(name)) => {
                self.state.rename(i, &name);
                Ok(())
            }
            (Pending::CloseWorkspace(i), _) => {
                self.close_workspace(i);
                Ok(())
            }
            (Pending::Overwrite, _) => {
                for j in std::mem::take(&mut self.pending_jobs) {
                    self.start_job(j);
                }
                Ok(())
            }
            (Pending::RenameTab(id), Some(name)) => {
                let mut tabs = self.state.workspaces.iter_mut().flat_map(|w| &mut w.tabs);
                if let Some(tab) = tabs.find(|t| t.id == id) {
                    tab.title = (!name.is_empty()).then_some(name);
                }
                self.grab_focus = self.focused_pane();
                Ok(())
            }
            (Pending::Paste(targets, text), never) => {
                if never.is_some() {
                    self.settings.paste_guard = false;
                }
                self.paste_text(&targets, &text);
                self.grab_focus = self.focused_pane();
                Ok(())
            }
            _ => Ok(()),
        };
        if let Err(e) = r {
            self.note(e);
        }
    }

    // ---- Agent connector ----------------------------------------------------

    /// Start/stop the connector, answer agent requests, show its windows.
    fn agent_frame(&mut self, ctx: &egui::Context) {
        let Some(mut a) = self.agent.take() else {
            return;
        };
        let shared = self
            .state
            .workspaces
            .iter()
            .any(|w| w.agent_access != facterm_core::workspace::AgentAccess::Off);
        let wake_ctx = ctx.clone();
        let wake: std::sync::Arc<dyn Fn() + Send + Sync> =
            std::sync::Arc::new(move || wake_ctx.request_repaint());
        a.core
            .approvals
            .set_timeout(i64::from(self.settings.agent.approval_timeout_secs.max(60)) * 1000);
        a.sync(
            self.settings.agent.enabled && shared,
            self.settings.agent.port,
            &self.sessions.runtime(),
            wake,
        );
        let now = crate::agent::now_ms();
        a.poll(self, now);
        if !a.core.approvals.pending().is_empty() {
            // Timeouts must fire without input.
            ctx.request_repaint_after(std::time::Duration::from_secs(1));
        }
        if std::mem::take(&mut a.core.new_request)
            && !ctx.input(|i| i.viewport().focused.unwrap_or(true))
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(
                egui::UserAttentionType::Informational,
            ));
        }
        let t = self.tokens;
        let names: Vec<(u64, String)> = self
            .state
            .workspaces
            .iter()
            .map(|w| (w.id, w.name.clone()))
            .collect();
        let name_of = |id: u64| {
            names
                .iter()
                .find(|(i, _)| *i == id)
                .map(|(_, n)| n.clone())
                .unwrap_or_default()
        };
        let mut answers = Vec::new();
        if a.queue_open {
            let reqs = a.core.approvals.pending().to_vec();
            answers.extend(crate::ui::agent::queue_window(
                ctx,
                &mut a.queue_open,
                &reqs,
                &name_of,
                &t,
            ));
        }
        if a.activity_open {
            crate::ui::agent::activity_window(ctx, &mut a.activity_open, &a.core.audit, &t);
        }
        for (id, choice) in answers {
            a.core.answer(self, id, choice, now);
        }
        self.agent = Some(a);
    }

    /// Banners for waiting requests and the AGENT chip, over visible panes.
    fn agent_overlays(
        &mut self,
        ctx: &egui::Context,
        ui: &egui::Ui,
        rects: &[(PaneId, egui::Rect)],
    ) {
        let Some(mut a) = self.agent.take() else {
            return;
        };
        let t = self.tokens;
        let full =
            self.ws().agent_access == facterm_core::workspace::AgentAccess::Full && a.running();
        let mut answers = Vec::new();
        for (pane, rect) in rects {
            if full {
                crate::ui::agent::chip(ui, *rect, &t);
            }
            let reqs: Vec<&facterm_mcp::gate::PendingRequest> =
                a.core.approvals.pending_for_pane(pane.0).collect();
            crate::ui::agent::banners(ctx, pane.0, *rect, &reqs, &t, &mut answers);
        }
        let now = crate::agent::now_ms();
        for (id, choice) in answers {
            a.core.answer(self, id, choice, now);
        }
        self.agent = Some(a);
    }

    /// Open a saved session in a new tab of workspace `ws_i` without
    /// switching to it.
    fn new_tab_in(&mut self, ws_i: usize, profile: SessionProfile) -> PaneId {
        let pane = PaneId(self.state.alloc_id());
        let id = self.state.alloc_id();
        self.start(pane, &profile);
        let explorer = matches!(profile.kind, facterm_core::profile::SessionKind::Ssh(_));
        let ws = &mut self.state.workspaces[ws_i];
        ws.tabs.push(Tab {
            id,
            title: None,
            color: None,
            root: PaneNode::Leaf { pane, profile },
            focused: pane,
            zoomed: None,
            explorer,
        });
        if ws_i == self.state.active {
            ws.active_tab = ws.tabs.len() - 1;
        }
        pane
    }

    // ---- AI panel and device analysis ------------------------------------

    fn ai_config(&self) -> Option<facterm_core::ai::AiConfig> {
        self.settings
            .ai
            .as_ref()
            .map(|a| facterm_core::ai::AiConfig {
                provider: facterm_core::ai::Provider::from_id(&a.provider),
                model: a.model.clone(),
                base_url: a.base_url.clone(),
            })
    }

    fn ai_key(&self, p: facterm_core::ai::Provider) -> String {
        self.library
            .secrets
            .get(&facterm_core::secrets::ai_key(p.id()))
            .ok()
            .flatten()
            .unwrap_or_default()
    }

    fn open_ai_settings(&mut self) {
        use facterm_core::ai::{DEFAULT_LOCAL_URL, Provider};
        let cfg = self.ai_config();
        let provider = cfg.as_ref().map_or(Provider::Anthropic, |c| c.provider);
        self.ai.settings = Some(crate::ai::SettingsForm {
            provider,
            model: cfg
                .as_ref()
                .map(|c| c.model.clone())
                .filter(|m| !m.trim().is_empty())
                .unwrap_or_else(|| provider.default_model().to_string()),
            base_url: cfg
                .as_ref()
                .and_then(|c| c.base_url.clone())
                .unwrap_or_else(|| DEFAULT_LOCAL_URL.to_string()),
            key: String::new(),
            has_key: !self.ai_key(provider).is_empty(),
        });
    }

    fn pane_text(&self, p: PaneId) -> Option<String> {
        self.sessions.model(p).map(|m| m.lock().lines_text())
    }

    fn ai_send(&mut self, ctx: &egui::Context, text: String) {
        use crate::ai::{Message, Role, context_for, history};
        let Some(cfg) = self.ai_config() else {
            self.open_ai_settings();
            return;
        };
        let key = self.ai_key(cfg.provider);
        let context = if self.ai.include_output {
            self.focused_pane()
                .and_then(|p| self.pane_text(p))
                .map(|t| context_for(&t))
        } else {
            None
        };
        self.ai.last_context_lines = context.as_ref().map(|c| c.1);
        self.ai.messages.push(Message {
            role: Role::User,
            text,
        });
        let hist = history(&self.ai.messages);
        let ctx_text = context.map(|c| c.0).unwrap_or_default();
        let rt = self.sessions.runtime();
        self.ai.pending = Some(crate::ai::spawn(&rt, ctx, move || {
            let req = facterm_core::ai::build_chat(&cfg, &key, &hist, &ctx_text);
            crate::ai_client::send(&req, &cfg, crate::ai_client::TIMEOUT)
        }));
    }

    fn quick_scan(&mut self, p: PaneId) {
        let text = self.pane_text(p).unwrap_or_default();
        let result = facterm_core::parsers::quick_parse(&text)
            .ok_or_else(|| facterm_core::parsers::NOT_RECOGNIZED.to_string());
        self.ai.analysis = Some(crate::ai::Analysis {
            kind: crate::ai::AnalysisKind::Quick,
            pending: None,
            result: Some(result),
        });
    }

    fn analyze(&mut self, ctx: &egui::Context, p: PaneId) {
        let Some(cfg) = self.ai_config() else {
            self.note("Set up an AI provider first (AI → Settings).".into());
            self.open_ai_settings();
            return;
        };
        let key = self.ai_key(cfg.provider);
        let (context, _) = crate::ai::context_for(&self.pane_text(p).unwrap_or_default());
        let rt = self.sessions.runtime();
        let pending = crate::ai::spawn(&rt, ctx, move || {
            let req = facterm_core::ai::build_analysis(&cfg, &key, &context);
            let reply = crate::ai_client::send(&req, &cfg, crate::ai_client::TIMEOUT)?;
            facterm_core::parsers::parse_ai_reply(&reply)
        });
        self.ai.analysis = Some(crate::ai::Analysis {
            kind: crate::ai::AnalysisKind::Ai,
            pending: Some(pending),
            result: None,
        });
    }

    /// Type `bytes` into `pane` only (AI input is never broadcast).
    fn ai_input(&mut self, pane: PaneId, bytes: Vec<u8>) {
        let sessions = &self.sessions;
        let live = |p: PaneId| matches!(sessions.status(p), PaneStatus::Connected);
        let targets = input_targets(
            self.ws(),
            facterm_core::input::Source::AiInsert,
            pane,
            &live,
        );
        for p in targets {
            self.sessions.input(p, bytes.clone());
        }
        self.grab_focus = Some(pane);
    }

    fn ai_frame(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        use crate::ai::{Message, Role};
        use crate::ui::ai_panel::{self, PanelAction, SettingsOutcome};
        // Finished requests.
        if let Some(r) = self.ai.pending.as_ref().and_then(|p| p.poll()) {
            self.ai.pending = None;
            self.ai.messages.push(match r {
                Ok(text) => Message {
                    role: Role::Assistant,
                    text,
                },
                Err(text) => Message {
                    role: Role::Error,
                    text,
                },
            });
        }
        if let Some(a) = &mut self.ai.analysis
            && let Some(r) = a.pending.as_ref().and_then(|p| p.poll())
        {
            a.pending = None;
            a.result = Some(r);
        }
        let t = self.tokens;
        let mut actions = Vec::new();
        if self.ai.open {
            let others = if self.explorer_shown() {
                crate::settings::EXPLORER_W.0
            } else {
                0.0
            };
            let cfg = self.ai_config();
            let label = cfg
                .as_ref()
                .map(|c| {
                    let who = match c.provider {
                        facterm_core::ai::Provider::Local => "Local model",
                        p => p.label(),
                    };
                    format!("{who} · {}", c.model())
                })
                .unwrap_or_default();
            egui::Panel::right("ai-panel")
                .resizable(true)
                .default_size(ai_panel::WIDTH.1)
                .size_range(room_for(ui.available_width() - others, ai_panel::WIDTH))
                .show_separator_line(false)
                .frame(egui::Frame::new().inner_margin(egui::Margin {
                    left: 4,
                    right: 12,
                    top: 0,
                    bottom: 4,
                }))
                .show(ui, |ui| {
                    ui.reset_style();
                    actions = ai_panel::show(ui, &mut self.ai, cfg.is_some(), &label, &t);
                });
        }
        for a in actions {
            match a {
                PanelAction::Send(text) => self.ai_send(ctx, text),
                PanelAction::OpenSettings => self.open_ai_settings(),
                PanelAction::Close => self.ai.open = false,
                PanelAction::NewChat => {
                    self.ai.messages.clear();
                    self.ai.last_context_lines = None;
                }
                PanelAction::Copy(text) => ctx.copy_text(text.trim_end().to_string()),
                PanelAction::Insert(text) => match self.focused_pane() {
                    None => self.note("Open a terminal first.".into()),
                    Some(p) => {
                        let bracketed = self
                            .sessions
                            .model(p)
                            .is_some_and(|m| m.lock().mode().bracketed_paste);
                        match crate::ai::insert_bytes(&text, bracketed) {
                            Some(b) => self.ai_input(p, b),
                            None => {
                                ctx.copy_text(text.trim_end().to_string());
                                self.info(
                                    "This session cannot take several lines without running them, so they were copied instead. Paste them line by line, or use Run.".into(),
                                );
                            }
                        }
                    }
                },
                PanelAction::Run(text) => match self.focused_pane() {
                    None => self.note("Open a terminal first.".into()),
                    Some(p) => self.ai.confirm_run = Some((p, text)),
                },
            }
        }
        if let Some(form) = &mut self.ai.settings {
            match ai_panel::settings_dialog(ctx, form, &t) {
                Some(SettingsOutcome::Save) => {
                    let form = self.ai.settings.take().expect("open");
                    let cfg = form.config();
                    let model = if cfg.model.is_empty() {
                        form.provider.default_model().to_string()
                    } else {
                        cfg.model.clone()
                    };
                    self.settings.ai = Some(crate::settings::AiPrefs {
                        provider: form.provider.id().to_string(),
                        model,
                        base_url: cfg.base_url.clone(),
                    });
                    if !form.key.trim().is_empty()
                        && let Err(e) = self.library.secrets.set(
                            &facterm_core::secrets::ai_key(form.provider.id()),
                            form.key.trim(),
                        )
                    {
                        self.note(format!("The API key could not be saved: {e}"));
                    }
                }
                Some(SettingsOutcome::Cancel) => self.ai.settings = None,
                None => {}
            }
        }
        if let Some((pane, text)) = self.ai.confirm_run.clone() {
            let name = self
                .ws()
                .tabs
                .iter()
                .find_map(|t| t.root.profile(pane).map(|p| p.name.clone()))
                .unwrap_or_else(|| "this terminal".into());
            match ai_panel::confirm_run(ctx, &name, &text, &t) {
                Some(true) => {
                    self.ai.confirm_run = None;
                    self.ai_input(pane, crate::ai::run_bytes(&text));
                }
                Some(false) => self.ai.confirm_run = None,
                None => {}
            }
        }
        if let Some(a) = &self.ai.analysis {
            use crate::ui::analysis::{self, AnalysisAction};
            match analysis::show(ctx, a, &t) {
                Some(AnalysisAction::Close) => self.ai.analysis = None,
                Some(AnalysisAction::CopyJson(json)) => ctx.copy_text(json),
                Some(AnalysisAction::ExportJson { name, json }) => {
                    if let Some(path) = rfd::FileDialog::new()
                        .set_title("Export device analysis")
                        .set_file_name(name)
                        .add_filter("JSON", &["json"])
                        .save_file()
                        && let Err(e) = std::fs::write(&path, json)
                    {
                        self.note(format!("Could not save {}: {e}", path.display()));
                    }
                }
                None => {}
            }
        }
    }

    fn export_output(&mut self, pane: PaneId) {
        let Some(model) = self.sessions.model(pane) else {
            return;
        };
        let name = self
            .ws()
            .tabs
            .iter()
            .find_map(|t| t.root.profile(pane).map(|p| p.name.clone()))
            .unwrap_or_default();
        let text = model.lock().lines_text();
        let Some(path) = rfd::FileDialog::new()
            .set_title("Export terminal output")
            .set_file_name(export_file_name(&name))
            .add_filter("Text / Config", &["txt", "cfg", "conf", "log"])
            .add_filter("All files", &["*"])
            .save_file()
        else {
            return;
        };
        if let Err(e) = std::fs::write(&path, text) {
            self.note(format!("Could not save {}: {e}", path.display()));
        }
    }

    pub(crate) fn close_tabs_cmd(&mut self, what: TabClose) {
        let before = self.ws().tabs.clone();
        let gone = close_tabs(self.ws_mut(), what);
        for p in &gone {
            self.drop_pane(*p);
        }
        let ws = self.ws().id;
        // The leftmost last, so reopening puts each one back in its place.
        for (i, tab) in before.into_iter().enumerate().rev() {
            if gone.contains(&tab.focused) {
                self.remember_closed(ws, i, tab);
            }
        }
        self.find = None;
        self.grab_focus = self.focused_pane();
    }

    fn duplicate_tab(&mut self, i: usize) {
        if let Some(p) = self
            .ws()
            .tabs
            .get(i)
            .and_then(|t| t.root.profile(t.focused).cloned())
        {
            self.new_tab(p);
        }
    }

    fn ask_close_workspace(&mut self, i: usize) {
        let Some(w) = self.state.workspaces.get(i) else {
            return;
        };
        let live = workspace_panes(w)
            .into_iter()
            .filter(|p| {
                matches!(
                    self.sessions.status(*p),
                    PaneStatus::Connected | PaneStatus::Connecting
                )
            })
            .count();
        if live == 0 {
            self.close_workspace(i);
        } else {
            self.modal = Some(Modal::confirm(
                &format!("Close workspace “{}”?", w.name),
                &format!(
                    "{live} session{} in it will be disconnected.",
                    if live == 1 { "" } else { "s" }
                ),
                "Close workspace",
                true,
                Pending::CloseWorkspace(i),
            ));
        }
    }

    fn close_workspace(&mut self, i: usize) {
        if let Some(w) = self.state.remove(i) {
            for p in workspace_panes(&w) {
                self.drop_pane(p);
            }
        }
        self.find = None;
        self.grab_focus = self.focused_pane();
    }

    /// What a tab is called: the name the user gave it, the title its
    /// program set, or its session's name.
    fn tab_title(&self, tab: &Tab) -> String {
        tab.title
            .clone()
            .or_else(|| {
                self.sessions
                    .model(tab.focused)
                    .and_then(|m| m.lock().title())
                    .filter(|s| !s.trim().is_empty())
            })
            .or_else(|| tab.root.profile(tab.focused).map(|p| p.name.clone()))
            .unwrap_or_else(|| "Terminal".into())
    }

    fn palette_items(&self) -> Vec<crate::ui::palette::Item> {
        use crate::ui::palette::{Item, Target};
        let mut items = Vec::new();
        for (wi, w) in self.state.workspaces.iter().enumerate() {
            for (ti, tab) in w.tabs.iter().enumerate() {
                let profile = tab.root.profile(tab.focused);
                let label = self.tab_title(tab);
                let n = tab.root.leaves().len();
                let mut detail = match profile {
                    // The program changed the title: say which session it is.
                    Some(p) if p.name != label => format!("{} · ", p.name),
                    _ => String::new(),
                };
                detail.push_str(statusbar::status_word(&self.sessions.status(tab.focused)));
                if n > 1 {
                    detail.push_str(&format!(" · {n} panes"));
                }
                if self.state.workspaces.len() > 1 {
                    detail.push_str(&format!(" · {}", w.name));
                }
                items.push(Item {
                    label,
                    detail,
                    hint: if wi == self.state.active && ti < 9 {
                        crate::shortcuts::label(AppCommand::GotoTab(ti), self.os)
                            .replace("1…9", &(ti + 1).to_string())
                    } else {
                        String::new()
                    },
                    target: Target::Tab { ws: wi, tab: ti },
                    icon: profile.map(|p| crate::ui::icons::for_kind(&p.kind)),
                    recent: None,
                });
            }
        }
        let mut profiles: Vec<&SessionProfile> = self.library.lib.profiles.iter().collect();
        profiles.sort_by(|a, b| facterm_core::library::natural_cmp(&a.name, &b.name));
        for p in profiles {
            let mut detail = statusbar::endpoint(p);
            if !p.folder.is_empty() {
                detail.push_str(&format!(" · {}", p.folder));
            }
            items.push(Item {
                label: p.name.clone(),
                detail,
                hint: String::new(),
                target: Target::Session(p.id.clone()),
                icon: Some(crate::ui::icons::for_kind(&p.kind)),
                recent: self.settings.recents.iter().position(|r| *r == p.id),
            });
        }
        items.push(Item {
            label: "Local shell".into(),
            detail: "this computer".into(),
            hint: crate::shortcuts::label(AppCommand::NewLocalTab, self.os),
            target: Target::Local,
            icon: None,
            recent: None,
        });
        if self.state.workspaces.len() > 1 {
            for (i, w) in self.state.workspaces.iter().enumerate() {
                items.push(Item {
                    label: w.name.clone(),
                    detail: match w.tabs.len() {
                        1 => "1 tab".into(),
                        n => format!("{n} tabs"),
                    },
                    hint: String::new(),
                    target: Target::Workspace(i),
                    icon: None,
                    recent: None,
                });
            }
        }
        for (cmd, label) in crate::shortcuts::COMMANDS {
            items.push(Item {
                label: (*label).into(),
                detail: String::new(),
                hint: crate::shortcuts::label(*cmd, self.os),
                target: Target::Command(*cmd),
                icon: None,
                recent: None,
            });
        }
        items
    }

    /// Session dialog and confirm/prompt dialogs, drawn over everything.
    fn dialogs(&mut self, ctx: &egui::Context) {
        let t = self.tokens;
        if let Some(p) = &mut self.palette {
            use crate::ui::palette::{Outcome, Target};
            match crate::ui::palette::show(ctx, p, &t) {
                Some(Outcome::Close) => self.palette = None,
                Some(Outcome::Run(target, alt)) => {
                    self.palette = None;
                    match target {
                        Target::Tab { ws, tab } => self.show_tab(ws, tab, None),
                        Target::Quick(q) => self.quick_connect(q),
                        Target::Session(id) if alt => {
                            self.open_split(None, &id, SplitDir::Row, false)
                        }
                        Target::Session(id) => self.open_profile(&id),
                        Target::Local => self.new_local_tab(),
                        Target::Workspace(i) => self.run(ctx, AppCommand::GotoWorkspace(i)),
                        Target::Command(c) => self.run(ctx, c),
                    }
                }
                None => {}
            }
        }
        if let Some(pick) = &mut self.serial_pick {
            let mut outcome: Option<bool> = None;
            let resp = dialogs::sheet("serial-pick", 20, &t).show(ctx, |ui| {
                ui.set_width(380.0);
                crate::ui::kit::title(ui, &format!("Connect “{}”", pick.profile.name));
                ui.label(egui::RichText::new("Which serial port?").color(t.text_dim));
                ui.add_space(8.0);
                if pick.ports.is_empty() {
                    crate::ui::tool_parts::notice(
                        ui,
                        crate::ui::icons::WARNING,
                        t.warning,
                        "No serial port found. Plug the adapter in and press Refresh.",
                    );
                }
                for p in &pick.ports {
                    let label = if p.description.is_empty() {
                        p.name.clone()
                    } else {
                        format!("{}   {}", p.name, p.description)
                    };
                    ui.radio_value(&mut pick.choice, Some(p.name.clone()), label);
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if crate::ui::kit::icon_button(
                        ui,
                        crate::ui::icons::REFRESH,
                        "Refresh",
                        false,
                        &t,
                    )
                    .clicked()
                    {
                        pick.ports = facterm_transports::serial::list_ports();
                        if pick
                            .choice
                            .as_ref()
                            .is_none_or(|c| !pick.ports.iter().any(|p| &p.name == c))
                        {
                            pick.choice = pick.ports.first().map(|p| p.name.clone());
                        }
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add_enabled_ui(pick.choice.is_some(), |ui| {
                            if crate::ui::kit::primary_button(ui, "Connect", &t).clicked() {
                                outcome = Some(true);
                            }
                        });
                        if crate::ui::kit::secondary_button(ui, "Cancel", &t).clicked() {
                            outcome = Some(false);
                        }
                    });
                });
            });
            if outcome.is_none() && resp.should_close() {
                outcome = Some(false);
            }
            match outcome {
                Some(true) => {
                    let pick = self.serial_pick.take().expect("open");
                    let mut profile = pick.profile;
                    if let facterm_core::profile::SessionKind::Serial(sp) = &mut profile.kind {
                        sp.port = pick.choice;
                    }
                    self.start_resolved(pick.pane, &profile);
                    self.grab_focus = Some(pick.pane);
                }
                Some(false) => self.serial_pick = None,
                None => {}
            }
        }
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
                    match form.log {
                        Some(v) => {
                            self.settings.log.sessions.insert(profile.id.clone(), v);
                        }
                        None => {
                            self.settings.log.sessions.remove(&profile.id);
                        }
                    }
                    let proxy_edit = if form.proxy_kind.is_some() {
                        form.proxy_password.edit()
                    } else {
                        crate::library::SecretEdit::Clear
                    };
                    if let Err(e) = self.library.apply_secret(
                        &profile.id,
                        facterm_core::secrets::Secret::ProxyPassword,
                        proxy_edit,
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
                Some(Answer::Cancel) => {
                    self.modal = None;
                    self.pending_jobs.clear();
                }
                Some(Answer::Ok(then, value)) => {
                    self.modal = None;
                    self.handle_answer(then, value);
                }
                None => {}
            }
        }
    }

    /// Where a drop would land, named.
    fn drop_preview(&self, ctx: &egui::Context, rect: egui::Rect, label: &str) {
        let t = self.tokens;
        let painter = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique("drop-preview"),
        ));
        painter.rect_filled(rect, 8.0, t.accent.gamma_multiply(0.22));
        crate::ui::kit::hairline(&painter, rect, 8.0, t.accent);
        let galley = painter.layout_no_wrap(
            label.to_string(),
            crate::ui::kit::medium(crate::ui::kit::META),
            t.on_accent,
        );
        let plate = egui::Rect::from_center_size(rect.center(), galley.size() + vec2(18.0, 8.0));
        painter.rect_filled(plate, plate.height() / 2.0, t.accent);
        painter.galley(plate.min + vec2(9.0, 4.0), galley, t.on_accent);
    }

    /// A pane dragged by its header over another one: preview, then move it
    /// there (or trade places, in the middle) on release.
    fn pane_drop(&mut self, ctx: &egui::Context, cards: &[(PaneId, egui::Rect)]) {
        let Some(d) = egui::DragAndDrop::payload::<PaneDrag>(ctx) else {
            return;
        };
        let Some(pos) = ctx.pointer_latest_pos() else {
            return;
        };
        ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
        let hit = cards.iter().find(|(p, r)| *p != d.0 && r.contains(pos));
        let Some((target, rect)) = hit.copied() else {
            return;
        };
        let zone = drop_zone(rect, pos);
        let label = match zone {
            DropZone::Center => "Swap",
            z => z.label(),
        };
        self.drop_preview(ctx, zone_preview(rect, zone), label);
        if ctx.input(|i| i.pointer.any_released()) {
            egui::DragAndDrop::clear_payload(ctx);
            let Some(tab) = self.active_tab_mut() else {
                return;
            };
            let moved = match zone {
                DropZone::Center => tab.root.swap(d.0, target),
                DropZone::Left => tab.root.move_beside(d.0, target, SplitDir::Row, true),
                DropZone::Right => tab.root.move_beside(d.0, target, SplitDir::Row, false),
                DropZone::Top => tab.root.move_beside(d.0, target, SplitDir::Col, true),
                DropZone::Bottom => tab.root.move_beside(d.0, target, SplitDir::Col, false),
            };
            if moved {
                tab.focused = d.0;
                self.grab_focus = Some(d.0);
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
        let label = match zone {
            DropZone::Center => "New tab",
            z => z.label(),
        };
        self.drop_preview(ctx, zone_preview(rect, zone), label);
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

    /// Recompile highlight rules when their settings change. A broken user
    /// rule falls back to the built-in rules (the editor shows the error).
    fn refresh_highlighter(&mut self) {
        let key = format!(
            "{:?}{:?}",
            self.settings.highlight_scheme, self.settings.highlight_rules
        );
        if self.highlighter.as_ref().is_some_and(|(_, k)| *k == key) {
            return;
        }
        let scheme = self.settings.highlight_scheme;
        let h = facterm_core::highlight::Highlighter::new(scheme, &self.settings.highlight_rules)
            .or_else(|_| facterm_core::highlight::Highlighter::new(scheme, &[]));
        self.highlighter = h.ok().map(|h| (h, key));
    }

    fn start_tftp(&mut self) {
        let p = self.settings.tftp.clone();
        let Some(root) = p.root.clone() else { return };
        let bind = match format!("{}:{}", p.bind.trim(), p.port).parse::<std::net::SocketAddr>() {
            Ok(a) => a,
            Err(_) => {
                self.tftp_error = Some(format!("“{}” is not an IP address.", p.bind.trim()));
                return;
            }
        };
        if !std::path::Path::new(&root).is_dir() {
            self.tftp_error = Some(format!("Folder not found: {root}"));
            return;
        }
        let cfg = facterm_tftp::ServerConfig {
            root: root.into(),
            bind,
            allow_write: p.allow_write,
        };
        match self.sessions.runtime().block_on(cfg.start()) {
            Ok(h) => {
                self.tftp_error = None;
                let mut rx = h.events();
                self.tftp_rx = Some(h.events());
                let ctx = self.egui_ctx.clone();
                self.sessions.runtime().spawn(async move {
                    while let Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) =
                        rx.recv().await
                    {
                        ctx.request_repaint();
                    }
                });
                self.tftp = Some(h);
            }
            Err(e) => {
                self.note(format!("TFTP: {e}"));
                self.tftp_error = Some(e);
            }
        }
    }

    fn poll_tftp(&mut self) {
        let Some(rx) = &mut self.tftp_rx else { return };
        loop {
            match rx.try_recv() {
                Ok(e) => match self.tftp_log.iter_mut().find(|x| x.id == e.id) {
                    Some(slot) => *slot = e,
                    None => {
                        self.tftp_log.push(e);
                        if self.tftp_log.len() > 50 {
                            self.tftp_log.remove(0);
                        }
                    }
                },
                Err(tokio::sync::broadcast::error::TryRecvError::Lagged(_)) => continue,
                Err(_) => break,
            }
        }
    }

    fn import_report_window(&mut self, ctx: &egui::Context) {
        let Some(text) = self.import_report.clone() else {
            return;
        };
        let t = self.tokens;
        let mut open = true;
        crate::ui::tool_parts::window(ctx, "Import report", &mut open, [560.0, 380.0]).show(
            ctx,
            |ui| {
                if crate::ui::kit::secondary_button_icon(ui, crate::ui::icons::COPY, "Copy", &t)
                    .clicked()
                {
                    ctx.copy_text(text.clone());
                }
                ui.add_space(8.0);
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.add(egui::Label::new(&text).wrap());
                    });
            },
        );
        if !open {
            self.import_report = None;
        }
    }

    fn import_from_electron(&mut self) {
        use facterm_core::import::netpet;
        let default = netpet::netpet_dir()
            .map(|d| d.join(netpet::FILE_NAME))
            .filter(|f| f.is_file());
        let file = default.or_else(|| {
            rfd::FileDialog::new()
                .set_title("Choose netpet-config.json from the previous facterm app")
                .add_filter("facterm (Electron) data", &["json"])
                .pick_file()
        });
        let Some(file) = file else { return };
        let r = {
            let mut kh = self.known_hosts.hosts.lock();
            self.library.import_netpet(&file, &mut kh)
        };
        self.known_hosts.save();
        match r {
            Ok(r) => {
                if let Some(ai) = r.ai.clone() {
                    self.settings.ai = Some(crate::settings::AiPrefs {
                        provider: ai.provider,
                        model: ai.model,
                        base_url: ai.base_url,
                    });
                }
                self.info(import_summary(&r));
            }
            Err(e) => self.note(format!("Import failed: {e}")),
        }
    }

    fn start_job(&mut self, j: Job) {
        let id = self.transfers.start_as(
            if j.up { Direction::Up } else { Direction::Down },
            j.src,
            j.src_path.clone(),
            j.dst,
            j.dst_dir,
            j.name.clone(),
        );
        let name = j.name.unwrap_or_else(|| {
            j.src_path
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or("")
                .to_string()
        });
        self.transfer_rows.push((
            j.pane,
            TransferRow {
                id,
                name,
                up: j.up,
                transferred: 0,
                total: 0,
                outcome: None,
                cancelled: false,
            },
        ));
    }

    /// Apply transfer progress; refresh an explorer when an upload lands.
    fn poll_transfers(&mut self) {
        loop {
            match self.transfer_rx.try_recv() {
                Ok(ev) => {
                    let Some((pane, row)) =
                        self.transfer_rows.iter_mut().find(|(_, r)| r.id == ev.id)
                    else {
                        continue;
                    };
                    row.transferred = ev.transferred;
                    row.total = ev.total;
                    match ev.state {
                        TransferState::Done => {
                            row.outcome = Some(Ok(()));
                            let (pane, up) = (*pane, row.up);
                            let f = self.finished.entry(pane).or_default();
                            f.0 += 1;
                            f.2 = row.name.clone();
                            if up {
                                self.refresh_explorer(pane);
                            }
                        }
                        TransferState::Error(e) => {
                            let f = self.finished.entry(*pane).or_default();
                            f.1 += 1;
                            f.2 = format!("{}: {e}", row.name);
                            row.outcome = Some(Err(e));
                        }
                        TransferState::Cancelled => row.cancelled = true,
                        _ => {}
                    }
                }
                Err(tokio::sync::broadcast::error::TryRecvError::Lagged(_)) => continue,
                Err(_) => break,
            }
        }
        self.report_transfers();
        let checks: Vec<UploadCheck> = std::mem::take(&mut *self.upload_checks.lock());
        for c in checks {
            if c.existing.is_empty() {
                for j in c.jobs {
                    self.start_job(j);
                }
            } else if self.modal.is_none() {
                self.pending_jobs = c.jobs;
                self.modal = Some(overwrite_modal(&c.existing));
            }
        }
    }

    /// Says how a pane's transfers went once they are all over, unless its
    /// file explorer (which lists them) is on screen.
    fn report_transfers(&mut self) {
        let rows = &self.transfer_rows;
        let running = |p: PaneId| {
            rows.iter()
                .any(|(o, r)| *o == p && r.outcome.is_none() && !r.cancelled)
        };
        let over: Vec<PaneId> = self
            .finished
            .keys()
            .copied()
            .filter(|p| !running(*p))
            .collect();
        for pane in over {
            let Some((ok, failed, last)) = self.finished.remove(&pane) else {
                continue;
            };
            let watching = !self.home
                && self.overview.is_none()
                && self
                    .active_tab()
                    .is_some_and(|t| t.explorer && t.focused == pane);
            if watching {
                continue;
            }
            let name = self.pane_name(pane);
            let files = |n: usize| match n {
                1 => "1 file".to_string(),
                n => format!("{n} files"),
            };
            if failed > 0 {
                let title = format!("{name}: {} not copied", files(failed));
                self.notes.push(Level::Danger, title, last, Some(pane));
            } else {
                let title = format!("{name}: {} copied", files(ok));
                let body = if ok == 1 { last } else { String::new() };
                self.notes.push(Level::Success, title, body, Some(pane));
            }
        }
    }

    /// Notices what happened in panes that are not on screen: lost sessions,
    /// bells, new output. `visible` are the panes on screen now.
    fn watch_panes(&mut self, ctx: &egui::Context, visible: Vec<PaneId>) {
        let here = ctx.input(|i| i.viewport().focused.unwrap_or(true));
        for p in &visible {
            if !self.visible.contains(p) {
                self.notes.seen(*p);
            }
        }
        let panes: Vec<PaneId> = self
            .state
            .workspaces
            .iter()
            .flat_map(workspace_panes)
            .collect();
        for p in panes {
            let status = self.sessions.status(p);
            let output = self.sessions.output(p);
            let shown = visible.contains(&p);
            let model = (!shown).then(|| self.sessions.model(p)).flatten();
            // A busy session holds the lock; its bell can wait a frame.
            let rang = model
                .and_then(|m| m.try_lock().map(|mut m| m.take_bell()))
                .unwrap_or(false);
            let w = self.watched.entry(p).or_default();
            let was = w.status.replace(status.clone());
            if shown {
                w.output = output;
                w.bell = false;
            } else {
                // A restarted session counts from zero again.
                w.output = w.output.min(output);
            }
            let mut ring = false;
            if rang {
                w.bell = true;
                ring = w.may_ring();
            }
            if ring {
                let name = self.pane_name(p);
                self.notes.push(Level::Info, name, "Rang the bell", Some(p));
                ask_attention(ctx, here);
            }
            let was_up = matches!(was, Some(PaneStatus::Connected | PaneStatus::Connecting));
            if !was_up || (shown && here) {
                continue;
            }
            let name = self.pane_name(p);
            match &status {
                PaneStatus::Error(e) => {
                    let title = if was == Some(PaneStatus::Connecting) {
                        format!("{name} could not connect")
                    } else {
                        format!("{name} disconnected")
                    };
                    self.notes.push(Level::Danger, title, e.clone(), Some(p));
                    ask_attention(ctx, here);
                }
                PaneStatus::Closed => {
                    let title = format!("{name} closed");
                    self.notes.push(Level::Info, title, "", Some(p));
                }
                _ => {}
            }
        }
        self.visible = visible;
    }

    fn refresh_explorer(&mut self, pane: PaneId) {
        if let (Some(fs), Some(st)) = (self.sessions.files(pane), self.explorers.get_mut(&pane)) {
            let rt = self.sessions.runtime();
            let ctx = self.egui_ctx.clone();
            st.refresh(&explorer::Ctx {
                fs: &fs,
                rt: &rt,
                egui: &ctx,
            });
        }
    }

    /// Queue uploads of local `paths` into remote `dir`, asking first if any exist.
    fn upload(
        &mut self,
        pane: PaneId,
        fs: Arc<dyn FileBackend>,
        dir: String,
        paths: Vec<std::path::PathBuf>,
    ) {
        if paths.is_empty() {
            return;
        }
        let local: Arc<dyn FileBackend> = Arc::new(facterm_transports::localfs::LocalFs::new());
        let jobs: Vec<Job> = paths
            .iter()
            .map(|p| Job {
                pane,
                up: true,
                src: local.clone(),
                src_path: p.to_string_lossy().into_owned(),
                dst: fs.clone(),
                dst_dir: dir.clone(),
                name: None,
            })
            .collect();
        let names: Vec<String> = paths
            .iter()
            .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .collect();
        let inbox = self.upload_checks.clone();
        let ctx = self.egui_ctx.clone();
        self.sessions.runtime().spawn(async move {
            let existing = TransferEngine::existing_names(fs.as_ref(), &dir, &names).await;
            inbox.lock().push(UploadCheck { jobs, existing });
            ctx.request_repaint();
        });
    }

    fn download(&mut self, pane: PaneId, fs: Arc<dyn FileBackend>, names: Vec<String>) {
        let Some(st) = self.explorers.get(&pane) else {
            return;
        };
        let local: Arc<dyn FileBackend> = Arc::new(facterm_transports::localfs::LocalFs::new());
        let single_file =
            names.len() == 1 && st.entries.iter().any(|e| e.name == names[0] && !e.is_dir);
        if single_file {
            // One file: a Save dialog (the OS asks before overwriting).
            let Some(target) = rfd::FileDialog::new().set_file_name(&names[0]).save_file() else {
                return;
            };
            let dir = target
                .parent()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default();
            let name = target.file_name().map(|n| n.to_string_lossy().into_owned());
            self.start_job(Job {
                pane,
                up: false,
                src: fs,
                src_path: st.full(&names[0]),
                dst: local,
                dst_dir: dir,
                name,
            });
            return;
        }
        let Some(folder) = rfd::FileDialog::new()
            .set_title("Download to folder")
            .pick_folder()
        else {
            return;
        };
        let jobs: Vec<Job> = names
            .iter()
            .map(|n| Job {
                pane,
                up: false,
                src: fs.clone(),
                src_path: st.full(n),
                dst: local.clone(),
                dst_dir: folder.to_string_lossy().into_owned(),
                name: None,
            })
            .collect();
        let existing: Vec<String> = names
            .iter()
            .filter(|n| folder.join(n).exists())
            .cloned()
            .collect();
        if existing.is_empty() {
            for j in jobs {
                self.start_job(j);
            }
        } else {
            self.pending_jobs = jobs;
            self.modal = Some(overwrite_modal(&existing));
        }
    }

    fn handle_explorer(
        &mut self,
        ctx: &egui::Context,
        pane: PaneId,
        actions: Vec<explorer::Action>,
    ) {
        let Some(fs) = self.sessions.files(pane) else {
            return;
        };
        for a in actions {
            match a {
                explorer::Action::Download(names) => self.download(pane, fs.clone(), names),
                explorer::Action::UploadFiles | explorer::Action::UploadFolder => {
                    let dir = self
                        .explorers
                        .get(&pane)
                        .map(|s| s.path.clone())
                        .unwrap_or_default();
                    let dlg = rfd::FileDialog::new().set_title(format!("Upload to {dir}"));
                    let picked = if matches!(a, explorer::Action::UploadFiles) {
                        dlg.pick_files().unwrap_or_default()
                    } else {
                        dlg.pick_folder().into_iter().collect()
                    };
                    self.upload(pane, fs.clone(), dir, picked);
                }
                explorer::Action::UploadPaths { dir, paths } => {
                    self.upload(pane, fs.clone(), dir, paths)
                }
                explorer::Action::Delete(names) => {
                    let any_dir = self.explorers.get(&pane).is_some_and(|s| {
                        s.entries
                            .iter()
                            .any(|e| e.is_dir && names.contains(&e.name))
                    });
                    self.modal = Some(delete_modal(pane, names, any_dir));
                }
                explorer::Action::CdHere(path) => {
                    let sftp = self
                        .explorers
                        .get(&pane)
                        .and_then(|s| s.info.as_ref())
                        .is_some_and(|i| i.label == facterm_core::files::FsLabel::Sftp);
                    let style = if sftp || !cfg!(windows) {
                        facterm_core::files::CdStyle::Posix
                    } else {
                        let shell = facterm_transports::shell::default_shell()
                            .program
                            .to_lowercase();
                        if shell.contains("cmd") {
                            facterm_core::files::CdStyle::Cmd
                        } else {
                            facterm_core::files::CdStyle::PowerShell
                        }
                    };
                    self.sessions.input(
                        pane,
                        facterm_core::files::cd_command(&path, style).into_bytes(),
                    );
                    self.grab_focus = Some(pane);
                }
                explorer::Action::CopyPath(p) => ctx.copy_text(p),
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
            PaneEvent::ToggleZoom(p) => {
                if let Some(tab) = self.active_tab_mut() {
                    tab.focused = p;
                }
                self.run(ctx, AppCommand::ToggleZoom);
            }
            PaneEvent::Connect(p) => self.connect(p),
            PaneEvent::Input(p, bytes) => self.type_input(p, bytes),
            PaneEvent::Pointer(p, bytes) => self.sessions.input(p, bytes),
            PaneEvent::ToggleMultiExclude(p) => {
                let mx = &mut self.ws_mut().multiexec;
                if !mx.excluded.remove(&p) {
                    mx.excluded.insert(p);
                }
            }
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
            // It rang in front of the user, unless the window is behind another.
            PaneEvent::Bell(p) => {
                if self.watched.entry(p).or_default().may_ring() {
                    ask_attention(ctx, ctx.input(|i| i.viewport().focused.unwrap_or(true)));
                }
            }
            PaneEvent::CopyText(text) => ctx.copy_text(text),
            PaneEvent::OpenLink(url) => {
                if let Err(e) = crate::remote::open_url(&url) {
                    self.note(e);
                }
            }
            PaneEvent::SendBreak(p) => self.sessions.send_break(p),
            PaneEvent::QuickScan(p) => self.quick_scan(p),
            PaneEvent::Analyze(p) => self.analyze(ctx, p),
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
        theme::set_tint(self.settings.tint);
        theme::set_accent(self.settings.accent);
        let want = theme::tokens(dark);
        if want != self.tokens {
            self.tokens = want;
            theme::apply(ctx, &self.tokens);
        }
        let palette = self.settings.terminal_palette(want.dark, want.surface);
        self.sessions.set_palette(palette);
        let anim = if self.settings.reduce_motion {
            0.0
        } else {
            theme::ANIMATION
        };
        if ctx.global_style().animation_time != anim {
            ctx.global_style_mut(|s| s.animation_time = anim);
        }
        let scale = self.settings.ui_scale.clamp(0.8, 1.5);
        if (ctx.zoom_factor() - scale).abs() > 0.001 {
            ctx.set_zoom_factor(scale);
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
            self.note(format!("Could not save the layout: {e:#}"));
        }
    }

    fn persist(&mut self, ctx: &egui::Context) {
        if self.settings_writable && self.settings != self.saved_settings {
            self.settings = self.settings.clone().normalized();
            match self.store.save(Settings::FILE, &self.settings) {
                Ok(()) => self.saved_settings = self.settings.clone(),
                Err(e) => {
                    // Tried again at the next change, not at every frame.
                    self.saved_settings = self.settings.clone();
                    self.note(format!("Could not save settings: {e:#}"));
                }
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
                let leaves = t.root.leaves();
                let unseen = |p: &PaneId| {
                    self.watched
                        .get(p)
                        .is_some_and(|w| self.sessions.output(*p) > w.output)
                };
                TabInfo {
                    title: self.tab_title(t),
                    type_label: profile.map(|p| p.type_label()).unwrap_or(""),
                    kind_icon: profile
                        .map(|p| crate::ui::icons::for_kind(&p.kind))
                        .unwrap_or(crate::ui::icons::TERMINAL),
                    status: self.sessions.status(t.focused),
                    extra: leaves.len().saturating_sub(1),
                    fresh: leaves.iter().any(unseen),
                    bell: leaves
                        .iter()
                        .any(|p| self.watched.get(p).is_some_and(|w| w.bell)),
                    color: t.color.or_else(|| profile.and_then(|p| p.color)),
                    multi: self.ws().multiexec.on
                        && crate::ui::panes::tab_has_multi_targets(t, &self.ws().multiexec),
                }
            })
            .collect()
    }

    /// A dialog, the palette or a floating window is open: Home must not
    /// act on the keys meant for it.
    /// RDP, VNC and web sessions open outside the terminal panes. Returns
    /// false for terminal sessions.
    fn open_remote(&mut self, p: &SessionProfile) -> bool {
        use facterm_core::profile::SessionKind;
        use facterm_core::secrets::Secret;
        match &p.kind {
            SessionKind::Web(w) => {
                if let Err(e) = crate::remote::open_url(&w.url) {
                    self.note(e);
                }
                true
            }
            SessionKind::Rdp(r) => {
                let pw = self.library.secret(&p.id, Secret::Password);
                match self.remote.launch_rdp(&p.name, r, pw.as_deref()) {
                    Ok(_) => {}
                    Err(e) => self.note(e),
                }
                true
            }
            SessionKind::Vnc(v) => {
                let pw = self.library.secret(&p.id, Secret::Password);
                match &v.ssh_tunnel {
                    None => self.remote.open_vnc(p, v, pw, None),
                    Some(tid) => match self.library.lib.get(tid).cloned() {
                        Some(tp) => {
                            let deps = ConnectDeps {
                                library: &self.library.lib,
                                secrets: self.library.secrets.as_ref(),
                                host_keys: self.known_hosts.clone(),
                                sims: &self.sims,
                                host_key_policy: self.settings.host_key_policy,
                            };
                            let link = self.headless.ensure(&tp, &deps);
                            if let crate::headless::Link::Failed(e) = link {
                                self.note(format!("SSH tunnel for “{}”: {e}", p.name));
                            } else {
                                self.pending_vnc.push((p.clone(), pw));
                            }
                        }
                        None => self.note(format!(
                            "“{}” goes through an SSH session that was deleted. Edit it.",
                            p.name
                        )),
                    },
                }
                true
            }
            _ => false,
        }
    }

    fn poll_remote(&mut self, ctx: &egui::Context) {
        use facterm_core::profile::SessionKind;
        let mut keep = Vec::new();
        for (p, pw) in std::mem::take(&mut self.pending_vnc) {
            let SessionKind::Vnc(v) = &p.kind else {
                continue;
            };
            let tid = v.ssh_tunnel.clone().unwrap_or_default();
            match self.headless.link(&tid) {
                Some(crate::headless::Link::Ready(c)) => self.remote.open_vnc(&p, v, pw, Some(c)),
                Some(crate::headless::Link::Failed(e)) => {
                    self.note(format!("SSH tunnel for “{}”: {e}", p.name))
                }
                Some(crate::headless::Link::Connecting) => keep.push((p, pw)),
                None => self.note(format!("SSH tunnel for “{}” was closed.", p.name)),
            }
        }
        if !keep.is_empty() {
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }
        self.pending_vnc = keep;
        for n in self.remote.poll_rdp() {
            self.note(n);
        }
        let t = self.tokens;
        for n in self.remote.show(ctx, &t) {
            self.note(n);
        }
    }

    /// Live SSH panes: (pane, profile).
    fn live_ssh_panes(&self) -> Vec<(PaneId, SessionProfile)> {
        let mut out = Vec::new();
        for w in &self.state.workspaces {
            for tab in &w.tabs {
                for p in tab.root.leaves() {
                    if let Some(prof) = tab.root.profile(p)
                        && prof.ssh().is_some()
                        && self.sessions.status(p) == PaneStatus::Connected
                    {
                        out.push((p, prof.clone()));
                    }
                }
            }
        }
        out
    }

    fn tunnel_groups(&self) -> Vec<crate::ui::tunnels::Group> {
        let mut groups = Vec::new();
        for (pane, prof) in self.live_ssh_panes() {
            if let Some(tn) = self.sessions.tunnels(pane) {
                groups.push(crate::ui::tunnels::Group {
                    key: format!("pane:{}/{}", pane.0, prof.id),
                    title: prof.name.clone(),
                    subtitle: "open tab".into(),
                    background: None,
                    link: None,
                    tunnels: Some(tn),
                });
            }
        }
        for (id, name) in self.headless.sessions() {
            let link = self.headless.link(&id);
            let tunnels = link.as_ref().and_then(|l| l.ready()).map(|c| c.tunnels());
            groups.push(crate::ui::tunnels::Group {
                key: format!("bg:{id}"),
                title: name,
                subtitle: "background".into(),
                background: Some(id),
                link,
                tunnels,
            });
        }
        groups
    }

    fn active_tunnels(&self) -> usize {
        self.tunnel_groups()
            .iter()
            .filter_map(|g| g.tunnels.as_ref())
            .flat_map(|t| t.0.rows())
            .filter(|r| r.state.is_active())
            .count()
    }

    fn export_backup(&mut self) {
        self.backup = Some(BackupDialog {
            restore: None,
            with_secrets: false,
            pass: String::new(),
            pass2: String::new(),
            error: None,
        });
    }

    fn restore_backup(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .set_title("Choose a facterm backup")
            .add_filter("facterm backup", &["fctbak"])
            .add_filter("All files", &["*"])
            .pick_file()
        else {
            return;
        };
        match std::fs::read(&path) {
            Ok(b) => {
                self.backup = Some(BackupDialog {
                    restore: Some((path.to_string_lossy().into_owned(), b)),
                    with_secrets: true,
                    pass: String::new(),
                    pass2: String::new(),
                    error: None,
                })
            }
            Err(e) => self.note(format!("{}: {e}", path.display())),
        }
    }

    fn backup_dialog(&mut self, ctx: &egui::Context) {
        use facterm_core::backup;
        let Some(d) = &mut self.backup else { return };
        let t = self.tokens;
        let mut close = false;
        let mut go = false;
        dialogs::sheet("backup-dialog", 20, &t).show(ctx, |ui| {
            use crate::ui::{kit, tool_parts as parts};
            ui.set_width(420.0);
            let restoring = d.restore.is_some();
            let (title, ok) = if restoring {
                ("Restore a backup", "Restore")
            } else {
                ("Export an encrypted backup", "Export…")
            };
            kit::title(ui, title);
            ui.add_space(8.0);
            if let Some((p, _)) = &d.restore {
                ui.add(egui::Label::new(parts::meta(p.as_str(), &t)).truncate());
            } else {
                kit::toggle_row(
                    ui,
                    &mut d.with_secrets,
                    "Include saved passwords and passphrases",
                    Some("They are encrypted with the backup passphrase."),
                    &t,
                );
            }
            ui.add_space(8.0);
            let mut secret = |ui: &mut egui::Ui, label: &str, text: &mut String| {
                parts::form_row(ui, label, |ui| {
                    let edit = egui::TextEdit::singleline(text).password(true);
                    let w = ui.available_width();
                    let r = parts::field(ui, edit, w, &t);
                    go |= r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                });
            };
            secret(ui, "Passphrase", &mut d.pass);
            if !restoring {
                secret(ui, "Repeat it", &mut d.pass2);
                parts::help(ui, "There is no way to recover a forgotten passphrase.", &t);
            }
            if let Some(e) = &d.error {
                parts::error(ui, e, &t);
            }
            ui.add_space(12.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                go |= kit::primary_button(ui, ok, &t).clicked();
                close = kit::secondary_button(ui, "Cancel", &t).clicked();
            });
        });
        if close {
            self.backup = None;
            return;
        }
        if !go {
            return;
        }
        let Some(d) = self.backup.take() else { return };
        if let Some((path, bytes)) = &d.restore {
            match backup::decrypt(bytes, &d.pass) {
                Err(e) => {
                    self.backup = Some(BackupDialog {
                        error: Some(e),
                        ..d
                    });
                }
                Ok(payload) => {
                    use facterm_core::import::framework::{
                        Candidate, SecretState, Selection, apply,
                    };
                    let mut cands: Vec<Candidate> = payload
                        .library
                        .profiles
                        .iter()
                        .map(|p| {
                            let mut c = Candidate::new(p.id.clone(), p.clone());
                            c.secrets = payload
                                .secrets
                                .iter()
                                .filter(|s| s.profile == p.id)
                                .filter_map(|s| {
                                    backup::secret_from_name(&s.which)
                                        .map(|w| (w, SecretState::Available(s.value.clone())))
                                })
                                .collect();
                            c
                        })
                        .collect();
                    for c in &mut cands {
                        c.profile.id.clear();
                    }
                    let sel = Selection {
                        keys: cands.iter().map(|c| c.key.clone()).collect(),
                        import_secrets: true,
                        ..Selection::default()
                    };
                    let out = apply("facterm backup", &cands, &[], &sel, &self.library.lib);
                    match self.library.apply_import(out) {
                        Ok(r) => {
                            self.note(format!(
                                "Backup restored from {path}: {} added, {} already present.",
                                r.added.len(),
                                r.skipped.len()
                            ));
                            self.import_ui.step = crate::ui::import::Step::Report(r.text());
                            self.open_tool(crate::shortcuts::Tool::Import);
                        }
                        Err(e) => self.note(e),
                    }
                }
            }
            return;
        }
        if let Err(e) = backup::check_passphrase(&d.pass) {
            self.backup = Some(BackupDialog {
                error: Some(e),
                ..d
            });
            return;
        }
        if d.pass != d.pass2 {
            self.backup = Some(BackupDialog {
                error: Some("The two passphrases differ.".into()),
                ..d
            });
            return;
        }
        let mut secrets = Vec::new();
        if d.with_secrets {
            use facterm_core::secrets::Secret;
            for p in &self.library.lib.profiles {
                for w in [Secret::Password, Secret::Passphrase, Secret::ProxyPassword] {
                    if let Some(v) = self.library.secret(&p.id, w) {
                        secrets.push(backup::SecretEntry {
                            profile: p.id.clone(),
                            which: backup::secret_name(w).into(),
                            value: v,
                        });
                    }
                }
            }
        }
        let payload = backup::Payload {
            created: facterm_core::known_hosts::now_rfc3339(),
            app_version: env!("CARGO_PKG_VERSION").into(),
            library: self.library.lib.clone(),
            secrets,
        };
        let Some(dest) = rfd::FileDialog::new()
            .set_title("Save the encrypted backup")
            .set_file_name("facterm-sessions.fctbak")
            .save_file()
        else {
            return;
        };
        match backup::encrypt(&payload, &d.pass)
            .and_then(|b| std::fs::write(&dest, b).map_err(|e| e.to_string()))
        {
            Ok(()) => {
                self.audit(
                    "export",
                    &format!(
                        "encrypted backup written, passwords included: {}",
                        d.with_secrets
                    ),
                );
                self.note(format!(
                    "{} session(s) exported to {} (encrypted{}).",
                    payload.library.profiles.len(),
                    dest.display(),
                    if d.with_secrets {
                        ", with passwords"
                    } else {
                        ""
                    }
                ));
            }
            Err(e) => self.note(format!("Export failed: {e}")),
        }
    }

    pub fn audit(&self, kind: &str, msg: &str) {
        let _ = self.audit.record(kind, msg);
    }

    /// Draws the lock screen when locked (sessions keep running). Returns
    /// true when nothing else must be drawn.
    fn lock_screen(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) -> bool {
        self.update_theme(ctx);
        if !self.locked
            && self.settings.lock_hash.is_some()
            && self.settings.lock_after_mins > 0
            && self.last_activity.elapsed()
                >= std::time::Duration::from_secs(u64::from(self.settings.lock_after_mins) * 60)
        {
            self.locked = true;
            self.audit("lock", "locked after inactivity");
        }
        if self.settings.lock_hash.is_some() && self.settings.lock_after_mins > 0 {
            ctx.request_repaint_after(std::time::Duration::from_secs(5));
        }
        if !self.locked {
            return false;
        }
        let Some(hash) = self.settings.lock_hash.clone() else {
            self.locked = false;
            return false;
        };
        let t = self.tokens;
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(t.window))
            .show(ui, |ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space(ui.available_height() * 0.3);
                    ui.label(
                        crate::ui::icons::rich(crate::ui::icons::LOCK, 40.0).color(t.text_dim),
                    );
                    crate::ui::kit::title(ui, "facterm is locked");
                    ui.label(
                        egui::RichText::new("Sessions and tunnels keep running.").color(t.text_dim),
                    );
                    ui.add_space(10.0);
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut self.unlock_input)
                            .password(true)
                            .hint_text("Password")
                            .desired_width(240.0),
                    );
                    r.request_focus();
                    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if let Some(e) = &self.unlock_error {
                        ui.colored_label(t.danger, e);
                    }
                    if crate::ui::kit::primary_button(ui, "Unlock", &t).clicked() || enter {
                        if facterm_core::security::verify_password(&self.unlock_input, &hash) {
                            self.locked = false;
                            self.unlock_error = None;
                            self.last_activity = std::time::Instant::now();
                            self.audit("lock", "unlocked");
                        } else {
                            self.unlock_error = Some("Wrong password.".into());
                            self.audit("lock", "failed unlock attempt");
                        }
                        self.unlock_input.clear();
                    }
                });
            });
        true
    }

    fn security_window(&mut self, ctx: &egui::Context, open: &mut bool) {
        use crate::ui::security::{self, Action};
        let audit = self.audit.tail(200);
        let view = security::View {
            store: self.library.secrets.kind(),
            policy: self.settings.host_key_policy,
            known_hosts: self.known_hosts.hosts.lock().entries.len(),
            agent_on: self.settings.agent.enabled,
            osc52: self.settings.osc52_clipboard,
            locked_by_password: self.settings.lock_hash.is_some(),
            audit: &audit,
            audit_path: self.audit.path(),
        };
        let actions = security::show(
            ctx,
            open,
            &mut self.security_ui,
            &mut self.settings.lock_after_mins,
            &view,
            &self.tokens,
        );
        for a in actions {
            match a {
                Action::SetLock(hash) => {
                    self.audit(
                        "lock",
                        if hash.is_some() {
                            "lock password set"
                        } else {
                            "lock password removed"
                        },
                    );
                    self.settings.lock_hash = hash;
                }
                Action::LockNow => {
                    self.locked = true;
                    self.audit("lock", "locked by hand");
                }
                Action::OpenAuditFolder => {
                    if let Some(d) = self.audit.path().parent() {
                        open_in_file_manager(d);
                    }
                }
            }
        }
    }

    fn open_tool(&mut self, tool: crate::shortcuts::Tool) {
        if !self.tools_open.contains(&tool) {
            self.tools_open.push(tool);
        }
        if tool == crate::shortcuts::Tool::Import
            && matches!(self.import_ui.step, crate::ui::import::Step::Report(_))
        {
            self.import_ui = Default::default();
        }
    }

    fn import_window(&mut self, ctx: &egui::Context, open: &mut bool) {
        use crate::ui::import::{self as imp, PickHow};
        let importers = facterm_core::import::all_importers();
        let lib = self.library.lib.clone();
        let t = self.tokens;
        let act = imp::show(ctx, open, &mut self.import_ui, &importers, &t, |i, how| {
            let pick_file = |title: &str, exts: &[&str]| {
                let mut d = rfd::FileDialog::new().set_title(title);
                let exts: Vec<&str> = exts.iter().copied().filter(|e| !e.is_empty()).collect();
                if !exts.is_empty() {
                    d = d.add_filter("Sessions", &exts);
                }
                d.add_filter("All files", &["*"]).pick_file()
            };
            match how {
                PickHow::Detect => {
                    let path = pick_file("Choose a sessions file", &[])?;
                    Some(imp::read_file(&path).and_then(|f| {
                        let found = importers
                            .iter()
                            .enumerate()
                            .map(|(n, im)| (im.detect(&f), n))
                            .filter(|(c, _)| *c > facterm_core::import::Confidence::No)
                            .max_by_key(|(c, _)| *c)
                            .map(|(_, n)| n)
                            .ok_or_else(|| {
                                format!("{} is not a format facterm recognises.", f.file_name())
                            })?;
                        Ok(imp::preview_step(
                            &importers,
                            found,
                            f.path.clone(),
                            &[f],
                            &lib,
                        ))
                    }))
                }
                PickHow::File => {
                    let im = &importers[i];
                    let path = pick_file(&format!("Choose a {} file", im.name()), im.extensions())?;
                    Some(
                        imp::read_file(&path)
                            .map(|f| imp::preview_step(&importers, i, f.path.clone(), &[f], &lib)),
                    )
                }
                PickHow::Folder => {
                    let dir = rfd::FileDialog::new()
                        .set_title("Choose the Remmina profile folder")
                        .pick_folder()?;
                    Some(imp::read_remmina_dir(&dir).map(|files| {
                        imp::preview_step(
                            &importers,
                            i,
                            dir.to_string_lossy().into_owned(),
                            &files,
                            &lib,
                        )
                    }))
                }
                PickHow::Default => {
                    let path = directories::BaseDirs::new()?
                        .home_dir()
                        .join(".ssh")
                        .join("config");
                    Some(
                        facterm_core::import::openssh::load_with_includes(&path)
                            .map_err(|e| format!("{}: {e}", path.display()))
                            .map(|files| {
                                imp::preview_step(
                                    &importers,
                                    i,
                                    path.to_string_lossy().into_owned(),
                                    &files,
                                    &lib,
                                )
                            }),
                    )
                }
            }
        });
        if let Some(imp::Action::Import {
            importer,
            parsed,
            sel,
        }) = act
        {
            let im = &importers[importer];
            let out = im.import(&parsed, &sel, &self.library.lib);
            match self.library.apply_import(out) {
                Ok(report) => {
                    let n = report.added.len() + report.replaced.len();
                    self.import_ui.step = imp::Step::Report(report.text());
                    self.note(format!("{}: {n} session(s) imported.", im.name()));
                    self.audit(
                        "import",
                        &format!(
                            "{}: {n} session(s), {} secret(s) stored",
                            im.name(),
                            report.secrets_stored
                        ),
                    );
                }
                Err(e) => self.import_ui.error = Some(e),
            }
        }
    }

    /// Background links for these profiles (connecting when needed).
    fn links_for(&mut self, ids: &[String]) -> HashMap<String, crate::headless::Link> {
        let mut out = HashMap::new();
        for id in ids {
            let Some(p) = self.library.lib.get(id).cloned() else {
                continue;
            };
            let deps = ConnectDeps {
                library: &self.library.lib,
                secrets: self.library.secrets.as_ref(),
                host_keys: self.known_hosts.clone(),
                sims: &self.sims,
                host_key_policy: self.settings.host_key_policy,
            };
            out.insert(id.clone(), self.headless.ensure(&p, &deps));
        }
        out
    }

    fn tick_monitoring(&mut self, ctx: &egui::Context) {
        if self.monitor_ui.servers.is_empty() {
            return;
        }
        let ids: Vec<String> = self
            .monitor_ui
            .servers
            .iter()
            .map(|s| s.profile_id.clone())
            .collect();
        let links = self.links_for(&ids);
        let rt = self.headless.runtime();
        for n in self.monitor_ui.tick(&rt, |id| links.get(id).cloned()) {
            self.note(format!("Monitoring: {n}"));
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(500));
    }

    fn ssh_profiles(&self) -> Vec<SessionProfile> {
        let mut v: Vec<SessionProfile> = self
            .library
            .lib
            .profiles
            .iter()
            .filter(|p| p.ssh().is_some())
            .cloned()
            .collect();
        v.sort_by(|a, b| facterm_core::library::natural_cmp(&a.name, &b.name));
        v
    }

    fn tick_automation(&mut self, ctx: &egui::Context) {
        let ids = self.automation_ui.target_ids();
        let links = self.links_for(&ids);
        let rt = self.headless.runtime();
        let before = self.automation_ui.history.runs.len();
        self.automation_ui.tick(&rt, &links);
        if self.automation_ui.history.runs.len() != before
            && let Some(r) = self.automation_ui.history.runs.last()
        {
            let (ok, fail) = r.summary();
            let msg = format!(
                "snippet “{}” ({:?}) on {} session(s): {ok} ok, {fail} failed",
                r.snippet_name,
                r.risk,
                r.results.len()
            );
            self.audit("automation", &msg);
        }
        if self.automation_ui.dirty {
            self.automation_ui.dirty = false;
            use facterm_core::snippets::{RunHistory, SnippetLibrary};
            if let Err(e) = self
                .store
                .save(SnippetLibrary::FILE, &self.automation_ui.lib)
                .and_then(|_| {
                    self.store
                        .save(RunHistory::FILE, &self.automation_ui.history)
                })
            {
                self.note(format!("Snippets could not be saved: {e}"));
            }
        }
        // Only while a run is going: an idle window must not keep drawing.
        if !ids.is_empty() {
            ctx.request_repaint_after(std::time::Duration::from_millis(300));
        }
    }

    fn tick_backups(&mut self, ctx: &egui::Context) {
        let ids = self.backups_ui.wanted_sessions();
        let links = self.links_for(&ids);
        let rt = self.headless.runtime();
        for n in self.backups_ui.tick(&rt, &links) {
            self.note(n);
        }
        if self.backups_ui.dirty {
            self.backups_ui.dirty = false;
            if let Err(e) = self.store.save(
                facterm_core::confbackup::BackupConfig::FILE,
                &self.backups_ui.cfg,
            ) {
                self.note(format!("Backup settings could not be saved: {e}"));
            }
        }
        if self.backups_ui.busy() {
            ctx.request_repaint_after(std::time::Duration::from_millis(300));
        }
    }

    fn tool_windows(&mut self, ctx: &egui::Context) {
        self.tick_monitoring(ctx);
        self.tick_backups(ctx);
        self.tick_automation(ctx);
        use crate::shortcuts::Tool;
        let t = self.tokens;
        for tool in self.tools_open.clone() {
            let mut open = true;
            match tool {
                Tool::Tunnels => {
                    let groups = self.tunnel_groups();
                    let lib = self.library.lib.clone();
                    let ssh: Vec<&SessionProfile> = {
                        let mut v: Vec<&SessionProfile> =
                            lib.profiles.iter().filter(|p| p.ssh().is_some()).collect();
                        v.sort_by(|a, b| facterm_core::library::natural_cmp(&a.name, &b.name));
                        v
                    };
                    let acts = crate::ui::tunnels::show(
                        ctx,
                        &mut open,
                        &mut self.tunnels_ui,
                        &groups,
                        &ssh,
                        &t,
                    );
                    for a in acts {
                        match a {
                            crate::ui::tunnels::Action::Connect(id) => {
                                self.audit(
                                    "tunnel",
                                    &format!("background tunnels started for session {id}"),
                                );
                                if let Some(p) = lib.get(&id).cloned() {
                                    let deps = ConnectDeps {
                                        library: &self.library.lib,
                                        secrets: self.library.secrets.as_ref(),
                                        host_keys: self.known_hosts.clone(),
                                        sims: &self.sims,
                                        host_key_policy: self.settings.host_key_policy,
                                    };
                                    self.headless.connect(&p, &deps);
                                }
                            }
                            crate::ui::tunnels::Action::Disconnect(id) => {
                                self.headless.disconnect(&id)
                            }
                            crate::ui::tunnels::Action::SaveToProfile(id, fws) => {
                                if let Some(mut p) = self.library.lib.get(&id).cloned()
                                    && let facterm_core::profile::SessionKind::Ssh(s) = &mut p.kind
                                {
                                    s.forwards = fws;
                                    self.library.lib.upsert(p);
                                    match self.library.save() {
                                        Ok(()) => self
                                            .info("The forwards were saved in the session.".into()),
                                        Err(e) => self.note(e),
                                    }
                                }
                            }
                        }
                    }
                    ctx.request_repaint_after(std::time::Duration::from_millis(500));
                }
                Tool::Import => self.import_window(ctx, &mut open),
                Tool::Monitoring => {
                    let ssh = self.ssh_profiles();
                    let refs: Vec<&SessionProfile> = ssh.iter().collect();
                    crate::ui::monitoring::show(ctx, &mut open, &mut self.monitor_ui, &refs, &t)
                }
                Tool::Automation => {
                    let ssh = self.ssh_profiles();
                    let refs: Vec<&SessionProfile> = ssh.iter().collect();
                    crate::ui::automation::show(ctx, &mut open, &mut self.automation_ui, &refs, &t)
                }
                Tool::Backups => {
                    let ssh = self.ssh_profiles();
                    let refs: Vec<&SessionProfile> = ssh.iter().collect();
                    crate::ui::backups::show(ctx, &mut open, &mut self.backups_ui, &refs, &t)
                }
                Tool::Security => self.security_window(ctx, &mut open),
                Tool::NetTools => {
                    let rt = self.headless.runtime();
                    crate::ui::nettools::show(ctx, &mut open, &mut self.nettools_ui, &rt, &t)
                }
            }
            if !open {
                self.tools_open.retain(|x| *x != tool);
            }
        }
    }

    /// A password or code asked by a background connection.
    fn question_dialog(&mut self, ctx: &egui::Context) {
        if self.question.is_none() {
            self.question = self.headless.take_question().map(|q| (q, String::new()));
        }
        let Some((q, answer)) = &mut self.question else {
            return;
        };
        let t = self.tokens;
        let mut done: Option<Option<String>> = None;
        dialogs::sheet("headless-question", 20, &t).show(ctx, |ui| {
            use crate::ui::{kit, tool_parts as parts};
            ui.set_width(380.0);
            kit::title(ui, &q.session);
            ui.add_space(8.0);
            ui.label(q.req.text.trim());
            let edit = egui::TextEdit::singleline(answer).password(!q.req.echo);
            let w = ui.available_width();
            let r = parts::field(ui, edit, w, &t);
            r.request_focus();
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            ui.add_space(12.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if kit::primary_button(ui, "Continue", &t).clicked() || enter {
                    done = Some(Some(std::mem::take(answer)));
                }
                if kit::secondary_button(ui, "Cancel", &t).clicked() {
                    done = Some(None);
                }
            });
        });
        if let Some(a) = done
            && let Some((q, _)) = self.question.take()
        {
            let _ = q.req.reply.send(a);
        }
    }

    /// The file list lies beside the terminals.
    fn explorer_shown(&self) -> bool {
        !self.home && self.overview.is_none() && self.active_tab().is_some_and(|t| t.explorer)
    }

    /// A command from the keyboard.
    fn shortcut(&mut self, ctx: &egui::Context, cmd: AppCommand) {
        // A question is about what lies behind it, which must not change
        // before the answer.
        if self.asking() {
            return;
        }
        if self.palette.take().is_some() && cmd == AppCommand::OpenPalette {
            return;
        }
        let closes = matches!(
            cmd,
            AppCommand::OpenSettings | AppCommand::ClosePane | AppCommand::CloseTab
        );
        if self.settings_open && closes {
            self.settings_open = false;
            return;
        }
        self.run(ctx, cmd);
    }

    /// A dialog waits for an answer.
    fn asking(&self) -> bool {
        self.modal.is_some()
            || self.dialog.is_some()
            || self.serial_pick.is_some()
            || self.question.is_some()
            || self.backup.is_some()
            || self.ai.settings.is_some()
            || self.ai.confirm_run.is_some()
    }

    fn overlay_open(&self) -> bool {
        self.asking()
            || self.palette.is_some()
            || self.settings_open
            || self.tftp_open
            || self.notes.open
            || !self.tools_open.is_empty()
            || self.import_report.is_some()
            || self
                .agent
                .as_ref()
                .is_some_and(|a| a.queue_open || a.activity_open)
    }

    fn overview_screen(&mut self, ui: &mut egui::Ui) {
        let Some(mut st) = self.overview.take() else {
            return;
        };
        let t = self.tokens;
        let action = overview::show(
            ui,
            &mut st,
            &overview::View {
                workspaces: &self.state.workspaces,
                active_ws: self.state.active,
                sessions: &self.sessions,
                title: &|w, i| self.tab_title(&self.state.workspaces[w].tabs[i]),
                t: &t,
                ground: self.settings.terminal_palette(t.dark, t.surface).bg,
            },
        );
        self.overview = Some(st);
        match action {
            Some(overview::Action::Close) => {
                self.overview = None;
                self.grab_focus = self.focused_pane();
            }
            Some(overview::Action::Select { ws, tab, pane }) => self.show_tab(ws, tab, pane),
            Some(overview::Action::CloseTab { ws, tab }) => {
                let (active, home) = (self.state.active, self.home);
                self.state.switch(ws);
                self.remove_tab(tab);
                if ws != active {
                    self.state.switch(active);
                    self.home = home;
                    self.grab_focus = self.focused_pane();
                }
            }
            Some(overview::Action::NewTab { ws }) => {
                self.state.switch(ws);
                self.new_local_tab();
            }
            None => {}
        }
    }

    fn home_screen(&mut self, ui: &mut egui::Ui) {
        use crate::ui::home::{self, Action as H};
        let t = self.tokens;
        let statuses = self.profile_statuses();
        let view = home::default_view(self.settings.home_view, self.library.lib.profiles.len());
        let open = crate::ui::sidebar::open_count(self.all_pane_statuses());
        let args = home::HomeArgs {
            lib: &self.library.lib,
            statuses: &statuses,
            view,
            active: None,
            open_panes: open,
            t: &t,
            blocked: self.overlay_open(),
            recents: &self.settings.recents,
        };
        let actions = home::show(
            ui,
            &mut self.home_ui,
            &mut self.sidebar_ui,
            &args,
            &mut self.settings.expanded,
        );
        let mut session = Vec::new();
        for a in actions {
            match a {
                H::Session(a) => session.push(a),
                H::Quick(q) => self.quick_connect(q),
                H::NewKind(crate::ui::session_dialog::FormKind::Local) => self.new_local_tab(),
                H::NewKind(kind) => {
                    let mut form = Form::new(&self.home_ui.folder);
                    form.kind = kind;
                    self.dialog = Some(form);
                }
                H::Import => self.open_tool(crate::shortcuts::Tool::Import),
                H::Tool(tool) => self.open_tool(tool),
                H::SetView(v) => self.settings.home_view = Some(v),
            }
        }
        if !session.is_empty() {
            self.handle_sidebar(session);
        }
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
                    .inner_margin(egui::Margin::symmetric(10, 5))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            ui.label(
                                crate::ui::icons::rich(crate::ui::icons::SEARCH, 14.0)
                                    .color(crate::ui::kit::tokens(ui).text_dim),
                            );
                            let edit = ui.add(
                                egui::TextEdit::singleline(&mut f.query)
                                    .hint_text("Find")
                                    .frame(egui::Frame::NONE)
                                    .desired_width(168.0),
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
                            if crate::ui::kit::icon_button_sized(
                                ui,
                                crate::ui::icons::CARET_UP,
                                "Previous match",
                                false,
                                true,
                                22.0,
                                &crate::ui::kit::tokens(ui),
                            )
                            .clicked()
                            {
                                step = Some(true);
                            }
                            if crate::ui::kit::icon_button_sized(
                                ui,
                                crate::ui::icons::CARET_DOWN,
                                "Next match",
                                false,
                                true,
                                22.0,
                                &crate::ui::kit::tokens(ui),
                            )
                            .clicked()
                            {
                                step = Some(false);
                            }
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
        if !raw.events.is_empty() {
            self.last_activity = std::time::Instant::now();
        }
        if self.locked {
            return;
        }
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
        if self.lock_screen(ui, &ctx) {
            return;
        }
        self.smoke.tick(&ctx);
        for cmd in take_commands(&ctx, self.os) {
            self.shortcut(&ctx, cmd);
        }
        // The terminal behind the notifications still has the keyboard: the
        // Escape that closes them must not reach its program.
        if self.notes.open
            && self.modal.is_none()
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            self.notes.open = false;
        }
        self.update_theme(&ctx);
        let t = self.tokens;
        // One ground under the whole window; panels add nothing to it. Their
        // edges show only while they are dragged, in the accent.
        ui.painter()
            .rect_filled(ui.max_rect(), egui::CornerRadius::ZERO, t.window);
        let edge = egui::Stroke::new(2.0, t.ring());
        ui.visuals_mut().widgets.hovered.fg_stroke = edge;
        ui.visuals_mut().widgets.active.fg_stroke = edge;

        let explorer_on = self.active_tab().is_some_and(|tab| tab.explorer);
        let explorer_ok = explorer_on
            || self
                .focused_pane()
                .is_some_and(|p| self.sessions.files(p).is_some());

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
            transfers: self
                .transfer_rows
                .iter()
                .filter(|(_, r)| r.outcome.is_none() && !r.cancelled)
                .count(),
            size: focused
                .and_then(|p| self.sizes.get(&p))
                .map(|s| (s.cols, s.rows)),
            font: self.settings.font_size,
            tabs: self.ws().tabs.len(),
            tftp_port: self.tftp.as_ref().map(|h| h.local_addr().port()),
            agents: self
                .agent
                .as_ref()
                .filter(|a| a.running())
                .map(|a| a.core.approvals.pending().len()),
            multiexec: {
                let sessions = &self.sessions;
                let w = self.ws();
                w.multiexec.on.then(|| {
                    w.tabs
                        .iter()
                        .flat_map(|t| t.root.leaves())
                        .filter(|p| {
                            !w.multiexec.excluded.contains(p)
                                && matches!(sessions.status(*p), PaneStatus::Connected)
                        })
                        .count()
                })
            },
        };
        let status_action = egui::Panel::bottom("statusbar")
            .exact_size(statusbar::HEIGHT)
            .show_separator_line(false)
            .frame(egui::Frame::new())
            .show(ui, |ui| statusbar::show(ui, &status_info, &t))
            .inner;
        match status_action {
            Some(statusbar::StatusAction::AgentQueue) => {
                if let Some(a) = &mut self.agent {
                    a.queue_open = true;
                }
            }
            Some(statusbar::StatusAction::AgentActivity) => {
                if let Some(a) = &mut self.agent {
                    a.activity_open = true;
                }
            }
            Some(statusbar::StatusAction::DisconnectAgents) => {
                self.settings.agent.enabled = false;
                if let Some(a) = &mut self.agent {
                    a.stop();
                }
                self.info("Agents were disconnected. Turn the connector back on in Settings → Agent connector.".into());
            }
            Some(statusbar::StatusAction::Command(cmd)) => self.run(&ctx, cmd),
            None => {}
        }

        let infos = self.tab_infos();
        let active = self.ws().active_tab;
        let ws_names: Vec<String> = self
            .state
            .workspaces
            .iter()
            .map(|w| w.name.clone())
            .collect();
        let active_ws = self.state.active;
        let strip_h = crate::ui::chrome::strip_height(self.os);
        let fullscreen = crate::ui::chrome::fullscreen(&ctx);
        let in_tab = !self.home && self.overview.is_none() && self.active_tab().is_some();
        let term_state = in_tab.then(|| tabbar::TermState {
            multiexec_on: self.ws().multiexec.on,
            highlight_on: self.settings.highlight,
            find_on: self.find.is_some(),
        });
        egui::Panel::top("tabbar")
            .exact_size(strip_h)
            .show_separator_line(false)
            .frame(egui::Frame::new())
            .show(ui, |ui| {
                let agent_view = (self.ws().agent_access, self.ws().agent_raw);
                let pending: Vec<usize> = self
                    .state
                    .workspaces
                    .iter()
                    .map(|w| {
                        self.agent.as_ref().map_or(0, |a| a.core.approvals.pending().iter().filter(|p| p.workspace == w.id).count())
                    })
                    .collect();
                let inset = (crate::ui::chrome::title_inset(self.os, fullscreen) - ui.max_rect().left()).max(0.0);
                let view = tabbar::StripView {
                    tabs: &infos,
                    active,
                    home: self.home,
                    workspaces: &ws_names,
                    active_ws,
                    agent: agent_view,
                    pending: &pending,
                    term: term_state,
                    inset,
                    sidebar: (!self.home).then_some(self.settings.sidebar && self.sidebar_fits),
                    overview: self.overview.is_some(),
                    inbox: self.notes.open,
                    unread: self.notes.unread(),
                };
                match tabbar::show(ui, &view, &t, self.os) {
                    Some(TabBarAction::SwitchWorkspace(i)) => {
                        self.run(&ctx, AppCommand::GotoWorkspace(i))
                    }
                    Some(TabBarAction::NewWorkspace) => {
                        self.modal = Some(Modal::prompt(
                            "New workspace",
                            "Name",
                            "",
                            Pending::NewWorkspace,
                        ));
                    }
                    Some(TabBarAction::AgentAccess(level)) => {
                        let ws = self.ws_mut();
                        ws.agent_access = level;
                        let id = ws.id;
                        if let Some(a) = &mut self.agent {
                            a.core.level_changed(id, level, crate::agent::now_ms());
                        }
                        if level != facterm_core::workspace::AgentAccess::Off && !self.settings.agent.enabled {
                            self.note("This workspace is shared, but the agent connector is off. Turn it on in Settings → Agent connector.".into());
                        }
                    }
                    Some(TabBarAction::ToggleAgentRaw) => {
                        let ws = self.ws_mut();
                        ws.agent_raw = !ws.agent_raw;
                    }
                    Some(TabBarAction::RenameWorkspace) => {
                        let i = self.state.active;
                        let name = self.state.workspaces[i].name.clone();
                        self.modal = Some(Modal::prompt(
                            "Rename workspace",
                            "Name",
                            &name,
                            Pending::RenameWorkspace(i),
                        ));
                    }
                    Some(TabBarAction::CloseWorkspace) => {
                        self.ask_close_workspace(self.state.active)
                    }
                    Some(TabBarAction::Duplicate(i)) => self.duplicate_tab(i),
                    Some(TabBarAction::Reconnect(i)) => {
                        if let Some(p) = self.ws().tabs.get(i).map(|t| t.focused) {
                            self.connect(p);
                        }
                    }
                    Some(TabBarAction::Rename(i)) => self.ask_rename_tab(i),
                    Some(TabBarAction::Color(i, color)) => {
                        if let Some(tab) = self.ws_mut().tabs.get_mut(i) {
                            tab.color = color;
                        }
                    }
                    Some(TabBarAction::DropPane(pane)) => self.pane_to_tab(pane),
                    Some(TabBarAction::Overview) => self.run(&ctx, AppCommand::ToggleOverview),
                    Some(TabBarAction::Inbox) => self.run(&ctx, AppCommand::ToggleInbox),
                    Some(TabBarAction::CloseOthers(i)) => self.close_tabs_cmd(TabClose::Others(i)),
                    Some(TabBarAction::CloseRight(i)) => self.close_tabs_cmd(TabClose::ToRight(i)),
                    Some(TabBarAction::Move { from, to }) => {
                        move_tab(self.ws_mut(), from, to);
                    }
                    Some(TabBarAction::Select(i)) => self.show_tab(self.state.active, i, None),
                    Some(TabBarAction::Close(i)) => self.remove_tab(i),
                    Some(TabBarAction::New) => self.new_local_tab(),
                    Some(TabBarAction::Home) => self.run(&ctx, AppCommand::ShowHome),
                    Some(TabBarAction::ToggleSidebar) => {
                        self.run(&ctx, AppCommand::ToggleSidebar)
                    }
                    Some(TabBarAction::NewKind(crate::ui::session_dialog::FormKind::Local)) => {
                        self.new_local_tab()
                    }
                    Some(TabBarAction::NewKind(kind)) => {
                        let mut form = Form::new("");
                        form.kind = kind;
                        self.dialog = Some(form);
                    }
                    Some(TabBarAction::Terminal(a)) => {
                        use tabbar::TermAction as TA;
                        let cmd = match a {
                            TA::SplitRight => AppCommand::SplitRight,
                            TA::SplitDown => AppCommand::SplitDown,
                            TA::MultiExec => AppCommand::ToggleMultiExec,
                            TA::Highlight => AppCommand::ToggleHighlight,
                            TA::Find => AppCommand::Find,
                        };
                        self.run(&ctx, cmd);
                    }
                    Some(TabBarAction::DropSession(id)) => self.open_profile(&id),
                    None => {}
                }
            });

        // Icon rail, under the full-width strip so the title row has no seam.
        let rail_view = crate::ui::rail::View {
            home: self.home,
            files_on: explorer_on,
            files_ok: explorer_ok,
            tftp_running: self.tftp.is_some(),
            tftp_open: self.tftp_open,
            ai_on: self.ai.open,
            settings_open: self.settings_open,
            tools_open: self.tools_open.clone(),
            tools: crate::tools::RAIL.to_vec(),
            tunnels_active: self.active_tunnels(),
            agent: self
                .agent
                .as_ref()
                .filter(|a| a.running())
                .map(|a| a.core.approvals.pending().len()),
        };
        let rail_item = egui::Panel::left("rail")
            .exact_size(crate::ui::rail::WIDTH)
            .resizable(false)
            .show_separator_line(false)
            .frame(egui::Frame::new())
            .show(ui, |ui| crate::ui::rail::show(ui, &rail_view, &t, self.os))
            .inner;
        match rail_item {
            Some(crate::ui::rail::Item::Agent) => {
                if let Some(a) = &mut self.agent {
                    a.activity_open = true;
                }
            }
            Some(crate::ui::rail::Item::Settings) if self.settings_open => {
                self.settings_open = false;
            }
            Some(it) => {
                if let Some(cmd) = crate::ui::rail::item_command(it) {
                    self.run(&ctx, cmd);
                }
            }
            None => {}
        }

        // Sessions sidebar (Home already lists the hosts).
        let panes_shown = !self.home && self.overview.is_none();
        let explorer_w = if self.explorer_shown() {
            self.settings.explorer_w
        } else {
            0.0
        };
        let ai_w = if self.ai.open {
            crate::ui::ai_panel::WIDTH.1
        } else {
            0.0
        };
        // In a narrow window the terminals come first, then the panels opened
        // for them; the hosts are one shortcut away.
        let sidebar_room = ui.available_width() - explorer_w - ai_w - MIN_TERMINALS;
        self.sidebar_fits = !panes_shown || sidebar_room >= self.settings.sidebar_w;
        if self.settings.sidebar && panes_shown && self.sidebar_fits {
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
                .size_range(room_for(
                    ui.available_width() - explorer_w - ai_w,
                    crate::settings::SIDEBAR_W,
                ))
                .show_separator_line(false)
                .frame(egui::Frame::new())
                .show(ui, |ui| {
                    ui.reset_style();
                    let view = SidebarView {
                        lib: &self.library.lib,
                        statuses: &statuses,
                        active: active.as_deref(),
                        open_panes: open,
                        t: &t,
                        embedded: false,
                    };
                    actions = self.sidebar_ui.show(ui, &view, &mut self.settings.expanded);
                });
            let w = resp.response.rect.width().round();
            if (w - self.settings.sidebar_w).abs() >= 1.0 {
                self.settings.sidebar_w = w;
            }
            self.handle_sidebar(actions);
        }

        self.poll_transfers();
        self.refresh_highlighter();
        for n in self.sessions.take_notices() {
            self.note(n);
        }
        self.ai_frame(ui, &ctx);
        self.agent_frame(&ctx);
        self.import_report_window(&ctx);
        let mut frame_out = None;
        let mut explorer_actions: Option<(PaneId, Vec<explorer::Action>)> = None;
        let mut central = egui::Rect::NOTHING;
        egui::CentralPanel::default()
            .frame(egui::Frame::new().inner_margin(egui::Margin {
                left: 2,
                right: 8,
                top: 2,
                bottom: 0,
            }))
            .show(ui, |ui| {
                central = ui.max_rect();
                ui.reset_style();
                if self.overview.is_some() {
                    self.overview_screen(ui);
                    return;
                }
                if self.home || self.active_tab().is_none() {
                    let radius = egui::CornerRadius::same(theme::RADIUS_M);
                    ui.painter().rect_filled(central, radius, t.surface);
                    self.home_screen(ui);
                    crate::ui::kit::round_corners(ui.painter(), central, radius, t.window);
                    crate::ui::kit::hairline(ui.painter(), central, radius, t.border);
                    return;
                }
                let grab = self.grab_focus.take();
                let find = self
                    .find
                    .as_ref()
                    .map(|f| (f.pane, f.matches.clone(), f.active));
                let ws_i = self.state.active;
                let ti = self.state.workspaces[ws_i].active_tab;
                let (explorer_on, focused_pane) = {
                    let tab = &self.state.workspaces[ws_i].tabs[ti];
                    (tab.explorer, tab.focused)
                };
                if explorer_on {
                    let resp = egui::Panel::left("explorer")
                        .resizable(true)
                        .default_size(self.settings.explorer_w)
                        .size_range(room_for(ui.available_width(), crate::settings::EXPLORER_W))
                        .show_separator_line(false)
                        .frame(egui::Frame::new().inner_margin(egui::Margin {
                            left: 4,
                            right: 8,
                            top: 0,
                            bottom: 2,
                        }))
                        .show(ui, |ui| match self.sessions.files(focused_pane) {
                            Some(fs) => {
                                let rt = self.sessions.runtime();
                                let ctx = ctx.clone();
                                let c = explorer::Ctx {
                                    fs: &fs,
                                    rt: &rt,
                                    egui: &ctx,
                                };
                                let st = self.explorers.entry(focused_pane).or_default();
                                st.attach(&c);
                                let rows: Vec<TransferRow> = self
                                    .transfer_rows
                                    .iter()
                                    .filter(|(p, _)| *p == focused_pane)
                                    .map(|(_, r)| TransferRow {
                                        id: r.id,
                                        name: r.name.clone(),
                                        up: r.up,
                                        transferred: r.transferred,
                                        total: r.total,
                                        outcome: r.outcome.clone(),
                                        cancelled: r.cancelled,
                                    })
                                    .collect();
                                let (acts, cmds) = explorer::show(ui, st, &c, &rows, &t);
                                for cmd in cmds {
                                    match cmd {
                                        explorer::TransferCmd::Cancel(id) => {
                                            self.transfers.cancel(id)
                                        }
                                        explorer::TransferCmd::ClearFinished => {
                                            self.transfer_rows.retain(|(p, r)| {
                                                *p != focused_pane
                                                    || (r.outcome.is_none() && !r.cancelled)
                                            })
                                        }
                                    }
                                }
                                explorer_actions = Some((focused_pane, acts));
                            }
                            None => {
                                ui.add_space(12.0);
                                let msg = match self.sessions.status(focused_pane) {
                                    PaneStatus::Connecting => "Connecting…",
                                    PaneStatus::Connected => "This session has no file view.",
                                    _ => "Connect to browse files.",
                                };
                                ui.label(egui::RichText::new(msg).color(t.text_dim));
                            }
                        });
                    let w = resp.response.rect.width().round();
                    // Only what the user drags is kept, not what a narrow
                    // window leaves.
                    let held = ui.input(|i| i.pointer.any_down());
                    if held && (w - self.settings.explorer_w).abs() >= 1.0 {
                        self.settings.explorer_w = w;
                    }
                }
                let mx = Some(self.state.workspaces[ws_i].multiexec.clone()).filter(|m| m.on);
                let list_owns_keys = self.sidebar_ui.has_focus()
                    || self.explorers.get(&focused_pane).is_some_and(|e| e.focused);
                let palette = self.settings.terminal_palette(t.dark, t.surface);
                let opts = PaneOpts {
                    font_size: self.settings.font_size,
                    grab_focus: grab,
                    find: find.as_ref().map(|(p, m, a)| (*p, m.as_slice(), *a)),
                    terminal_autofocus: !list_owns_keys,
                    multiexec: mx.as_ref(),
                    highlighter: if self.settings.highlight {
                        self.highlighter.as_ref().map(|(h, _)| h)
                    } else {
                        None
                    },
                    palette,
                    // A scheme's own ground is kept as its authors made it.
                    inactive_bg: (palette.bg == t.surface).then_some(t.rail),
                    dim_inactive: self.settings.dim_inactive,
                    cursor: self.settings.cursor,
                    copy_on_select: self.settings.copy_on_select,
                };
                let tab = &mut self.state.workspaces[ws_i].tabs[ti];
                frame_out = Some(panes::show(ui, tab, &self.sessions, &opts, &t));
            });

        let visible = frame_out
            .as_ref()
            .map_or_else(Vec::new, |out| out.rects.iter().map(|(p, _)| *p).collect());
        self.watch_panes(&ctx, visible);
        if let Some(out) = &frame_out {
            self.session_drop(&ctx, &out.cards);
            self.pane_drop(&ctx, &out.cards);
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
            self.agent_overlays(&ctx, ui, &out.rects);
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
            if self.smoke.input.is_none()
                && self
                    .focused_pane()
                    .is_some_and(|p| self.sessions.status(p) == PaneStatus::Connected)
                && let Some(q) = self.smoke.ai.take()
            {
                self.ai.open = true;
                let ctx2 = ctx.clone();
                self.ai_send(&ctx2, q);
            }
            if self
                .smoke
                .scan
                .is_some_and(|at| std::time::Instant::now() >= at)
                && let Some(p) = self.focused_pane()
            {
                self.smoke.scan = None;
                self.quick_scan(p);
            } else if self.smoke.scan.is_some() {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            }
        }

        if let Some((pane, acts)) = explorer_actions {
            self.handle_explorer(&ctx, pane, acts);
        }
        self.poll_tftp();
        if self.tftp_open {
            let lan_ip = lan_ip();
            let running = self.tftp.as_ref().map(|h| h.local_addr());
            let view = crate::ui::tftp::View {
                running,
                error: self.tftp_error.as_deref(),
                log: &self.tftp_log,
                lan_ip,
            };
            let mut open = true;
            let act = crate::ui::tftp::show(&ctx, &mut open, &mut self.settings.tftp, &view, &t);
            self.tftp_open = open;
            match act {
                Some(crate::ui::tftp::Action::Start) => self.start_tftp(),
                Some(crate::ui::tftp::Action::Stop) => {
                    self.tftp = None;
                    self.tftp_rx = None;
                }
                None => {}
            }
        }
        if self.settings_open {
            let hosts = self.known_hosts.hosts.lock().entries.clone();
            let mut open = true;
            let acts = crate::ui::settings::show(
                &ctx,
                &mut open,
                &mut self.settings_section,
                &mut self.settings,
                self.library.secrets.kind(),
                &hosts,
                &crate::ui::agent::SettingsView {
                    url: self.agent.as_ref().and_then(|a| a.url()),
                    token: self.agent.as_ref().map(|a| a.token.as_str()).unwrap_or(""),
                    error: self.agent.as_ref().and_then(|a| a.error.as_deref()),
                    shared: self
                        .state
                        .workspaces
                        .iter()
                        .filter(|w| w.agent_access != facterm_core::workspace::AgentAccess::Off)
                        .count(),
                    exe: std::env::current_exe()
                        .map(|p| p.to_string_lossy().into_owned())
                        .unwrap_or_else(|_| "facterm".into()),
                },
                &mut self.show_agent_token,
                &t,
            );
            self.settings_open = open;
            for a in acts {
                match a {
                    crate::ui::settings::Action::RemoveHost(h, p) => self.known_hosts.remove(&h, p),
                    crate::ui::settings::Action::Import => self.import_from_electron(),
                    crate::ui::settings::Action::AiSettings => self.open_ai_settings(),
                    crate::ui::settings::Action::ImportMobaxterm => {
                        self.open_tool(crate::shortcuts::Tool::Import)
                    }
                    crate::ui::settings::Action::ExportBackup => self.export_backup(),
                    crate::ui::settings::Action::RestoreBackup => self.restore_backup(),
                    crate::ui::settings::Action::Agent(crate::ui::agent::SettingsAction::Copy(
                        text,
                    )) => ctx.copy_text(text),
                    crate::ui::settings::Action::Agent(
                        crate::ui::agent::SettingsAction::Regenerate,
                    ) => {
                        if let Some(a) = &mut self.agent {
                            a.regenerate();
                        }
                    }
                    crate::ui::settings::Action::OpenLogFolder => {
                        let dir = self.settings.log.folder_path();
                        let _ = std::fs::create_dir_all(&dir);
                        open_in_file_manager(&dir);
                    }
                }
            }
        }
        self.tool_windows(&ctx);
        self.poll_remote(&ctx);
        self.question_dialog(&ctx);
        self.backup_dialog(&ctx);
        self.dialogs(&ctx);
        if let Some(notify::Action::GoTo(p)) = self.notes.show(&ctx, central, &t) {
            self.go_to(p);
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

#[cfg(test)]
mod multiexec_tests {
    use super::*;
    use facterm_core::input::MultiExec;

    fn ws(panes: &[u64], tabs: usize) -> Workspace {
        let mut w = WorkspaceState::default().workspaces.remove(0);
        for chunk in panes.chunks(panes.len().div_ceil(tabs)) {
            let mut root = PaneNode::Leaf {
                pane: PaneId(chunk[0]),
                profile: SessionProfile::local_default(),
            };
            for p in &chunk[1..] {
                let first = root.leaves()[0];
                root.split(
                    first,
                    SplitDir::Row,
                    PaneId(*p),
                    SessionProfile::local_default(),
                    false,
                );
            }
            w.tabs.push(Tab {
                color: None,
                id: chunk[0] + 100,
                title: None,
                root,
                focused: PaneId(chunk[0]),
                zoomed: None,
                explorer: false,
            });
        }
        w
    }

    #[test]
    fn close_others_and_to_right() {
        let mut w = ws(&[1, 2, 3, 4], 4);
        w.active_tab = 3;
        let gone = close_tabs(&mut w, TabClose::ToRight(1));
        assert_eq!(gone, vec![PaneId(3), PaneId(4)]);
        assert_eq!((w.tabs.len(), w.active_tab), (2, 1));
        let gone = close_tabs(&mut w, TabClose::Others(1));
        assert_eq!(gone, vec![PaneId(1)]);
        assert_eq!((w.tabs.len(), w.active_tab), (1, 0));
        assert!(close_tabs(&mut w, TabClose::ToRight(5)).is_empty());
    }

    #[test]
    fn move_tab_left_right_clamped() {
        let mut w = ws(&[1, 2, 3], 3);
        w.active_tab = 0;
        assert_eq!(move_tab(&mut w, 0, 2), 2);
        assert_eq!(w.tabs[2].focused, PaneId(1));
        assert_eq!(w.active_tab, 2, "the active tab follows the move");
        assert_eq!(move_tab(&mut w, 2, 9), 2, "clamped at the edge");
        assert_eq!(move_tab(&mut w, 2, 0), 0);
        assert_eq!(w.tabs[0].focused, PaneId(1));
    }

    #[test]
    fn export_file_name_from_session() {
        assert_eq!(export_file_name("Core Router 1"), "core-router-1.txt");
        assert_eq!(export_file_name("  "), "terminal.txt");
        assert_eq!(export_file_name("a/b:c"), "a-b-c.txt");
    }

    #[test]
    fn workspace_panes_lists_every_tab() {
        let w = ws(&[1, 2, 3], 3);
        assert_eq!(workspace_panes(&w), vec![PaneId(1), PaneId(2), PaneId(3)]);
    }

    #[test]
    fn agent_input_never_fans_out() {
        let mut w = ws(&[1, 2, 3], 1);
        w.multiexec = MultiExec {
            on: true,
            excluded: Default::default(),
        };
        let live = |_: PaneId| true;
        assert_eq!(
            input_targets(&w, facterm_core::input::Source::Agent, PaneId(2), &live),
            vec![PaneId(2)]
        );
        assert_eq!(
            input_targets(&w, facterm_core::input::Source::Keyboard, PaneId(2), &live).len(),
            3
        );
    }

    #[test]
    fn multiexec_spans_the_workspace_and_skips_dead_panes() {
        let mut w = ws(&[1, 2, 3, 4], 2);
        w.multiexec = MultiExec {
            on: true,
            excluded: [PaneId(4)].into_iter().collect(),
        };
        let live = |p: PaneId| p != PaneId(3);
        assert_eq!(
            input_targets(&w, facterm_core::input::Source::Paste, PaneId(1), &live),
            vec![PaneId(1), PaneId(2)]
        );
        w.multiexec.on = false;
        assert_eq!(
            input_targets(&w, facterm_core::input::Source::Keyboard, PaneId(2), &live),
            vec![PaneId(2)]
        );
    }
}

impl crate::agent::Host for FactermApp {
    fn workspaces(&self) -> Vec<crate::agent::WsInfo> {
        self.state
            .workspaces
            .iter()
            .map(|w| crate::agent::WsInfo {
                id: w.id,
                name: w.name.clone(),
                level: w.agent_access,
                raw: w.agent_raw,
            })
            .collect()
    }

    fn panes(&self) -> Vec<crate::agent::PaneInfo> {
        use facterm_core::profile::SessionKind;
        let mut out = Vec::new();
        for w in &self.state.workspaces {
            for tab in &w.tabs {
                for p in tab.root.leaves() {
                    let Some(profile) = tab.root.profile(p) else {
                        continue;
                    };
                    out.push(crate::agent::PaneInfo {
                        id: p.0,
                        workspace: w.id,
                        session: profile.name.clone(),
                        kind: match profile.kind {
                            SessionKind::Local { .. } => "local",
                            SessionKind::Ssh(_) => "ssh",
                            SessionKind::Telnet(_) => "telnet",
                            SessionKind::Serial(_) => "serial",
                            SessionKind::Sim { .. } => "simulated",
                            SessionKind::Rdp(_) => "rdp",
                            SessionKind::Vnc(_) => "vnc",
                            SessionKind::Web(_) => "web",
                            SessionKind::Unsupported { .. } => "unsupported",
                        },
                        state: self.sessions.status(p).name(),
                    });
                }
            }
        }
        out
    }

    fn output(&self, pane: u64, lines: Option<usize>) -> Option<String> {
        let n = lines.unwrap_or_else(|| {
            self.sizes
                .get(&PaneId(pane))
                .map_or(24, |s| usize::from(s.rows))
        });
        let text = self.sessions.model(PaneId(pane))?.lock().last_lines(n);
        Some(text.trim_end_matches('\n').to_string())
    }

    fn send(&mut self, pane: u64, bytes: &[u8]) -> Result<(), String> {
        let pane = PaneId(pane);
        let Some(w) = self
            .state
            .workspaces
            .iter()
            .find(|w| w.tabs.iter().any(|t| t.root.leaves().contains(&pane)))
        else {
            return Err("No such pane.".into());
        };
        let status = self.sessions.status(pane);
        if !matches!(status, PaneStatus::Connected) {
            return Err(crate::agent::not_connected(status.name()));
        }
        let sessions = &self.sessions;
        let live = |p: PaneId| matches!(sessions.status(p), PaneStatus::Connected);
        for p in input_targets(w, facterm_core::input::Source::Agent, pane, &live) {
            self.sessions.input(p, bytes.to_vec());
        }
        Ok(())
    }

    fn open(&mut self, workspace: u64, session: &str) -> Result<u64, String> {
        let ws_i = self
            .state
            .workspaces
            .iter()
            .position(|w| w.id == workspace)
            .ok_or("No such workspace.")?;
        let profile = self
            .library
            .lib
            .profiles
            .iter()
            .find(|p| p.name.eq_ignore_ascii_case(session.trim()))
            .cloned()
            .ok_or_else(|| format!("No saved session is named “{session}”."))?;
        if let facterm_core::profile::SessionKind::Unsupported { kind_name, .. } = &profile.kind {
            return Err(format!(
                "This MobaXterm {kind_name} session cannot be opened by facterm."
            ));
        }
        Ok(self.new_tab_in(ws_i, profile).0)
    }

    fn tftp(&self) -> serde_json::Value {
        match &self.tftp {
            Some(h) => serde_json::json!({
                "running": true,
                "address": h.local_addr().to_string(),
                "folder": self.settings.tftp.root,
                "uploads_allowed": self.settings.tftp.allow_write,
            }),
            None => serde_json::json!({"running": false}),
        }
    }
}

/// Where each action of the removed toolbar lives now (spec §6).
#[cfg(test)]
const ACTION_MAP: &[(&str, &str)] = &[
    ("NewSession", "palette:New session…"),
    ("NewLocal", "strip:+"),
    ("SplitRight", "palette:Split right"),
    ("SplitDown", "palette:Split down"),
    ("ToggleZoom", "palette:Maximize / restore pane"),
    ("ToggleExplorer", "palette:Toggle file explorer"),
    ("Find", "palette:Find in terminal"),
    ("ToggleSidebar", "palette:Toggle sessions sidebar"),
    ("Quick", "palette:Quick connect…"),
    ("Tftp", "palette:TFTP server…"),
    ("MultiExec", "palette:Toggle MultiExec"),
    ("Highlight", "palette:Toggle highlighting"),
    ("Ai", "palette:Toggle AI assistant"),
    ("Settings", "palette:Settings…"),
];

#[cfg(test)]
mod toolbar_removal_tests {
    use super::ACTION_MAP;

    #[test]
    fn former_toolbar_actions_all_mapped() {
        let old = [
            "NewSession",
            "NewLocal",
            "SplitRight",
            "SplitDown",
            "ToggleZoom",
            "ToggleExplorer",
            "Find",
            "ToggleSidebar",
            "Quick",
            "Tftp",
            "MultiExec",
            "Highlight",
            "Ai",
            "Settings",
        ];
        assert_eq!(ACTION_MAP.len(), old.len());
        for name in old {
            let (_, target) = ACTION_MAP.iter().find(|(n, _)| *n == name).expect(name);
            assert!(!target.is_empty());
            if let Some(label) = target.strip_prefix("palette:") {
                assert!(
                    crate::shortcuts::COMMANDS.iter().any(|(_, l)| *l == label),
                    "{name}: no palette entry {label:?}"
                );
            }
        }
        assert!(
            !std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/src/ui/toolbar.rs"))
                .exists()
        );
    }
}
