//! The tab strip: Home, the workspace switcher, terminal tabs, the new-tab
//! button and the terminal actions. On macOS it is the title-bar row.

use crate::shortcuts::{AppCommand, Os, label};
use crate::theme::{RADIUS_S, Tokens};
use crate::ui::session_dialog::FormKind;
use crate::ui::{icons, kit};
use egui::{Align2, CornerRadius, FontFamily, FontId, Rect, Sense, vec2};

pub enum TabBarAction {
    Select(usize),
    Close(usize),
    /// The `+` button: a new local terminal.
    New,
    /// The `+` menu: a new session of this kind (Local opens a local tab).
    NewKind(FormKind),
    Home,
    /// Show or hide the sessions sidebar.
    ToggleSidebar,
    Terminal(TermAction),
    /// A sidebar session dropped on the strip.
    DropSession(String),
    SwitchWorkspace(usize),
    AgentAccess(facterm_core::workspace::AgentAccess),
    ToggleAgentRaw,
    Duplicate(usize),
    Reconnect(usize),
    CloseOthers(usize),
    CloseRight(usize),
    Move {
        from: usize,
        to: usize,
    },
    NewWorkspace,
    RenameWorkspace,
    CloseWorkspace,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TermAction {
    SplitRight,
    SplitDown,
    MultiExec,
    Highlight,
    Find,
}

/// Payload while a tab is dragged (its index).
#[derive(Debug, Clone, Copy)]
pub struct TabDrag(pub usize);

pub struct TabInfo {
    pub title: String,
    pub type_label: &'static str,
    pub kind_icon: char,
    pub status: crate::session::PaneStatus,
    /// Panes beyond the first.
    pub extra: usize,
    pub color: Option<facterm_core::profile::TagColor>,
    /// MultiExec typing reaches a pane in this tab.
    pub multi: bool,
}

pub struct TermState {
    pub multiexec_on: bool,
    pub highlight_on: bool,
    pub find_on: bool,
}

pub struct StripView<'a> {
    pub tabs: &'a [TabInfo],
    pub active: usize,
    pub home: bool,
    pub workspaces: &'a [String],
    pub active_ws: usize,
    pub agent: (facterm_core::workspace::AgentAccess, bool),
    /// Agent requests waiting for approval, per workspace.
    pub pending: &'a [usize],
    /// Shown when a terminal tab is active.
    pub term: Option<TermState>,
    /// Room kept free on the left (macOS traffic lights).
    pub inset: f32,
    /// Whether the sessions sidebar is open; `None` when it can't be (Home).
    pub sidebar: Option<bool>,
}

const MAX_TAB_W: f32 = 220.0;
const MIN_TAB_W: f32 = 96.0;

/// A workspace name with its count of agent requests waiting for approval.
pub fn with_badge(name: &str, pending: usize) -> String {
    if pending == 0 {
        name.to_string()
    } else {
        format!("{name} ●{pending}")
    }
}

/// Width of each tab for `n` tabs in `available` points, and whether the
/// tabs must scroll (they shrink to a minimum first).
pub fn tab_widths(available: f32, n: usize) -> (f32, bool) {
    if n == 0 {
        return (MAX_TAB_W, false);
    }
    let each = (available / n as f32).floor();
    if each < MIN_TAB_W {
        (MIN_TAB_W, true)
    } else {
        (each.min(MAX_TAB_W), false)
    }
}

/// The Home button and the sidebar toggle at the start of the strip.
pub fn lead_rects(bar: Rect, inset: f32) -> (Rect, Rect) {
    let pill_h = (bar.height() - 10.0).min(28.0);
    let x = bar.left() + inset + 6.0;
    let home = Rect::from_center_size(egui::pos2(x + 16.0, bar.center().y), vec2(32.0, pill_h));
    let side = home.translate(vec2(home.width() + 2.0, 0.0));
    (home, side)
}

/// What the strip last scrolled into view for: the active tab, the tab
/// count and the visible width. `None` on Home (no tab is active).
type ScrollKey = Option<(usize, usize, i32)>;

fn scroll_key(home: bool, active: usize, n: usize, width: f32) -> ScrollKey {
    (!home).then_some((active, n, width.round() as i32))
}

