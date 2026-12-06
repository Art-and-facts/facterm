//! The icon rail on the left: Hosts, Files, TFTP, AI, Agent activity, Settings.

use crate::shortcuts::{AppCommand, Os, label};
use crate::theme::{RADIUS_S, Tokens};
use crate::ui::{icons, kit};
use egui::{CornerRadius, Rect, Sense, vec2};

pub const WIDTH: f32 = 52.0;
const ITEM: f32 = 38.0;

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

/// Draws one item; returns true when clicked.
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
    let hovered = enabled && resp.hovered();
    let k = ui
        .ctx()
        .animate_bool_with_time(resp.id.with("h"), hovered, 0.12);
    let p = ui.painter();
    if selected {
        p.rect_filled(rect, CornerRadius::same(RADIUS_S + 2), t.selected());
        icons::paint_fill(p, center, icon, 19.0, t.accent);
    } else {
        if k > 0.0 {
            p.rect_filled(
                rect,
                CornerRadius::same(RADIUS_S + 2),
                t.hover.gamma_multiply(k),
            );
        }
        icons::paint(
            p,
            center,
            icon,
            19.0,
            kit::icon_color(false, hovered, enabled, t),
        );
    }
    resp
}

pub fn show(ui: &mut egui::Ui, v: &View, t: &Tokens, os: Os) -> Option<Item> {
    let full = ui.max_rect();
    ui.painter().rect_filled(full, 0.0, t.rail);
    let x = full.center().x;
    let mut y = full.top() + 8.0 + ITEM / 2.0;
    let mut out = None;
    let mut add = |ui: &mut egui::Ui, y: f32, it: Item, icon, text: &str, sel, enabled| {
        let r = item(ui, egui::pos2(x, y), icon, text, sel, enabled, t);
        let r = r.on_hover_text(tip(text, item_command(it), os));
        if r.clicked() {
            out = Some(it);
        }
    };
    add(
        ui,
        y,
        Item::Hosts,
        icons::HARD_DRIVES,
        "Hosts",
        v.home,
        true,
    );
    y += ITEM + 6.0;
    add(
        ui,
        y,
        Item::Files,
        icons::FOLDER_SIMPLE,
        "Files",
        v.files_on && !v.home,
        v.files_ok && !v.home,
    );
    y += ITEM + 6.0;
    add(
        ui,
        y,
        Item::Tftp,
        icons::ARROWS_DOWN_UP,
        "TFTP server",
        v.tftp_open,
        true,
    );
    if v.tftp_running {
        ui.painter()
            .circle_filled(egui::pos2(x + 11.0, y - 11.0), 3.5, t.success);
    }
    y += ITEM + 6.0;
    for tool in &v.tools {
        let (icon, text) = tool_face(*tool);
        add(
            ui,
            y,
            Item::Tool(*tool),
            icon,
            text,
            v.tools_open.contains(tool),
            true,
        );
        if *tool == crate::shortcuts::Tool::Tunnels && v.tunnels_active > 0 {
            ui.painter()
                .circle_filled(egui::pos2(x + 11.0, y - 11.0), 3.5, t.success);
        }
        y += ITEM + 6.0;
    }
    add(
        ui,
        y,
        Item::Ai,
        icons::SPARKLE,
        "AI assistant",
        v.ai_on,
        true,
    );
    if let Some(pending) = v.agent {
        y += ITEM + 6.0;
        add(
            ui,
            y,
            Item::Agent,
            icons::ROBOT,
            "Agent activity",
            false,
            true,
        );
        if pending > 0 {
            kit::badge(ui.painter(), egui::pos2(x + 11.0, y - 11.0), pending, t);
        }
    }
    let bottom = full.bottom() - 8.0 - ITEM / 2.0;
    add(
        ui,
        bottom,
        Item::Settings,
        icons::GEAR,
        "Settings",
        v.settings_open,
        true,
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shortcuts::AppCommand;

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
