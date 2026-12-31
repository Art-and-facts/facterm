//! App keyboard shortcuts.
//!
//! On macOS the app owns Cmd+key. On Windows/Linux it owns Ctrl+Shift+key
//! (plus Alt+digit for tabs and Ctrl+Alt+arrows for focus), so a bare
//! Ctrl+letter always reaches the shell.

use egui::{Key, Modifiers};
pub use facterm_core::layout::Direction;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppCommand {
    NewLocalTab,
    SplitRight,
    SplitDown,
    ClosePane,
    CloseTab,
    NextTab,
    PrevTab,
    GotoTab(usize),
    Focus(Direction),
    ToggleZoom,
    FontBigger,
    FontSmaller,
    FontReset,
    Copy,
    Paste,
    Find,
    Clear,
    NewSession,
    QuickConnect,
    Reconnect,
    ToggleSidebar,
    ToggleExplorer,
    ToggleMultiExec,
    OpenPalette,
    GotoWorkspace(usize),
    MoveTabLeft,
    MoveTabRight,
    ExportOutput,
    ToggleAi,
    QuickScan,
    AnalyzeDevice,
    ShowHome,
    ToggleHighlight,
    ToggleTftp,
    OpenSettings,
    OpenTool(Tool),
    /// Every tab of every workspace at a glance.
    ToggleOverview,
    /// The notification center.
    ToggleInbox,
    ReopenTab,
    RenameTab,
    PrevPrompt,
    NextPrompt,
}

/// The tool windows of the left rail.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Tool {
    Tunnels,
    NetTools,
    Monitoring,
    Automation,
    Backups,
    Import,
    Security,
}

