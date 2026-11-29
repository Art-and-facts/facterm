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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shortcuts::AppCommand;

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
