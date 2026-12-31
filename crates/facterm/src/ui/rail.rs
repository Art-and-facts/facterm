//! The icon rail on the left: Hosts, Files, TFTP, AI, Agent activity, Settings.

use crate::shortcuts::{AppCommand, Os, label};
use crate::theme::{RADIUS_S, Tokens};
use crate::ui::{icons, kit};
use egui::{CornerRadius, Rect, Sense, vec2};

pub const WIDTH: f32 = 48.0;
const ITEM: f32 = 34.0;
/// Distance between two items when there is room.
const PITCH: f32 = 39.0;

/// Distance between item centres so that `n` of them and the settings button
/// fit in `height` (small windows pack them tighter instead of overlapping).
fn pitch(height: f32, n: usize) -> f32 {
    ((height - 16.0 - ITEM) / n.max(1) as f32).min(PITCH)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Item {
    Hosts,
    Files,
    Tftp,
    Tool(crate::shortcuts::Tool),
    Ai,
    Agent,
    Settings,
}

pub struct View {
    pub home: bool,
    pub files_on: bool,
    /// The focused pane has a filesystem (or the explorer is open).
    pub files_ok: bool,
    pub tftp_running: bool,
    pub tftp_open: bool,
    pub ai_on: bool,
    pub settings_open: bool,
    /// Tool windows open now.
    pub tools_open: Vec<crate::shortcuts::Tool>,
    /// Tool windows to show in the rail (implemented ones).
    pub tools: Vec<crate::shortcuts::Tool>,
    /// Active tunnel count (dot on the Tunnels item).
    pub tunnels_active: usize,
    /// None hides the item; Some(pending requests) shows it.
    pub agent: Option<usize>,
}

/// The app command a rail item runs (Agent opens the activity window).
pub fn item_command(item: Item) -> Option<AppCommand> {
    match item {
        Item::Hosts => Some(AppCommand::ShowHome),
        Item::Files => Some(AppCommand::ToggleExplorer),
        Item::Tftp => Some(AppCommand::ToggleTftp),
        Item::Tool(t) => Some(AppCommand::OpenTool(t)),
        Item::Ai => Some(AppCommand::ToggleAi),
        Item::Settings => Some(AppCommand::OpenSettings),
        Item::Agent => None,
    }
}

/// Icon and label of a tool window.
pub fn tool_face(tool: crate::shortcuts::Tool) -> (char, &'static str) {
    use crate::shortcuts::Tool;
    match tool {
        Tool::Tunnels => (icons::ARROWS_LR, "Tunnels"),
        Tool::NetTools => (icons::NETWORK, "Network tools"),
        Tool::Monitoring => (icons::CHART_LINE, "Monitoring"),
        Tool::Automation => (icons::CODE, "Snippets and automation"),
        Tool::Backups => (icons::GIT_DIFF, "Configuration backups"),
        Tool::Import => (icons::IMPORT, "Import sessions"),
        Tool::Security => (icons::LOCK_KEY, "Security center"),
    }
}

fn tip(text: &str, cmd: Option<AppCommand>, os: Os) -> String {
    match cmd.map(|c| label(c, os)).filter(|l| !l.is_empty()) {
        Some(l) => format!("{text}  ({l})"),
        None => text.to_string(),
    }
}

/// Draws one item.
fn item(
    ui: &mut egui::Ui,
    center: egui::Pos2,
    icon: char,
    text: &str,
    selected: bool,
    enabled: bool,
    t: &Tokens,
) -> egui::Response {
    let rect = Rect::from_center_size(center, vec2(ITEM, ITEM));
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let resp = ui.interact(rect, ui.scope_id().with(("rail", text)), sense);
    kit::name(&resp, text);
    let hovered = enabled && resp.hovered();
    let k = ui
        .ctx()
        .animate_bool_with_time(resp.id.with("h"), hovered, kit::anim_time(ui.ctx()));
    let p = ui.painter();
    let radius = CornerRadius::same(RADIUS_S + 2);
    if selected {
        p.rect_filled(rect, radius, t.selected());
        icons::paint_fill(p, center, icon, 18.0, t.accent);
    } else {
        if k > 0.0 {
            p.rect_filled(rect, radius, t.selected().gamma_multiply(k * 0.7));
        }
        icons::paint(
            p,
            center,
            icon,
            18.0,
            kit::icon_color(false, hovered, enabled, t),
        );
    }
    resp
}

pub fn show(ui: &mut egui::Ui, v: &View, t: &Tokens, os: Os) -> Option<Item> {
    use crate::shortcuts::Tool;
    let full = ui.max_rect();
    let mut items: Vec<(Item, char, &str, bool, bool)> = vec![
        (Item::Hosts, icons::HARD_DRIVES, "Hosts", v.home, true),
        (
            Item::Files,
            icons::FOLDER_SIMPLE,
            "Files",
            v.files_on && !v.home,
            v.files_ok && !v.home,
        ),
        (
            Item::Tftp,
            icons::ARROWS_DOWN_UP,
            "TFTP server",
            v.tftp_open,
            true,
        ),
    ];
    for tool in &v.tools {
        let (icon, text) = tool_face(*tool);
        items.push((
            Item::Tool(*tool),
            icon,
            text,
            v.tools_open.contains(tool),
            true,
        ));
    }
    items.push((Item::Ai, icons::SPARKLE, "AI assistant", v.ai_on, true));
    if v.agent.is_some() {
        items.push((Item::Agent, icons::ROBOT, "Agent activity", false, true));
    }

    let x = full.center().x;
    let step = pitch(full.height(), items.len());
    let mut y = full.top() + 4.0 + ITEM / 2.0;
    let mut out = None;
    for (it, icon, text, selected, enabled) in items {
        let at = egui::pos2(x, y);
        let r = item(ui, at, icon, text, selected, enabled, t);
        let tip = if enabled {
            tip(text, item_command(it), os)
        } else {
            "Files: open a session that has them (SSH or local)".into()
        };
        if r.on_hover_text(tip).clicked() {
            out = Some(it);
        }
        let mark = at + vec2(10.0, -10.0);
        let running = match it {
            Item::Tftp => v.tftp_running,
            Item::Tool(Tool::Tunnels) => v.tunnels_active > 0,
            _ => false,
        };
        if running {
            // Ringed in the ground's colour so it reads over the icon.
            ui.painter().circle_filled(mark, 5.0, t.window);
            ui.painter().circle_filled(mark, 3.5, t.success);
        }
        if it == Item::Agent
            && let Some(pending) = v.agent.filter(|n| *n > 0)
        {
            kit::badge(ui.painter(), mark, pending, t);
        }
        y += step;
    }
    let bottom = egui::pos2(x, full.bottom() - 6.0 - ITEM / 2.0);
    let r = item(
        ui,
        bottom,
        icons::GEAR,
        "Settings",
        v.settings_open,
        true,
        t,
    );
    if r.on_hover_text(tip("Settings", item_command(Item::Settings), os))
        .clicked()
    {
        out = Some(Item::Settings);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shortcuts::AppCommand;

    #[test]
    fn items_never_reach_the_settings_button() {
        for height in [440.0, 496.0, 860.0] {
            let step = pitch(height, 12);
            let last = 4.0 + ITEM / 2.0 + 11.0 * step + ITEM / 2.0;
            let settings = height - 6.0 - ITEM;
            assert!(last <= settings, "{height}: {last} over {settings}");
        }
        assert_eq!(pitch(2000.0, 12), PITCH);
    }

    #[test]
    fn item_command_map() {
        assert_eq!(item_command(Item::Hosts), Some(AppCommand::ShowHome));
        assert_eq!(item_command(Item::Files), Some(AppCommand::ToggleExplorer));
        assert_eq!(item_command(Item::Tftp), Some(AppCommand::ToggleTftp));
        assert_eq!(item_command(Item::Ai), Some(AppCommand::ToggleAi));
        assert_eq!(item_command(Item::Settings), Some(AppCommand::OpenSettings));
        assert_eq!(item_command(Item::Agent), None);
    }
}
