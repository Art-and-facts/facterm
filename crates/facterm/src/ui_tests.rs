//! The whole app, driven without a window: every frame runs through
//! `egui_kittest` on a throwaway data folder with simulated devices.
//!
//! `cargo test -p facterm shots -- --ignored` also draws each screen to
//! `target/shots/*.png` (it needs a GPU, so it is not part of the suite).

use crate::app::FactermApp;
use crate::settings::ThemePref;
use egui_kittest::Harness;
use std::time::{Duration, Instant};

/// An app on its own empty data folder (removed when this is dropped).
pub struct TestApp {
    pub h: Harness<'static, FactermApp>,
    _dir: tempfile::TempDir,
}

pub fn app(w: f32, h: f32) -> TestApp {
    app_with(w, h, |_| {})
}

/// Like [`app`], with files prepared in the data folder first.
pub fn app_with(w: f32, h: f32, prepare: impl FnOnce(&std::path::Path)) -> TestApp {
    let dir = tempfile::tempdir().unwrap();
    prepare(dir.path());
    let path = dir.path().to_path_buf();
    let mut h = Harness::builder()
        .with_size(egui::vec2(w, h))
        .with_pixels_per_point(1.0)
        .with_max_steps(4)
        .with_step_dt(1.0 / 60.0)
        .build_eframe(move |cc| FactermApp::open(cc, path, true));
    h.step();
    TestApp { h, _dir: dir }
}

impl TestApp {
    pub fn theme(&mut self, dark: bool) -> &mut Self {
        self.h.state_mut().settings.theme = if dark {
            ThemePref::Dark
        } else {
            ThemePref::Light
        };
        self.frames(3)
    }

    /// Runs `n` frames whether or not the app asked for them.
    pub fn frames(&mut self, n: usize) -> &mut Self {
        for _ in 0..n {
            self.h.step();
        }
        self
    }