/// Whether to scroll the active tab into view this frame.
fn should_reveal(prev: Option<ScrollKey>, key: ScrollKey, pending: bool) -> bool {
    prev != Some(key) || pending
}

fn tip(text: &str, cmd: AppCommand, os: Os) -> String {
    let l = label(cmd, os);
    if l.is_empty() {
        text.to_string()
    } else {
        format!("{text}  ({l})")
    }
}

fn elide(ui: &egui::Ui, s: &str, font: &FontId, max: f32) -> String {
    crate::ui::sidebar::elide(ui, s, font, max)
}

pub fn show(ui: &mut egui::Ui, v: &StripView, t: &Tokens, os: Os) -> Option<TabBarAction> {
    let mut action = None;
    let bar = ui.max_rect();
    ui.painter().rect_filled(bar, 0.0, t.rail);
    let bar_resp = ui.interact(bar, ui.scope_id().with("strip-drop"), Sense::hover());
    if let Some(d) = bar_resp.dnd_release_payload::<crate::ui::sidebar::SessionDrag>() {
        action = Some(TabBarAction::DropSession(d.0.clone()));
    }
    let cy = bar.center().y;
    let pill_h = (bar.height() - 10.0).min(28.0);
    let (home_rect, side_rect) = lead_rects(bar, v.inset);

    // Home.
    let home_resp = ui.interact(home_rect, ui.scope_id().with("home"), Sense::click());
    if v.home {
        ui.painter()
            .rect_filled(home_rect, CornerRadius::same(RADIUS_S), t.selected());
        icons::paint_fill(
            ui.painter(),
            home_rect.center(),
            icons::HOUSE,
            16.0,
            t.accent,
        );
    } else {
        if home_resp.hovered() {
            ui.painter()
                .rect_filled(home_rect, CornerRadius::same(RADIUS_S), t.hover);
        }
        let c = kit::icon_color(false, home_resp.hovered(), true, t);
        icons::paint(ui.painter(), home_rect.center(), icons::HOUSE, 16.0, c);
    }
    if home_resp.on_hover_text("Hosts").clicked() {
        action = Some(TabBarAction::Home);
    }
    let mut x = home_rect.right() + 6.0;

    // Sidebar toggle (not on Home, which lists the hosts itself).
    if let Some(open) = v.sidebar {
        let resp = ui.interact(side_rect, ui.scope_id().with("sidebar"), Sense::click());
        kit::paint_icon_button(ui, side_rect, &resp, icons::SIDEBAR, false, true, t);
        let text = if open { "Hide sidebar" } else { "Show sidebar" };
        if resp
            .on_hover_text(tip(text, AppCommand::ToggleSidebar, os))
            .clicked()
        {
            action = Some(TabBarAction::ToggleSidebar);
        }
        x = side_rect.right() + 6.0;
    }

    // Workspace switcher.
    let total_pending: usize = v.pending.iter().sum();
    let ws_name = v.workspaces.get(v.active_ws).cloned().unwrap_or_default();
    let ws_font = FontId::new(
        12.0,
        FontFamily::Name(crate::fonts::FAMILY_UI_MEDIUM.into()),
    );
    let name_w = ui
        .fonts_mut(|f| {
            f.layout_no_wrap(ws_name.clone(), ws_font.clone(), t.text)
                .size()
                .x
        })
        .min(140.0);
    let badge_w = if total_pending > 0 { 20.0 } else { 0.0 };
    let ws_rect = Rect::from_min_size(
        egui::pos2(x, cy - pill_h / 2.0),
        vec2(name_w + 32.0 + badge_w, pill_h),
    );
    let ws_resp = ui.interact(ws_rect, ui.scope_id().with("ws-switch"), Sense::click());
    ui.painter().rect_filled(
        ws_rect,
        CornerRadius::same(RADIUS_S),
        if ws_resp.hovered() { t.hover } else { t.field },
    );
    ui.painter().text(
        ws_rect.left_center() + vec2(10.0, 0.0),
        Align2::LEFT_CENTER,
        elide(ui, &ws_name, &ws_font, 140.0),
        ws_font,
        t.text,
    );
    if total_pending > 0 {
        kit::badge(
            ui.painter(),
            ws_rect.right_center() - vec2(30.0, 0.0),
            total_pending,
            t,
        );
    }
    icons::paint(
        ui.painter(),
        ws_rect.right_center() - vec2(11.0, 0.0),
        icons::CARET_DOWN,
        11.0,
        t.text_dim,
    );
    egui::Popup::menu(&ws_resp).show(|ui| {
        ui.set_min_width(220.0);
        for (i, name) in v.workspaces.iter().enumerate() {
            let label = with_badge(name, v.pending.get(i).copied().unwrap_or(0));
            let icon = if i == v.active_ws {
                Some(icons::CHECK_CIRCLE)
            } else {
                None
            };
            if kit::menu_item(ui, icon, &label, None, t).clicked() {
                action = Some(TabBarAction::SwitchWorkspace(i));
            }
        }
        ui.separator();
        if kit::menu_item(ui, Some(icons::PLUS), "New workspace…", None, t).clicked() {
            action = Some(TabBarAction::NewWorkspace);
        }
        if kit::menu_item(ui, Some(icons::PENCIL), "Rename…", None, t).clicked() {
            action = Some(TabBarAction::RenameWorkspace);
        }
        ui.menu_button("Agent access", |ui| {
            use facterm_core::workspace::AgentAccess as A;
            for (l, label, tip) in [
                (A::Off, "Off", "Agents cannot see this workspace"),
                (
                    A::ReadOnly,
                    "Read-only",
                    "Agents can list panes and read output",
                ),
                (
                    A::Approve,
                    "Approve each command",
                    "Agents ask; you Allow or Deny in the pane",
                ),
                (
                    A::Full,
                    "Full control",
                    "Agents type without asking (logged)",
                ),
            ] {
                if ui
                    .selectable_label(v.agent.0 == l, label)
                    .on_hover_text(tip)
                    .clicked()
                {
                    action = Some(TabBarAction::AgentAccess(l));
                    ui.close();
                }
            }
            ui.separator();
            let mut raw = v.agent.1;
            if ui
                .checkbox(&mut raw, "Send raw output to agents")
                .on_hover_text("Off: agents read output redacted like the AI panel (IPs, secrets)")
                .clicked()
            {
                action = Some(TabBarAction::ToggleAgentRaw);
            }
        });
        ui.separator();
        if ui
            .add(
                egui::Button::new(egui::RichText::new("Close workspace…").color(t.danger))
                    .frame(false),
            )
            .clicked()
        {
            action = Some(TabBarAction::CloseWorkspace);
        }
    });
    let _ = ws_resp
        .on_hover_text("Workspace: a named set of tabs. Sessions keep running when you switch.");
    x = ws_rect.right() + 8.0;

    // Right side: terminal actions.
    let mut right = bar.right() - 6.0;
    if let Some(term) = &v.term {
        let items = [
            (
                TermAction::Find,
                icons::SEARCH,
                "Find in terminal",
                term.find_on,
                AppCommand::Find,
            ),
            (
                TermAction::Highlight,
                icons::HIGHLIGHTER,
                "Highlight keywords",
                term.highlight_on,
                AppCommand::ToggleHighlight,
            ),
            (
                TermAction::MultiExec,
                icons::BROADCAST,
                "MultiExec: type into every pane",
                term.multiexec_on,
                AppCommand::ToggleMultiExec,
            ),
            (
                TermAction::SplitDown,
                icons::SPLIT_V,
                "Split down",
                false,
                AppCommand::SplitDown,
            ),
            (
                TermAction::SplitRight,
                icons::SPLIT_H,
                "Split right",
                false,
                AppCommand::SplitRight,
            ),
        ];
        for (a, icon, text, on, cmd) in items {
            let r = Rect::from_center_size(egui::pos2(right - 14.0, cy), vec2(28.0, 28.0));
            let resp = ui.interact(r, ui.scope_id().with(("term", text)), Sense::click());
            if a == TermAction::MultiExec && on {
                ui.painter().rect_filled(
                    r,
                    CornerRadius::same(RADIUS_S),
                    t.multiexec.gamma_multiply(0.18),
                );
                icons::paint(ui.painter(), r.center(), icon, 16.0, t.multiexec);
            } else {
                kit::paint_icon_button(ui, r, &resp, icon, on, true, t);
            }
            if resp.on_hover_text(tip(text, cmd, os)).clicked() {
                action = Some(TabBarAction::Terminal(a));
            }
            right -= 30.0;
        }
        right -= 6.0;
    }

    // `+` and its kind menu, right after the tabs.
    let plus_w = 28.0 + 18.0;
    let avail = (right - x - plus_w - 40.0).max(MIN_TAB_W);
    let (w, scroll) = tab_widths(avail, v.tabs.len());
    let tabs_w = if scroll {
        avail
    } else {
        w * v.tabs.len() as f32
    };
    let tabs_rect = Rect::from_min_size(egui::pos2(x, bar.top()), vec2(tabs_w, bar.height()));
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(tabs_rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    egui::ScrollArea::horizontal()
        .id_salt("tab-scroll")
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .show(&mut child, |ui| {
            let total = w * v.tabs.len() as f32;
            let (area, _) = ui.allocate_exact_size(vec2(total, bar.height()), Sense::hover());
            // Scroll the active tab into view when it, the tab count or
            // the strip's width changes.
            let seen_id = ui.scope_id().with("seen-active");
            let target = scroll_key(v.home, v.active, v.tabs.len(), tabs_w);
            let pending_id = ui.scope_id().with("scroll-pending");
            let changed = ui.data_mut(|d| {
                let prev = d.get_temp::<ScrollKey>(seen_id);
                d.insert_temp(seen_id, target);
                let pending = d.get_temp::<bool>(pending_id).unwrap_or(false);
                let changed = should_reveal(prev, target, pending);
                d.insert_temp(pending_id, changed);
                changed
            });
            let clip = ui.clip_rect();
            for (i, tab) in v.tabs.iter().enumerate() {
                let rect = Rect::from_min_size(
                    egui::pos2(area.left() + i as f32 * w, cy - pill_h / 2.0),
                    vec2(w - 4.0, pill_h),
                );
                if changed && target.is_some_and(|(a, _, _)| a == i) {
                    if clip.contains_rect(rect) {
                        ui.data_mut(|d| d.insert_temp(pending_id, false));
                    } else {
                        ui.scroll_to_rect(rect, Some(egui::Align::Center));
                        ui.ctx().request_repaint();
                    }
                }
                if let Some(a) =
                    draw_tab(ui, i, tab, rect, !v.home && i == v.active, v.tabs.len(), t)
                {
                    action = Some(a);
                }
            }
        });
    x = tabs_rect.right() + 2.0;
    let plus = Rect::from_min_size(egui::pos2(x, cy - 14.0), vec2(28.0, 28.0));
    let plus_resp = ui.interact(plus, ui.scope_id().with("tab-new"), Sense::click());
    kit::paint_icon_button(ui, plus, &plus_resp, icons::PLUS, false, true, t);
    if plus_resp
        .on_hover_text(tip("New local terminal", AppCommand::NewLocalTab, os))
        .clicked()
    {
        action = Some(TabBarAction::New);
    }
    let caret = Rect::from_min_size(egui::pos2(plus.right(), cy - 14.0), vec2(18.0, 28.0));
    let caret_resp = ui.interact(caret, ui.scope_id().with("tab-new-kind"), Sense::click());
    kit::paint_icon_button(ui, caret, &caret_resp, icons::CARET_DOWN, false, true, t);
    egui::Popup::menu(&caret_resp).show(|ui| {
        ui.set_min_width(200.0);
        for (k, icon, text) in [
            (FormKind::Ssh, icons::HARD_DRIVE, "New SSH session…"),
            (FormKind::Telnet, icons::PLUGS, "New Telnet session…"),
            (FormKind::Serial, icons::USB, "New serial session…"),
            (FormKind::Sim, icons::FLASK, "New simulated device…"),
            (FormKind::Local, icons::TERMINAL, "New local terminal"),
        ] {
            if kit::menu_item(ui, Some(icon), text, None, t).clicked() {
                action = Some(TabBarAction::NewKind(k));
            }
        }
    });
    let _ = caret_resp.on_hover_text("New session…");

    // Empty space drags the window (macOS).
    let drag = Rect::from_min_max(
        egui::pos2(caret.right() + 4.0, bar.top()),
        egui::pos2(right, bar.bottom()),
    );
    if drag.width() > 8.0 {
        crate::ui::chrome::drag_region(ui, drag, os);
    }
    if v.inset > 0.0 {
        let left = Rect::from_min_max(
            bar.left_top(),
            egui::pos2(bar.left() + v.inset, bar.bottom()),
        );
        crate::ui::chrome::drag_region_id(ui, left, os, "inset-drag");
    }
    action
}

fn draw_tab(
    ui: &mut egui::Ui,
    i: usize,
    tab: &TabInfo,
    rect: Rect,
    selected: bool,
    n: usize,
    t: &Tokens,
) -> Option<TabBarAction> {
    let mut action = None;
    let id = ui.scope_id().with(("tab", i));
    let resp = ui.interact(rect, id, Sense::click_and_drag());
    let resp = resp.on_hover_text(if tab.multi {
        format!("{} · {} · MultiExec on", tab.title, tab.type_label)
    } else {
        format!("{} · {}", tab.title, tab.type_label)
    });
    resp.dnd_set_drag_payload(TabDrag(i));
    if let Some(d) = resp.dnd_hover_payload::<TabDrag>()
        && d.0 != i
    {
        ui.painter().rect_filled(
            Rect::from_min_size(rect.left_top() - vec2(3.0, 0.0), vec2(2.0, rect.height())),
            1.0,
            t.accent,
        );
    }
    if let Some(d) = resp.dnd_release_payload::<TabDrag>()
        && d.0 != i
    {
        action = Some(TabBarAction::Move { from: d.0, to: i });
    }
    resp.context_menu(|ui| {
        if kit::menu_item(ui, Some(icons::COPY), "Duplicate in new tab", None, t).clicked() {
            action = Some(TabBarAction::Duplicate(i));
        }
        if kit::menu_item(ui, Some(icons::REFRESH), "Reconnect", None, t).clicked() {
            action = Some(TabBarAction::Reconnect(i));
        }
        ui.separator();
        if kit::menu_item(ui, Some(icons::X), "Close tab", None, t).clicked() {
            action = Some(TabBarAction::Close(i));
        }
        if n > 1 && kit::menu_item(ui, None, "Close other tabs", None, t).clicked() {
            action = Some(TabBarAction::CloseOthers(i));
        }
        if i + 1 < n && kit::menu_item(ui, None, "Close tabs to the right", None, t).clicked() {
            action = Some(TabBarAction::CloseRight(i));
        }
    });
    // `hovered()` turns false while the pointer is over the close button (it
    // is the top widget then), which made the button vanish on inactive tabs.
    let hovered = resp.hovered() || resp.contains_pointer();
    let p = ui.painter();
    if selected {
        p.rect_filled(rect, CornerRadius::same(RADIUS_S), t.surface);
    } else if hovered {
        p.rect_filled(
            rect,
            CornerRadius::same(RADIUS_S),
            t.hover.gamma_multiply(0.7),
        );
    }
    if tab.multi {
        p.rect_filled(
            Rect::from_min_size(
                rect.left_bottom() - vec2(-8.0, 2.0),
                vec2(rect.width() - 16.0, 2.0),
            ),
            1.0,
            t.multiexec,
        );
    } else if let Some(c) = tab.color {
        let [r, g, b] = c.rgb();
        p.rect_filled(
            Rect::from_min_size(
                rect.left_bottom() - vec2(-8.0, 2.0),
                vec2(rect.width() - 16.0, 2.0),
            ),
            1.0,
            egui::Color32::from_rgb(r, g, b),
        );
    }
    let fg = if selected { t.text } else { t.text_dim };
    icons::paint(
        p,
        rect.left_center() + vec2(14.0, 0.0),
        tab.kind_icon,
        14.0,
        fg,
    );
    let show_close = selected || hovered;
    let right_pad = if show_close { 26.0 } else { 10.0 };
    // Status dot and pane count, right-aligned before the close button.
    let mut rx = rect.right() - right_pad;
    kit::status_dot(
        p,
        egui::pos2(rx - 3.0, rect.center().y),
        Some(&tab.status),
        t,
    );
    rx -= 12.0;
    let small = FontId::new(10.5, FontFamily::Proportional);
    if tab.extra > 0 {
        let g = p.layout_no_wrap(format!("+{}", tab.extra), small, t.text_dim);
        let gw = g.size().x;
        p.galley(
            egui::pos2(rx - gw, rect.center().y - g.size().y / 2.0),
            g,
            t.text_dim,
        );
        rx -= gw + 6.0;
    }
    let font = if selected {
        FontId::new(
            12.5,
            FontFamily::Name(crate::fonts::FAMILY_UI_MEDIUM.into()),
        )
    } else {
        FontId::new(12.5, FontFamily::Proportional)
    };
    let title_x = rect.left() + 28.0;
    let title = elide(ui, &tab.title, &font, (rx - title_x - 4.0).max(10.0));
    ui.painter().text(
        egui::pos2(title_x, rect.center().y),
        Align2::LEFT_CENTER,
        title,
        font,
        fg,
    );
    if show_close {
        let close = Rect::from_center_size(rect.right_center() - vec2(13.0, 0.0), vec2(18.0, 18.0));
        let close_resp = ui.interact(close, id.with("x"), Sense::click());
        if close_resp.hovered() {
            ui.painter()
                .rect_filled(close, CornerRadius::same(4), t.hover);
        }
        icons::paint(ui.painter(), close.center(), icons::X, 11.0, fg);
        if close_resp.clicked() {
            action = Some(TabBarAction::Close(i));
        }
    }
    if action.is_none() {
        if resp.middle_clicked() {
            action = Some(TabBarAction::Close(i));
        } else if resp.clicked() {
            action = Some(TabBarAction::Select(i));
        }
    }
    action
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_widths_shrink_then_scroll() {
        assert_eq!(tab_widths(2000.0, 5), (220.0, false));
        assert_eq!(tab_widths(900.0, 6), (150.0, false));
        assert_eq!(tab_widths(900.0, 12), (96.0, true));
        assert_eq!(tab_widths(900.0, 0), (220.0, false));
    }

    #[test]
    fn workspace_badge() {
        assert_eq!(with_badge("Lab", 0), "Lab");
        assert_eq!(with_badge("Lab", 2), "Lab ●2");
    }

    fn strip(home: bool, sidebar: Option<bool>) -> Vec<Option<&'static str>> {
        let bar = Rect::from_min_size(egui::pos2(0.0, 0.0), vec2(1000.0, 38.0));
        let (_, side) = lead_rects(bar, 78.0);
        let workspaces = vec!["Default".to_string()];
        crate::ui::test_util::click_at(bar, side.center(), |ui| {
            let v = StripView {
                tabs: &[],
                active: 0,
                home,
                workspaces: &workspaces,
                active_ws: 0,
                agent: (facterm_core::workspace::AgentAccess::Off, false),
                pending: &[0],
                term: None,
                inset: 78.0,
                sidebar,
            };
            show(ui, &v, &crate::theme::DARK, Os::Mac).map(|a| match a {
                TabBarAction::ToggleSidebar => "toggle",
                _ => "other",
            })
        })
    }

    #[test]
    fn sidebar_button_toggles_the_sidebar() {
        assert!(strip(false, Some(true)).contains(&Some("toggle")));
        assert!(strip(false, Some(false)).contains(&Some("toggle")));
    }

    #[test]
    fn no_sidebar_button_without_a_sidebar() {
        assert!(!strip(true, None).contains(&Some("toggle")));
    }

    #[test]
    fn active_tab_is_revealed_again_when_the_strip_narrows() {
        let wide = scroll_key(false, 7, 8, 900.0);
        let narrow = scroll_key(false, 7, 8, 715.0);
        assert!(should_reveal(Some(wide), wide, true));
        assert!(!should_reveal(Some(wide), wide, false));
        assert!(should_reveal(Some(wide), narrow, false));
        assert!(should_reveal(None, wide, false));
        assert!(!should_reveal(
            Some(scroll_key(false, 7, 8, 715.2)),
            scroll_key(false, 7, 8, 715.4),
            false
        ));
        assert_eq!(scroll_key(true, 3, 8, 500.0), None);
    }

    #[test]
    fn sidebar_button_sits_right_of_home() {
        let bar = Rect::from_min_size(egui::pos2(0.0, 0.0), vec2(1000.0, 38.0));
        let (home, side) = lead_rects(bar, 78.0);
        assert!(home.left() >= 78.0);
        assert!(side.left() > home.right());
        assert!((side.center().y - bar.center().y).abs() < 0.5);
    }
}