/// Commands offered in the palette, with their labels (baseline §8 order).
pub const COMMANDS: &[(AppCommand, &str)] = &[
    (AppCommand::ShowHome, "Go to Hosts"),
    (AppCommand::NewSession, "New session…"),
    (AppCommand::NewLocalTab, "New local terminal"),
    (AppCommand::QuickConnect, "Quick connect…"),
    (AppCommand::Reconnect, "Reconnect session"),
    (AppCommand::CloseTab, "Close tab"),
    (AppCommand::ReopenTab, "Reopen closed tab"),
    (AppCommand::RenameTab, "Rename tab…"),
    (AppCommand::ToggleOverview, "Show all tabs"),
    (AppCommand::ToggleInbox, "Notifications"),
    (AppCommand::MoveTabLeft, "Move tab left"),
    (AppCommand::MoveTabRight, "Move tab right"),
    (AppCommand::ExportOutput, "Export terminal output…"),
    (AppCommand::ToggleAi, "Toggle AI assistant"),
    (AppCommand::QuickScan, "Quick scan device output"),
    (AppCommand::AnalyzeDevice, "Analyze device with AI"),
    (AppCommand::NextTab, "Next tab"),
    (AppCommand::PrevTab, "Previous tab"),
    (AppCommand::SplitRight, "Split right"),
    (AppCommand::SplitDown, "Split down"),
    (AppCommand::ClosePane, "Close pane"),
    (AppCommand::ToggleZoom, "Maximize / restore pane"),
    (AppCommand::ToggleSidebar, "Toggle sessions sidebar"),
    (AppCommand::ToggleExplorer, "Toggle file explorer"),
    (AppCommand::ToggleMultiExec, "Toggle MultiExec"),
    (AppCommand::Find, "Find in terminal"),
    (AppCommand::Clear, "Clear terminal"),
    (AppCommand::PrevPrompt, "Jump to previous prompt"),
    (AppCommand::NextPrompt, "Jump to next prompt"),
    (AppCommand::FontBigger, "Increase font size"),
    (AppCommand::FontSmaller, "Decrease font size"),
    (AppCommand::FontReset, "Reset font size"),
    (AppCommand::ToggleHighlight, "Toggle highlighting"),
    (AppCommand::ToggleTftp, "TFTP server…"),
    (AppCommand::OpenSettings, "Settings…"),
    (
        AppCommand::OpenTool(Tool::Tunnels),
        "Tunnels (port forwarding)…",
    ),
    (
        AppCommand::OpenTool(Tool::Import),
        "Import sessions (MobaXterm, Remmina, Royal TS, OpenSSH)…",
    ),
    (AppCommand::OpenTool(Tool::NetTools), "Network tools…"),
    (AppCommand::OpenTool(Tool::Monitoring), "Server monitoring…"),
    (
        AppCommand::OpenTool(Tool::Automation),
        "Snippets and automation…",
    ),
    (
        AppCommand::OpenTool(Tool::Backups),
        "Configuration backups…",
    ),
    (AppCommand::OpenTool(Tool::Security), "Security center…"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    Mac,
    Other,
}

impl Os {
    pub fn current() -> Os {
        if cfg!(target_os = "macos") {
            Os::Mac
        } else {
            Os::Other
        }
    }
}

fn digit(key: Key) -> Option<usize> {
    use Key::*;
    [Num1, Num2, Num3, Num4, Num5, Num6, Num7, Num8, Num9]
        .iter()
        .position(|k| *k == key)
}

fn arrow(key: Key) -> Option<Direction> {
    match key {
        Key::ArrowLeft => Some(Direction::Left),
        Key::ArrowRight => Some(Direction::Right),
        Key::ArrowUp => Some(Direction::Up),
        Key::ArrowDown => Some(Direction::Down),
        _ => None,
    }
}

pub fn match_shortcut(key: Key, m: Modifiers, os: Os) -> Option<AppCommand> {
    use AppCommand::*;
    // Ctrl+Tab cycles tabs on every OS.
    if key == Key::Tab && m.ctrl && !m.alt && !m.mac_cmd {
        return Some(if m.shift { PrevTab } else { NextTab });
    }
    match os {
        Os::Mac => {
            if m.mac_cmd && m.ctrl && !m.alt && !m.shift {
                return digit(key).map(GotoWorkspace);
            }
            if m.mac_cmd && m.alt && m.shift && !m.ctrl {
                return match key {
                    Key::OpenBracket => Some(MoveTabLeft),
                    Key::CloseBracket => Some(MoveTabRight),
                    _ => None,
                };
            }
            if !m.mac_cmd || m.ctrl {
                return None;
            }
            if m.alt {
                return arrow(key).map(Focus);
            }
            if let Some(i) = digit(key).filter(|_| !m.shift) {
                return Some(GotoTab(i));
            }
            Some(match (key, m.shift) {
                (Key::Comma, false) => OpenSettings,
                (Key::T, true) => ReopenTab,
                (Key::O, true) => ToggleOverview,
                (Key::I, true) => ToggleInbox,
                (Key::ArrowUp, true) => PrevPrompt,
                (Key::ArrowDown, true) => NextPrompt,
                (Key::T, false) => NewLocalTab,
                (Key::D, false) => SplitRight,
                (Key::D, true) => SplitDown,
                (Key::W, false) => ClosePane,
                (Key::W, true) => CloseTab,
                (Key::Equals | Key::Plus, _) => FontBigger,
                (Key::Minus, false) => FontSmaller,
                (Key::Num0, false) => FontReset,
                (Key::C, false) => Copy,
                (Key::V, false) => Paste,
                (Key::F, false) => Find,
                (Key::K, false) => OpenPalette,
                (Key::K, true) => Clear,
                (Key::Enter, true) => ToggleZoom,
                (Key::OpenBracket, true) => PrevTab,
                (Key::CloseBracket, true) => NextTab,
                (Key::N, false) => NewSession,
                (Key::L, false) => QuickConnect,
                (Key::R, true) => Reconnect,
                (Key::B, false) => ToggleSidebar,
                (Key::E, false) => ToggleExplorer,
                (Key::M, true) => ToggleMultiExec,
                (Key::P, false) => OpenPalette,
                (Key::I, false) => ToggleAi,
                _ => return None,
            })
        }
        Os::Other => {
            if key == Key::Insert && m.shift && !m.ctrl && !m.alt {
                return Some(Paste);
            }
            if m.alt && !m.ctrl && !m.shift {
                return digit(key).map(GotoTab);
            }
            if m.ctrl && m.alt && !m.shift {
                return arrow(key).map(Focus);
            }
            if m.ctrl && m.alt && m.shift {
                return match key {
                    Key::T => Some(ReopenTab),
                    _ => digit(key).map(GotoWorkspace),
                };
            }
            // No shell gives Ctrl+comma a meaning, and other apps use it for this.
            if m.ctrl && !m.shift && !m.alt && key == Key::Comma {
                return Some(OpenSettings);
            }
            if !(m.ctrl && m.shift) || m.alt {
                return None;
            }
            Some(match key {
                Key::T => NewLocalTab,
                Key::D => SplitRight,
                Key::E => SplitDown,
                Key::W => ClosePane,
                Key::Q => CloseTab,
                Key::Equals | Key::Plus => FontBigger,
                Key::Minus => FontSmaller,
                Key::Num0 => FontReset,
                Key::C => Copy,
                Key::V => Paste,
                Key::F => Find,
                Key::K => Clear,
                Key::Enter => ToggleZoom,
                Key::N => NewSession,
                Key::L => QuickConnect,
                Key::R => Reconnect,
                Key::S => ToggleSidebar,
                Key::B => ToggleExplorer,
                Key::M => ToggleMultiExec,
                Key::P => OpenPalette,
                Key::I => ToggleAi,
                Key::O => ToggleOverview,
                Key::J => ToggleInbox,
                Key::ArrowUp => PrevPrompt,
                Key::ArrowDown => NextPrompt,
                Key::PageUp => MoveTabLeft,
                Key::PageDown => MoveTabRight,
                _ => return None,
            })
        }
    }
}

/// "Cmd+Shift+D" the way macOS writes it: "⇧⌘D".
fn mac_symbols(combo: &str) -> String {
    let mut parts: Vec<&str> = combo.split('+').collect();
    let key = parts.pop().unwrap_or_default();
    let mut out = String::new();
    for (name, symbol) in [("Ctrl", '⌃'), ("Alt", '⌥'), ("Shift", '⇧'), ("Cmd", '⌘')] {
        if parts.contains(&name) {
            out.push(symbol);
        }
    }
    out.push_str(match key {
        "Enter" => "↩",
        "Tab" => "⇥",
        "Up" => "↑",
        "Down" => "↓",
        "Arrows" => " arrows",
        k => k,
    });
    out
}

/// Label for menus and tooltips, e.g. "⌘D" or "Ctrl+Shift+D".
pub fn label(cmd: AppCommand, os: Os) -> String {
    use AppCommand::*;
    let (mac, other) = match cmd {
        NewLocalTab => ("Cmd+T", "Ctrl+Shift+T"),
        SplitRight => ("Cmd+D", "Ctrl+Shift+D"),
        SplitDown => ("Cmd+Shift+D", "Ctrl+Shift+E"),
        ClosePane => ("Cmd+W", "Ctrl+Shift+W"),
        CloseTab => ("Cmd+Shift+W", "Ctrl+Shift+Q"),
        NextTab => ("Ctrl+Tab", "Ctrl+Tab"),
        PrevTab => ("Ctrl+Shift+Tab", "Ctrl+Shift+Tab"),
        GotoTab(_) => ("Cmd+1…9", "Alt+1…9"),
        Focus(_) => ("Cmd+Alt+Arrows", "Ctrl+Alt+Arrows"),
        ToggleZoom => ("Cmd+Shift+Enter", "Ctrl+Shift+Enter"),
        FontBigger => ("Cmd+=", "Ctrl+Shift+="),
        FontSmaller => ("Cmd+-", "Ctrl+Shift+-"),
        FontReset => ("Cmd+0", "Ctrl+Shift+0"),
        Copy => ("Cmd+C", "Ctrl+Shift+C"),
        Paste => ("Cmd+V", "Ctrl+Shift+V"),
        Find => ("Cmd+F", "Ctrl+Shift+F"),
        Clear => ("Cmd+Shift+K", "Ctrl+Shift+K"),
        NewSession => ("Cmd+N", "Ctrl+Shift+N"),
        QuickConnect => ("Cmd+L", "Ctrl+Shift+L"),
        Reconnect => ("Cmd+Shift+R", "Ctrl+Shift+R"),
        ToggleSidebar => ("Cmd+B", "Ctrl+Shift+S"),
        ToggleExplorer => ("Cmd+E", "Ctrl+Shift+B"),
        ToggleMultiExec => ("Cmd+Shift+M", "Ctrl+Shift+M"),
        OpenPalette => ("Cmd+K", "Ctrl+Shift+P"),
        OpenSettings => ("Cmd+,", "Ctrl+,"),
        ToggleOverview => ("Cmd+Shift+O", "Ctrl+Shift+O"),
        ToggleInbox => ("Cmd+Shift+I", "Ctrl+Shift+J"),
        ReopenTab => ("Cmd+Shift+T", "Ctrl+Alt+Shift+T"),
        PrevPrompt => ("Cmd+Shift+Up", "Ctrl+Shift+Up"),
        NextPrompt => ("Cmd+Shift+Down", "Ctrl+Shift+Down"),
        GotoWorkspace(_) => ("Cmd+Ctrl+1…9", "Ctrl+Alt+Shift+1…9"),
        MoveTabLeft => ("Cmd+Alt+Shift+[", "Ctrl+Shift+PageUp"),
        MoveTabRight => ("Cmd+Alt+Shift+]", "Ctrl+Shift+PageDown"),
        ExportOutput | QuickScan | AnalyzeDevice | ShowHome | ToggleHighlight | ToggleTftp
        | RenameTab | OpenTool(_) => ("", ""),
        ToggleAi => ("Cmd+I", "Ctrl+Shift+I"),
    };
    match os {
        Os::Mac => mac_symbols(mac),
        Os::Other => other.to_string(),
    }
}

/// Collect app shortcuts from this frame's input and remove those key events,
/// so the terminal never sees them.
/// Match a key event: the logical key first, then — for digit keys only —
/// the physical key (Shift turns digits into symbols, e.g. Shift+1 = "!").
/// Letters never fall back: on AZERTY, logical A sits on physical Q.
pub fn match_event(key: Key, physical: Option<Key>, m: Modifiers, os: Os) -> Option<AppCommand> {
    match_shortcut(key, m, os).or_else(|| {
        physical
            .filter(|p| *p != key && (digit(*p).is_some() || *p == Key::Num0))
            .and_then(|p| match_shortcut(p, m, os))
    })
}

pub fn take_commands(ctx: &egui::Context, os: Os) -> Vec<AppCommand> {
    let mut out = Vec::new();
    ctx.input_mut(|i| {
        i.events.retain(|e| match e {
            egui::Event::Key {
                key,
                physical_key,
                pressed,
                modifiers,
                ..
            } => match match_event(*key, *physical_key, *modifiers, os) {
                Some(cmd) => {
                    if *pressed {
                        out.push(cmd);
                    }
                    false
                }
                None => true,
            },
            _ => true,
        });
    });
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn command_up_is_free_for_the_hosts_screen() {
        let mac = Modifiers {
            mac_cmd: true,
            command: true,
            ..Default::default()
        };
        let other = Modifiers {
            ctrl: true,
            command: true,
            ..Default::default()
        };
        assert_eq!(match_shortcut(Key::ArrowUp, mac, Os::Mac), None);
        assert_eq!(match_shortcut(Key::ArrowUp, other, Os::Other), None);
    }

    #[test]
    fn new_commands_in_palette() {
        for (c, l) in [
            (AppCommand::ShowHome, "Go to Hosts"),
            (AppCommand::ToggleHighlight, "Toggle highlighting"),
            (AppCommand::ToggleTftp, "TFTP server…"),
            (AppCommand::OpenSettings, "Settings…"),
        ] {
            assert!(COMMANDS.contains(&(c, l)), "{c:?}");
        }
    }

    #[test]
    fn new_commands_unbound() {
        let new = [
            AppCommand::ShowHome,
            AppCommand::ToggleHighlight,
            AppCommand::ToggleTftp,
            AppCommand::RenameTab,
        ];
        for os in [Os::Mac, Os::Other] {
            for key in Key::ALL {
                for bits in 0u8..32 {
                    let m = Modifiers {
                        alt: bits & 1 != 0,
                        ctrl: bits & 2 != 0,
                        shift: bits & 4 != 0,
                        mac_cmd: bits & 8 != 0,
                        command: bits & 16 != 0,
                    };
                    let got = match_shortcut(*key, m, os);
                    assert!(!got.is_some_and(|c| new.contains(&c)), "{key:?} {m:?}");
                }
            }
        }
    }

    use super::*;
    use egui::{Key, Modifiers};

    const N: Modifiers = Modifiers::NONE;
    fn cmd() -> Modifiers {
        Modifiers {
            mac_cmd: true,
            command: true,
            ..N
        }
    }
    fn ctrl() -> Modifiers {
        Modifiers {
            ctrl: true,
            command: true,
            ..N
        }
    }
    fn mac(k: Key, m: Modifiers) -> Option<AppCommand> {
        match_shortcut(k, m, Os::Mac)
    }
    fn oth(k: Key, m: Modifiers) -> Option<AppCommand> {
        match_shortcut(k, m, Os::Other)
    }
    fn plus(a: Modifiers, b: Modifiers) -> Modifiers {
        a | b
    }

    #[test]
    fn mac_table() {
        use AppCommand::*;
        assert_eq!(mac(Key::T, cmd()), Some(NewLocalTab));
        assert_eq!(mac(Key::D, cmd()), Some(SplitRight));
        assert_eq!(mac(Key::D, plus(cmd(), Modifiers::SHIFT)), Some(SplitDown));
        assert_eq!(mac(Key::W, cmd()), Some(ClosePane));
        assert_eq!(mac(Key::W, plus(cmd(), Modifiers::SHIFT)), Some(CloseTab));
        assert_eq!(mac(Key::Num1, cmd()), Some(GotoTab(0)));
        assert_eq!(mac(Key::Num9, cmd()), Some(GotoTab(8)));
        assert_eq!(
            mac(Key::ArrowLeft, plus(cmd(), Modifiers::ALT)),
            Some(Focus(Direction::Left))
        );
        assert_eq!(
            mac(Key::ArrowDown, plus(cmd(), Modifiers::ALT)),
            Some(Focus(Direction::Down))
        );
        assert_eq!(mac(Key::Equals, cmd()), Some(FontBigger));
        assert_eq!(mac(Key::Plus, cmd()), Some(FontBigger));
        assert_eq!(mac(Key::Minus, cmd()), Some(FontSmaller));
        assert_eq!(mac(Key::Num0, cmd()), Some(FontReset));
        assert_eq!(mac(Key::C, cmd()), Some(Copy));
        assert_eq!(mac(Key::V, cmd()), Some(Paste));
        assert_eq!(mac(Key::F, cmd()), Some(Find));
        assert_eq!(mac(Key::K, cmd()), Some(OpenPalette));
        assert_eq!(mac(Key::K, plus(cmd(), Modifiers::SHIFT)), Some(Clear));
        assert_eq!(mac(Key::Comma, cmd()), Some(OpenSettings));
        assert_eq!(mac(Key::T, plus(cmd(), Modifiers::SHIFT)), Some(ReopenTab));
        assert_eq!(
            mac(Key::O, plus(cmd(), Modifiers::SHIFT)),
            Some(ToggleOverview)
        );
        assert_eq!(
            mac(Key::I, plus(cmd(), Modifiers::SHIFT)),
            Some(ToggleInbox)
        );
        assert_eq!(
            mac(Key::ArrowUp, plus(cmd(), Modifiers::SHIFT)),
            Some(PrevPrompt)
        );
        assert_eq!(
            mac(Key::Enter, plus(cmd(), Modifiers::SHIFT)),
            Some(ToggleZoom)
        );
        assert_eq!(mac(Key::Tab, Modifiers::CTRL), Some(NextTab));
        assert_eq!(
            mac(Key::Tab, plus(Modifiers::CTRL, Modifiers::SHIFT)),
            Some(PrevTab)
        );
    }

    #[test]
    fn other_table() {
        use AppCommand::*;
        let cs = plus(ctrl(), Modifiers::SHIFT);
        assert_eq!(oth(Key::T, cs), Some(NewLocalTab));
        assert_eq!(oth(Key::D, cs), Some(SplitRight));
        assert_eq!(oth(Key::E, cs), Some(SplitDown));
        assert_eq!(oth(Key::W, cs), Some(ClosePane));
        assert_eq!(oth(Key::Q, cs), Some(CloseTab));
        assert_eq!(oth(Key::Num1, Modifiers::ALT), Some(GotoTab(0)));
        assert_eq!(oth(Key::Num9, Modifiers::ALT), Some(GotoTab(8)));
        assert_eq!(
            oth(Key::ArrowRight, plus(ctrl(), Modifiers::ALT)),
            Some(Focus(Direction::Right))
        );
        assert_eq!(oth(Key::C, cs), Some(Copy));
        assert_eq!(oth(Key::V, cs), Some(Paste));
        assert_eq!(oth(Key::F, cs), Some(Find));
        assert_eq!(oth(Key::K, cs), Some(Clear));
        assert_eq!(oth(Key::Tab, ctrl()), Some(NextTab));
        assert_eq!(oth(Key::Tab, cs), Some(PrevTab));
        assert_eq!(oth(Key::Equals, cs), Some(FontBigger));
        assert_eq!(oth(Key::Minus, cs), Some(FontSmaller));
        assert_eq!(oth(Key::Num0, cs), Some(FontReset));
        assert_eq!(oth(Key::Enter, cs), Some(ToggleZoom));
        assert_eq!(oth(Key::Comma, ctrl()), Some(OpenSettings));
        assert_eq!(oth(Key::T, plus(cs, Modifiers::ALT)), Some(ReopenTab));
        assert_eq!(oth(Key::O, cs), Some(ToggleOverview));
        assert_eq!(oth(Key::J, cs), Some(ToggleInbox));
        assert_eq!(oth(Key::ArrowDown, cs), Some(NextPrompt));
        // Shift+Insert pastes, as in most terminals.
        assert_eq!(oth(Key::Insert, Modifiers::SHIFT), Some(Paste));
    }

    #[test]
    fn shortcut_table_has_sidebar_explorer_newsession_per_os() {
        use AppCommand::*;
        let cs = plus(ctrl(), Modifiers::SHIFT);
        assert_eq!(mac(Key::B, cmd()), Some(ToggleSidebar));
        assert_eq!(mac(Key::E, cmd()), Some(ToggleExplorer));
        assert_eq!(mac(Key::N, cmd()), Some(NewSession));
        assert_eq!(mac(Key::L, cmd()), Some(QuickConnect));
        assert_eq!(mac(Key::R, plus(cmd(), Modifiers::SHIFT)), Some(Reconnect));
        assert_eq!(oth(Key::S, cs), Some(ToggleSidebar));
        assert_eq!(oth(Key::B, cs), Some(ToggleExplorer));
        assert_eq!(oth(Key::N, cs), Some(NewSession));
        assert_eq!(oth(Key::L, cs), Some(QuickConnect));
        assert_eq!(oth(Key::R, cs), Some(Reconnect));
        // Split down keeps Ctrl+Shift+E.
        assert_eq!(oth(Key::E, cs), Some(SplitDown));
        assert_eq!(label(ToggleSidebar, Os::Other), "Ctrl+Shift+S");
        assert_eq!(label(ToggleSidebar, Os::Mac), "⌘B");
        assert_eq!(label(ToggleZoom, Os::Mac), "⇧⌘↩");
        assert_eq!(label(MoveTabLeft, Os::Mac), "⌥⇧⌘[");
        assert_eq!(label(FontSmaller, Os::Mac), "⌘-");
        assert_eq!(label(NextTab, Os::Mac), "⌃⇥");
    }

    #[test]
    fn toggle_multiexec_shortcut_per_os() {
        assert_eq!(
            mac(Key::M, plus(cmd(), Modifiers::SHIFT)),
            Some(AppCommand::ToggleMultiExec)
        );
        assert_eq!(
            mac(Key::M, cmd()),
            None,
            "Cmd+M stays the macOS minimise key"
        );
        assert_eq!(
            oth(Key::M, plus(ctrl(), Modifiers::SHIFT)),
            Some(AppCommand::ToggleMultiExec)
        );
    }

    #[test]
    fn palette_shortcut_and_command_list() {
        assert_eq!(mac(Key::P, cmd()), Some(AppCommand::OpenPalette));
        assert_eq!(
            oth(Key::P, plus(ctrl(), Modifiers::SHIFT)),
            Some(AppCommand::OpenPalette)
        );
        assert!(!COMMANDS.iter().any(|(c, _)| *c == AppCommand::OpenPalette));
        for (c, l) in COMMANDS {
            assert!(!l.is_empty());
            // Only commands without a key binding have an empty hint.
            assert_eq!(
                label(*c, Os::Mac).is_empty(),
                matches!(
                    *c,
                    AppCommand::ExportOutput
                        | AppCommand::QuickScan
                        | AppCommand::AnalyzeDevice
                        | AppCommand::ShowHome
                        | AppCommand::ToggleHighlight
                        | AppCommand::ToggleTftp
                        | AppCommand::RenameTab
                        | AppCommand::OpenTool(_)
                ),
                "{l}"
            );
        }
    }

    #[test]
    fn ai_panel_shortcut_per_os() {
        assert_eq!(mac(Key::I, cmd()), Some(AppCommand::ToggleAi));
        assert_eq!(
            oth(Key::I, plus(ctrl(), Modifiers::SHIFT)),
            Some(AppCommand::ToggleAi)
        );
        assert_eq!(
            oth(Key::I, ctrl()),
            None,
            "plain Ctrl+I is Tab in terminals"
        );
        assert!(COMMANDS.iter().any(|(c, _)| *c == AppCommand::QuickScan));
        assert!(
            COMMANDS
                .iter()
                .any(|(c, _)| *c == AppCommand::AnalyzeDevice)
        );
    }

    #[test]
    fn workspace_shortcuts_per_os() {
        assert_eq!(
            mac(Key::Num2, plus(cmd(), Modifiers::CTRL)),
            Some(AppCommand::GotoWorkspace(1))
        );
        assert_eq!(
            oth(
                Key::Num1,
                plus(plus(ctrl(), Modifiers::ALT), Modifiers::SHIFT)
            ),
            Some(AppCommand::GotoWorkspace(0))
        );
        // Ctrl+Alt alone (AltGr on Windows) stays with the shell.
        assert_eq!(oth(Key::Num1, plus(ctrl(), Modifiers::ALT)), None);
    }

    #[test]
    fn shortcut_table_tab_moves() {
        let mas = plus(plus(cmd(), Modifiers::ALT), Modifiers::SHIFT);
        assert_eq!(mac(Key::OpenBracket, mas), Some(AppCommand::MoveTabLeft));
        assert_eq!(mac(Key::CloseBracket, mas), Some(AppCommand::MoveTabRight));
        let cs = plus(ctrl(), Modifiers::SHIFT);
        assert_eq!(oth(Key::PageUp, cs), Some(AppCommand::MoveTabLeft));
        assert_eq!(oth(Key::PageDown, cs), Some(AppCommand::MoveTabRight));
    }

    #[test]
    fn shifted_digit_falls_back_to_the_physical_key() {
        // US layout: Ctrl+Alt+Shift+1 arrives as logical "!" with physical 1.
        let cas = plus(plus(ctrl(), Modifiers::ALT), Modifiers::SHIFT);
        assert_eq!(
            match_event(Key::Exclamationmark, Some(Key::Num1), cas, Os::Other),
            Some(AppCommand::GotoWorkspace(0))
        );
        // Letters never fall back (AZERTY: logical A on physical Q = close tab).
        assert_eq!(
            match_event(
                Key::A,
                Some(Key::Q),
                plus(ctrl(), Modifiers::SHIFT),
                Os::Other
            ),
            None
        );
        // The logical key wins when it matches on its own.
        assert_eq!(
            match_event(
                Key::D,
                Some(Key::Q),
                plus(ctrl(), Modifiers::SHIFT),
                Os::Other
            ),
            Some(AppCommand::SplitRight)
        );
    }

    #[test]
    fn bare_ctrl_letters_go_to_shell() {
        for k in letters() {
            assert_eq!(oth(k, ctrl()), None, "Other: Ctrl+{k:?}");
            assert_eq!(mac(k, Modifiers::CTRL), None, "Mac: Ctrl+{k:?}");
        }
    }

    #[test]
    fn plain_and_alt_letters_go_to_shell() {
        for k in letters() {
            assert_eq!(oth(k, N), None);
            assert_eq!(oth(k, Modifiers::ALT), None);
            assert_eq!(mac(k, Modifiers::ALT), None);
        }
    }

    fn letters() -> Vec<Key> {
        (b'A'..=b'Z')
            .map(|c| Key::from_name(&(c as char).to_string()).unwrap())
            .collect()
    }
}