    /// Runs frames until `done`, for work that finishes on other threads.
    pub fn until(&mut self, what: &str, mut done: impl FnMut(&FactermApp) -> bool) -> &mut Self {
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            self.h.step();
            if done(self.h.state()) {
                return self;
            }
            assert!(Instant::now() < end, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Draws the current frame to `target/shots/<name>.png`.
    pub fn shot(&mut self, name: &str) -> &mut Self {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/shots");
        std::fs::create_dir_all(&dir).unwrap();
        let img = self.h.render().expect("a GPU to draw with");
        img.save(dir.join(format!("{name}.png"))).unwrap();
        self
    }
}

use crate::session::PaneStatus;
use crate::shortcuts::AppCommand;
use facterm_core::layout::PaneId;

impl TestApp {
    pub fn run(&mut self, cmd: AppCommand) -> &mut Self {
        let ctx = self.h.ctx.clone();
        self.h.state_mut().run(&ctx, cmd);
        self.frames(2)
    }

    /// Opens a simulated device in a new tab and waits for its prompt.
    pub fn open(&mut self, name: &str) -> PaneId {
        let app = self.h.state_mut();
        let profile = app
            .library
            .lib
            .profiles
            .iter()
            .find(|p| p.name == name)
            .cloned()
            .unwrap_or_else(|| panic!("no session named {name}"));
        app.new_tab(profile);
        self.live()
    }

    /// Waits until the focused pane is connected and shows a prompt.
    pub fn live(&mut self) -> PaneId {
        let mut pane = PaneId(0);
        self.until("a prompt", |app| {
            let w = &app.state.workspaces[app.state.active];
            pane = w.tabs[w.active_tab].focused;
            app.sessions.status(pane) == PaneStatus::Connected && !text(app, pane).trim().is_empty()
        });
        pane
    }

    /// Types a line and waits for `reply` in the output.
    pub fn line(&mut self, pane: PaneId, line: &str, reply: &str) -> &mut Self {
        let bytes = format!("{line}\r").into_bytes();
        self.h.state().sessions.input(pane, bytes);
        self.until(reply, |app| text(app, pane).contains(reply))
    }
}

pub fn text(app: &FactermApp, pane: PaneId) -> String {
    app.sessions
        .model(pane)
        .map_or_else(String::new, |m| m.lock().lines_text())
}

#[test]
#[ignore = "draws every screen to target/shots (needs a GPU)"]
fn shots() {
    for dark in [true, false] {
        let name = |s: &str| format!("{s}-{}", if dark { "dark" } else { "light" });
        let mut a = app(1280.0, 800.0);
        a.theme(dark).frames(4).shot(&name("home"));
        let sw = a.open("core-sw-01");
        a.line(sw, "show ip interface brief", "Vlan");
        a.frames(3).shot(&name("one-pane"));
        a.run(AppCommand::SplitRight);
        a.live();
        a.run(AppCommand::SplitDown);
        let p = a.live();
        a.line(p, "show version", "uptime");
        a.frames(3).shot(&name("splits"));
        a.run(AppCommand::ToggleMultiExec).shot(&name("multiexec"));
        a.run(AppCommand::ToggleMultiExec);
        let web = a.open("web-01");
        a.line(web, "ls -la /", "etc");
        a.run(AppCommand::OpenPalette)
            .frames(3)
            .shot(&name("palette"));
        a.h.state_mut().palette = None;
        a.run(AppCommand::ToggleOverview)
            .frames(4)
            .shot(&name("overview"));
        a.run(AppCommand::ToggleOverview);
        a.h.state_mut().notes.push(
            crate::ui::notify::Level::Danger,
            "edge-rtr-01 disconnected",
            "Connection reset by peer",
            Some(sw),
        );
        a.h.state_mut().notes.push(
            crate::ui::notify::Level::Success,
            "web-01: 3 files copied",
            "",
            None,
        );
        a.frames(20).shot(&name("toasts"));
        a.run(AppCommand::ToggleInbox)
            .frames(20)
            .shot(&name("inbox"));
        a.run(AppCommand::ToggleInbox);
        for (section, _, title) in crate::ui::settings::SECTIONS {
            a.h.state_mut().settings_section = *section;
            a.run(AppCommand::OpenSettings)
                .frames(4)
                .shot(&name(&format!("settings-{title}")));
        }
        a.h.state_mut().settings_open = false;
        a.run(AppCommand::ToggleExplorer);
        a.until("the file list", |_| true).frames(10);
        std::thread::sleep(Duration::from_millis(300));
        a.frames(10).shot(&name("explorer"));
        a.run(AppCommand::ToggleAi).frames(4).shot(&name("ai"));
        a.run(AppCommand::ToggleAi);
        a.run(AppCommand::NewSession)
            .frames(4)
            .shot(&name("session"));
        a.h.state_mut().dialog = None;
        a.h.state_mut().modal = Some(crate::ui::dialogs::paste_modal(
            vec![web],
            "web-01",
            "interface Gi1/0/1\n description uplink\n no shutdown\n".into(),
        ));
        a.frames(15).shot(&name("paste"));
        a.h.state_mut().modal = None;
        for tool in crate::tools::RAIL {
            a.run(AppCommand::OpenTool(*tool))
                .frames(6)
                .shot(&name(&format!("tool-{tool:?}")));
            a.run(AppCommand::OpenTool(*tool));
        }
        a.run(AppCommand::ToggleTftp).frames(6).shot(&name("tftp"));
        a.run(AppCommand::ToggleTftp);
        a.h.set_size(egui::vec2(900.0, 560.0));
        a.run(AppCommand::ToggleAi).frames(6).shot(&name("small"));
    }
}

// ---------------------------------------------------------------------------
// Behaviour

use crate::shortcuts::{Os, match_shortcut};
use crate::ui::dialogs::Pending;
use egui::{Event, Key, Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::kittest::Queryable;
use facterm_core::layout::{PaneNode, SplitDir};
use facterm_core::profile::TagColor;

impl TestApp {
    /// Presses the keys bound to `cmd` on this system.
    fn press(&mut self, cmd: AppCommand) -> &mut Self {
        let os = Os::current();
        let all = [Modifiers::NONE, Modifiers::SHIFT]
            .into_iter()
            .flat_map(|m| [m, m | Modifiers::ALT])
            .flat_map(|m| [m | Modifiers::CTRL, m | Modifiers::MAC_CMD])
            .map(|m| Modifiers {
                command: if cfg!(target_os = "macos") {
                    m.mac_cmd
                } else {
                    m.ctrl
                },
                ..m
            });
        let (key, m) = all
            .flat_map(|m| Key::ALL.iter().map(move |k| (*k, m)))
            .find(|(k, m)| match_shortcut(*k, *m, os) == Some(cmd))
            .unwrap_or_else(|| panic!("{cmd:?} has no shortcut"));
        self.h.key_press_modifiers(m, key);
        self.frames(3)
    }

    fn type_text(&mut self, s: &str) -> &mut Self {
        self.h.event(Event::Text(s.into()));
        self.frames(2)
    }

    fn key(&mut self, key: Key) -> &mut Self {
        self.h.key_press(key);
        self.frames(3)
    }

    /// A real drag: press, a few moves, release.
    fn drag(&mut self, from: Pos2, to: Pos2) -> &mut Self {
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        self.h.event(Event::PointerMoved(from));
        self.frames(1);
        self.h.event(button(from, true));
        self.frames(1);
        for i in 1..=6 {
            let p = from + (to - from) * (i as f32 / 6.0);
            self.h.event(Event::PointerMoved(p));
            self.frames(1);
        }
        self.h.event(button(to, false));
        self.frames(3)
    }

    fn tabs(&self) -> &[facterm_core::workspace::Tab] {
        let s = &self.h.state().state;
        &s.workspaces[s.active].tabs
    }

    fn multiexec(&self) -> &facterm_core::input::MultiExec {
        let s = &self.h.state().state;
        &s.workspaces[s.active].multiexec
    }

    fn active_tab(&self) -> usize {
        let s = &self.h.state().state;
        s.workspaces[s.active].active_tab
    }

    fn titles(&self) -> Vec<String> {
        self.h
            .state()
            .notes
            .notes()
            .map(|n| n.title.clone())
            .collect()
    }
}

#[test]
fn palette_opens_a_host_from_the_keyboard() {
    let mut a = app(1200.0, 800.0);
    assert!(a.h.state().home && a.tabs().is_empty());
    a.press(AppCommand::OpenPalette);
    assert!(a.h.state().palette.is_some());
    a.type_text("core-sw").key(Key::Enter);
    assert!(a.h.state().palette.is_none());
    let pane = a.live();
    assert!(text(a.h.state(), pane).contains("core-sw-01"));
    assert_eq!(a.h.state().settings.recents.len(), 1, "it is recent now");
    // And back to it from another tab.
    a.open("web-01");
    assert_eq!(a.active_tab(), 1);
    a.press(AppCommand::OpenPalette)
        .type_text("core-sw")
        .key(Key::Enter);
    assert_eq!((a.active_tab(), a.tabs().len()), (0, 2), "goes to the tab");
}

#[test]
fn a_closed_tab_comes_back_whole() {
    let mut a = app(1200.0, 800.0);
    a.open("db-01");
    let first = a.open("core-sw-01");
    a.run(AppCommand::SplitRight);
    a.live();
    {
        let s = &mut a.h.state_mut().state;
        let tab = &mut s.workspaces[0].tabs[1];
        tab.title = Some("Core".into());
        tab.color = Some(TagColor::Violet);
    }
    a.press(AppCommand::CloseTab);
    assert_eq!(a.tabs().len(), 1);
    assert_eq!(a.h.state().sessions.status(first), PaneStatus::Idle);
    a.press(AppCommand::ReopenTab);
    let tab = a.tabs()[1].clone();
    assert_eq!(tab.title.as_deref(), Some("Core"));
    assert_eq!(tab.color, Some(TagColor::Violet));
    let panes = tab.root.leaves();
    assert_eq!(panes.len(), 2);
    assert!(panes.contains(&tab.focused) && !panes.contains(&first));
    a.until("both sessions", |app| {
        panes
            .iter()
            .all(|p| app.sessions.status(*p) == PaneStatus::Connected)
    });
    // Closing one pane of a split is not closing the tab; its last one is.
    a.press(AppCommand::ClosePane).press(AppCommand::ClosePane);
    assert_eq!(a.tabs().len(), 1);
    a.press(AppCommand::ReopenTab);
    assert_eq!(a.tabs()[1].root.leaves().len(), 1);
}

#[test]
fn what_happens_out_of_sight_is_reported() {
    let mut a = app(1200.0, 800.0);
    let hidden = a.open("web-01");
    a.open("core-sw-01");
    a.frames(3);
    assert_eq!(a.h.state().notes.unread(), 0, "nothing happened yet");
    a.line(hidden, "exit", "logout");
    a.until("the note", |app| app.notes.unread() == 1);
    assert_eq!(a.titles(), ["web-01 closed"]);
    // Clicking the note shows the pane.
    a.press(AppCommand::ToggleInbox);
    a.h.get_by_label("web-01 closed").click();
    a.frames(3);
    assert_eq!(a.active_tab(), 0);
    assert_eq!(a.h.state().notes.unread(), 0);
}

#[test]
fn escape_closes_the_notifications_and_stays_out_of_the_shell() {
    let mut a = app(1200.0, 800.0);
    let pane = a.open("web-01");
    // An Escape in the shell would swallow the Enter after it (Esc, Enter is
    // one key sequence there), and the command would never run.
    a.type_text("echo kept");
    a.press(AppCommand::ToggleInbox).key(Key::Escape);
    assert!(!a.h.state().notes.open);
    a.key(Key::Enter);
    a.until("the reply", |app| {
        text(app, pane).lines().any(|l| l.trim() == "kept")
    });
}

#[test]
fn a_session_that_ends_in_view_needs_no_note() {
    let mut a = app(1200.0, 800.0);
    let pane = a.open("web-01");
    a.line(pane, "exit", "logout");
    a.until("the end", |app| {
        app.sessions.status(pane) == PaneStatus::Closed
    });
    a.frames(5);
    assert_eq!(a.titles(), Vec::<String>::new());
}

#[test]
fn panes_move_by_their_headers() {
    let mut a = app(1200.0, 800.0);
    let one = a.open("core-sw-01");
    a.run(AppCommand::SplitRight);
    let two = a.live();
    let order = |a: &TestApp| a.tabs()[0].root.leaves();
    assert_eq!(order(&a), [one, two]);
    let header = |a: &TestApp, right: bool| {
        // The two cards share the area right of the sidebar.
        let left = 48.0 + a.h.state().settings.sidebar_w;
        let w = 1200.0 - left;
        let x = left + if right { w * 0.75 } else { w * 0.25 };
        Pos2::new(x, 54.0)
    };
    // Onto the middle of the other one: they trade places.
    let (l, r) = (header(&a, false), header(&a, true));
    a.drag(r, l + egui::vec2(0.0, 340.0));
    assert_eq!(order(&a), [two, one]);
    assert_eq!(a.tabs()[0].focused, two);
    // Onto its bottom edge: stacked.
    a.drag(l, r + egui::vec2(0.0, 680.0));
    assert_eq!(order(&a), [one, two]);
    assert!(matches!(
        a.tabs()[0].root,
        PaneNode::Split {
            dir: SplitDir::Col,
            ..
        }
    ));
    // Sessions were not restarted.
    assert_eq!(a.h.state().sessions.status(one), PaneStatus::Connected);
    // Onto the tab strip: a tab of its own.
    let second = Pos2::new(r.x - 100.0, 420.0);
    a.drag(second, Pos2::new(900.0, 18.0));
    assert_eq!(a.tabs().len(), 2, "{:?}", a.tabs()[0].root);
}

#[test]
fn tabs_are_reordered_by_dragging() {
    let mut a = app(1200.0, 800.0);
    a.open("core-sw-01");
    a.open("web-01");
    let at = |a: &TestApp, label: &str| a.h.get_by_label(label).rect().center();
    let (first, second) = (at(&a, "Tab 1: core-sw-01"), at(&a, "Tab 2: web-01"));
    a.drag(second, first);
    assert!(a.h.query_by_label("Tab 1: web-01").is_some());
    assert_eq!(a.active_tab(), 0, "the dragged tab stays active");
}

#[test]
fn tabs_are_renamed_from_a_double_click() {
    let mut a = app(1200.0, 800.0);
    a.open("core-sw-01");
    let at = a.h.get_by_label("Tab 1: core-sw-01").rect().center();
    for _ in 0..2 {
        for pressed in [true, false] {
            a.h.event(Event::PointerMoved(at));
            a.h.event(Event::PointerButton {
                pos: at,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            });
            a.frames(1);
        }
    }
    a.frames(3);
    assert!(a.h.state().modal.is_some());
    a.type_text("Paris / core").key(Key::Enter);
    assert_eq!(a.tabs()[0].title.as_deref(), Some("Paris / core"));
    assert!(a.h.query_by_label("Tab 1: Paris / core").is_some());
}

#[test]
fn overview_goes_to_a_tab() {
    let mut a = app(1200.0, 800.0);
    a.open("core-sw-01");
    a.open("web-01");
    a.press(AppCommand::ToggleOverview);
    assert!(a.h.state().overview.is_some());
    a.key(Key::ArrowLeft).key(Key::Enter);
    assert!(a.h.state().overview.is_none());
    assert_eq!(a.active_tab(), 0);
    // Splitting from the overview acts on the tab, which must then show.
    a.press(AppCommand::ToggleOverview)
        .press(AppCommand::SplitRight);
    assert!(a.h.state().overview.is_none());
    assert_eq!(a.tabs()[0].root.leaves().len(), 2);
}

#[test]
fn a_paste_waits_for_its_answer() {
    let mut a = app(1200.0, 800.0);
    let pane = a.open("core-sw-01");
    let text_in = |a: &TestApp| text(a.h.state(), pane);
    let lines = "show clock\nshow users\n".to_string();
    a.h.state_mut().modal = Some(crate::ui::dialogs::paste_modal(
        vec![pane],
        "core-sw-01",
        lines,
    ));
    let before = text_in(&a);
    a.frames(2).type_text("reload").key(Key::Enter);
    assert!(a.h.state().modal.is_none());
    a.until("the paste", |app| text(app, pane).contains("show users"));
    assert!(!text_in(&a).contains("reload"), "keys went to the device");
    let prompt = before.trim_end().lines().last().unwrap();
    assert!(
        text_in(&a).contains(&format!("{}show clock", prompt)),
        "Enter reached the device before the paste: {}",
        text_in(&a)
    );
    a.h.state_mut().modal = Some(crate::ui::dialogs::paste_modal(
        vec![pane],
        "core-sw-01",
        "show version\nshow arp\n".into(),
    ));
    a.frames(2).key(Key::Escape).frames(5);
    assert!(a.h.state().modal.is_none());
    assert!(!text_in(&a).contains("show version"), "cancelled");
    assert!(a.h.state().settings.paste_guard, "still on");
    a.h.state_mut()
        .handle_answer(Pending::Paste(vec![pane], "x".into()), Some("never".into()));
    assert!(!a.h.state().settings.paste_guard);
}

#[test]
fn a_question_is_answered_about_what_it_named() {
    let mut a = app(1200.0, 800.0);
    let core = a.open("core-sw-01");
    let web = a.open("web-01");
    a.h.state_mut().modal = Some(crate::ui::dialogs::paste_modal(
        vec![web],
        "web-01",
        "echo one\necho two\n".into(),
    ));
    // Shortcuts wait too: these would send the paste elsewhere.
    a.frames(2)
        .press(AppCommand::ToggleMultiExec)
        .press(AppCommand::GotoTab(0))
        .press(AppCommand::ClosePane);
    assert!(!a.multiexec().on);
    assert_eq!((a.active_tab(), a.tabs().len()), (1, 2));
    a.key(Key::Enter);
    a.until("the paste", |app| text(app, web).contains("echo two"));
    assert!(!text(a.h.state(), core).contains("echo two"));

    // The tab moves while its name is typed: the name goes with it.
    a.run(AppCommand::RenameTab).run(AppCommand::MoveTabLeft);
    a.frames(2).type_text("db").key(Key::Enter);
    let titles: Vec<_> = a.tabs().iter().map(|t| t.title.clone()).collect();
    assert_eq!(titles, [Some("db".to_string()), None]);
}

#[test]
fn reopened_tabs_come_back_as_they_were() {
    let mut a = app(1200.0, 800.0);
    for name in ["core-sw-01", "web-01", "db-01"] {
        a.open(name);
    }
    let pane = a.tabs()[1].focused;
    let ws = a.h.state().state.active;
    let mx = &mut a.h.state_mut().state.workspaces[ws].multiexec;
    mx.on = true;
    mx.excluded.insert(pane);
    let names = |a: &TestApp| -> Vec<String> {
        a.tabs()
            .iter()
            .map(|t| t.root.profile(t.focused).unwrap().name.clone())
            .collect()
    };
    let before = names(&a);
    a.h.state_mut()
        .close_tabs_cmd(crate::app::TabClose::ToRight(0));
    assert_eq!(a.tabs().len(), 1);
    a.run(AppCommand::ReopenTab).run(AppCommand::ReopenTab);
    assert_eq!(names(&a), before);
    let again = a.tabs()[1].focused;
    assert_ne!(again, pane);
    assert!(a.multiexec().excluded.contains(&again), "still kept out");
    assert!(!a.multiexec().excluded.contains(&a.tabs()[2].focused));
}

#[test]
fn a_new_theme_reaches_the_terminals_out_of_sight() {
    let mut a = app(1200.0, 800.0);
    a.theme(true);
    let hidden = a.open("core-sw-01");
    a.open("web-01");
    let dark = |a: &TestApp| {
        let model = a.h.state().sessions.model(hidden).unwrap();
        let p = model.lock().palette();
        p.dark
    };
    assert!(dark(&a));
    a.theme(false);
    assert!(!dark(&a));
    let new = a.open("db-01");
    assert!(
        !a.h.state()
            .sessions
            .model(new)
            .unwrap()
            .lock()
            .palette()
            .dark
    );
}

#[test]
fn side_panels_leave_room_for_the_terminal() {
    // The smallest window.
    let mut a = app(900.0, 560.0);
    let pane = a.open("web-01");
    let width = |a: &TestApp| a.h.state().sizes[&pane].px_w;
    a.frames(5);
    let sidebar = |a: &TestApp| a.h.query_all_by_label("Hide sidebar").count() > 0;
    assert!(sidebar(&a));
    a.run(AppCommand::ToggleExplorer)
        .run(AppCommand::ToggleAi)
        .frames(10);
    assert!(width(&a) >= 300, "{}", width(&a));
    assert!(!sidebar(&a), "made room");
    // Asking for it says why it is not there, and does not turn it off.
    a.run(AppCommand::ToggleSidebar);
    assert!(a.titles().iter().any(|t| t.contains("No room")));
    a.run(AppCommand::ToggleExplorer)
        .run(AppCommand::ToggleAi)
        .frames(10);
    assert!(sidebar(&a), "back");
}

#[test]
fn closing_a_tab_elsewhere_keeps_this_workspace_in_front() {
    let mut a = app(1200.0, 800.0);
    a.open("core-sw-01");
    let s = &mut a.h.state_mut().state;
    let (here, other) = (s.active, s.add("Lab"));
    s.switch(other);
    a.open("web-01");
    a.h.state_mut().state.switch(here);
    a.run(AppCommand::ToggleOverview);
    // Over the "New tab" card.
    a.key(Key::ArrowRight).key(Key::ArrowRight).key(Key::Delete);
    let s = a.h.state();
    assert!(s.state.workspaces[other].tabs.is_empty());
    assert_eq!((s.state.active, s.home), (here, false));
}

#[test]
fn shortcuts_close_the_sheet_they_opened() {
    let mut a = app(1200.0, 800.0);
    a.open("web-01");
    a.press(AppCommand::OpenSettings);
    assert!(a.h.state().settings_open);
    a.press(AppCommand::ClosePane);
    assert!(!a.h.state().settings_open);
    assert_eq!(a.tabs().len(), 1, "the terminal behind stays");
    a.press(AppCommand::OpenPalette);
    assert!(a.h.state().palette.is_some());
    a.press(AppCommand::OpenPalette);
    assert!(a.h.state().palette.is_none());
}

/// The slider moves with the size it sets: applied while it is held, each
/// step puts another value under the pointer, and every terminal is resized.
#[test]
fn sizes_apply_when_the_slider_is_let_go() {
    use egui_kittest::kittest::NodeT as _;
    let mut a = app(1200.0, 800.0);
    let pane = a.open("web-01");
    a.h.state_mut().settings_section = crate::ui::settings::Section::Appearance;
    a.run(AppCommand::OpenSettings).frames(20);
    let rail = |a: &TestApp, name: &str| {
        a.h.query_all_by_label(name)
            .find(|n| n.accesskit_node().role() == egui::accesskit::Role::Slider)
            .unwrap()
            .rect()
    };
    let button = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    let sizes = |a: &TestApp| (a.h.ctx.zoom_factor(), a.h.state().sizes[&pane]);
    for name in ["Interface size", "Terminal font size"] {
        let r = rail(&a, name);
        let before = sizes(&a);
        // A window keeps its pixels when the zoom changes, and so does the
        // pointer that rests on them.
        let hold = r.left_center() + vec2(r.width() * 0.75, 0.0);
        let mut seen = vec![before];
        a.h.event(Event::PointerMoved(r.center()));
        a.h.event(button(r.center(), true));
        for _ in 0..12 {
            let zoom = a.h.ctx.zoom_factor();
            a.h.set_size(vec2(1200.0, 800.0) / zoom);
            a.h.event(Event::PointerMoved(hold / zoom));
            a.h.step();
            if *seen.last().unwrap() != sizes(&a) {
                seen.push(sizes(&a));
            }
        }
        assert_eq!(seen, [before], "{name} while held");
        a.h.event(button(hold, false));
        a.frames(3);
        assert_ne!(sizes(&a), before, "{name} once let go");
        a.h.state_mut().settings.ui_scale = 1.0;
        a.frames(3);
    }
    // Typing "120" passes by 1 % and 12 %.
    a.h.set_size(vec2(1200.0, 800.0));
    a.frames(3);
    let at =
        a.h.query_all_by_label("Interface size")
            .find(|n| n.accesskit_node().role() == egui::accesskit::Role::SpinButton)
            .unwrap()
            .rect()
            .center();
    a.h.event(Event::PointerMoved(at));
    a.h.event(button(at, true));
    a.h.step();
    a.h.event(button(at, false));
    a.frames(2);
    a.h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    for c in ["1", "2", "0"] {
        a.type_text(c);
        assert_eq!(a.h.ctx.zoom_factor(), 1.0, "typed {c}");
    }
    a.key(Key::Enter);
    assert!((a.h.ctx.zoom_factor() - 1.2).abs() < 0.001);
}

#[test]
fn settings_from_before_keep_working() {
    let old = r#"{"version":1,"theme":"dark","tint":"stone","font_size":15.0,"sidebar":false}"#;
    let mut a = app_with(1200.0, 800.0, |dir| {
        std::fs::write(dir.join("settings.json"), old).unwrap();
    });
    let s = &a.h.state().settings;
    assert_eq!((s.font_size, s.sidebar), (15.0, false));
    assert_eq!(s.tint, crate::theme::Tint::Stone);
    assert!(s.paste_guard && s.dim_inactive && s.scheme_dark.is_none());
    assert_eq!(a.titles(), Vec::<String>::new(), "no complaint");
    a.h.state_mut().settings.reduce_motion = true;
    a.frames(2);
    assert_eq!(a.h.ctx.global_style().animation_time, 0.0);
}

#[test]
fn every_screen_fits_the_smallest_window() {
    use crate::shortcuts::Tool;
    let mut a = app(900.0, 560.0);
    a.h.state_mut().settings.ui_scale = 1.5;
    a.frames(3);
    a.open("web-01");
    for cmd in [
        AppCommand::SplitRight,
        AppCommand::SplitDown,
        AppCommand::SplitDown,
        AppCommand::ToggleMultiExec,
        AppCommand::ToggleExplorer,
        AppCommand::Find,
        AppCommand::ToggleAi,
        AppCommand::ToggleInbox,
        AppCommand::ToggleInbox,
        AppCommand::ToggleOverview,
        AppCommand::ToggleOverview,
        AppCommand::OpenPalette,
    ] {
        a.run(cmd);
    }
    a.h.state_mut().palette = None;
    for tool in [
        Tool::Tunnels,
        Tool::NetTools,
        Tool::Monitoring,
        Tool::Automation,
        Tool::Backups,
        Tool::Import,
        Tool::Security,
    ] {
        a.run(AppCommand::OpenTool(tool))
            .run(AppCommand::OpenTool(tool));
    }
    for (section, _, _) in crate::ui::settings::SECTIONS {
        a.h.state_mut().settings_section = *section;
        a.run(AppCommand::OpenSettings);
    }
}
