//! The tab strip: Home, the workspace switcher, terminal tabs, the new-tab
//! button and the terminal actions. On macOS it is the title-bar row.

use crate::shortcuts::{AppCommand, Os, label};
use crate::theme::{RADIUS_S, Tokens};
use crate::ui::session_dialog::FormKind;
use crate::ui::{icons, kit};
use egui::{Align2, CornerRadius, FontId, Rect, Sense, vec2};
use facterm_core::layout::PaneId;
use facterm_core::profile::TagColor;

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
    Rename(usize),
    /// `None` goes back to the session's own colour.
    Color(usize, Option<TagColor>),
    /// A pane dropped on the strip becomes a tab of its own.
    DropPane(PaneId),
    Overview,
    Inbox,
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
    pub color: Option<TagColor>,
    /// MultiExec typing reaches a pane in this tab.
    pub multi: bool,
    /// Output arrived since the tab was last looked at.
    pub fresh: bool,
    /// A program in it rang the bell since then.
    pub bell: bool,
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
    pub overview: bool,
    pub inbox: bool,
    /// Notifications not looked at yet.
    pub unread: usize,
}

const MAX_TAB_W: f32 = 220.0;
const MIN_TAB_W: f32 = 84.0;
/// Space between two tabs, inside each one's width.
const TAB_GAP: f32 = 4.0;

/// A workspace name with its count of agent requests waiting for approval.
pub fn with_badge(name: &str, pending: usize) -> String {
    if pending == 0 {
        name.to_string()
    } else {
        format!("{name} ●{pending}")
    }
}

/// Width of each tab in `available` points, given what each title asks for,
/// and whether the tabs must scroll. Tabs hug their titles; when they do not
/// all fit the longest ones give way first, down to a minimum.
pub fn tab_widths(available: f32, wanted: &[f32]) -> (Vec<f32>, bool) {
    let cap = |w: f32| -> Vec<f32> {
        wanted
            .iter()
            .map(|n| n.clamp(MIN_TAB_W, MAX_TAB_W).min(w).floor())
            .collect()
    };
    let sum = |v: &[f32]| v.iter().sum::<f32>();
    let natural = cap(MAX_TAB_W);
    if sum(&natural) <= available {
        return (natural, false);
    }
    let least = cap(MIN_TAB_W);
    if sum(&least) > available {
        return (least, true);
    }
    let (mut lo, mut hi) = (MIN_TAB_W, MAX_TAB_W);
    for _ in 0..12 {
        let mid = (lo + hi) / 2.0;
        if sum(&cap(mid)) <= available {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    (cap(lo), false)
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
    let bar_resp = ui.interact(bar, ui.scope_id().with("strip-drop"), Sense::hover());
    if let Some(d) = kit::dropped::<crate::ui::sidebar::SessionDrag>(&bar_resp) {
        action = Some(TabBarAction::DropSession(d.0.clone()));
    }
    if let Some(d) = kit::dropped::<crate::ui::panes::PaneDrag>(&bar_resp) {
        action = Some(TabBarAction::DropPane(d.0));
    }
    let cy = bar.center().y;
    let pill_h = (bar.height() - 10.0).min(28.0);
    let (home_rect, side_rect) = lead_rects(bar, v.inset);

    // Home.
    let home_resp = ui.interact(home_rect, ui.scope_id().with("home"), Sense::click());
    kit::name(&home_resp, "Hosts home");
    kit::paint_icon_button(ui, home_rect, &home_resp, icons::HOUSE, v.home, true, t);
    if home_resp.on_hover_text("Hosts").clicked() {
        action = Some(TabBarAction::Home);
    }
    let mut x = home_rect.right() + 6.0;

    // Sidebar toggle (not on Home, which lists the hosts itself).
    if let Some(open) = v.sidebar {
        let resp = ui.interact(side_rect, ui.scope_id().with("sidebar"), Sense::click());
        kit::paint_icon_button(ui, side_rect, &resp, icons::SIDEBAR, false, true, t);
        let text = if open { "Hide sidebar" } else { "Show sidebar" };
        kit::name(&resp, text);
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
    let ws_font = kit::medium(kit::BODY);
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
        if ws_resp.hovered() {
            t.selected()
        } else {
            egui::Color32::TRANSPARENT
        },
    );
    kit::name(&ws_resp, &format!("Workspace {ws_name}"));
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

    // Right side: the window's own buttons, then the terminal's.
    let mut right = bar.right() - 8.0;
    let mut button = |ui: &egui::Ui, icon: char, text: &str, cmd: AppCommand, on: bool| {
        let r = Rect::from_center_size(egui::pos2(right - 14.0, cy), vec2(28.0, 28.0));
        let resp = ui.interact(r, ui.scope_id().with(("strip", text)), Sense::click());
        kit::name(&resp, text);
        let multi = cmd == AppCommand::ToggleMultiExec && on;
        if multi {
            // The one mode that sends what you type elsewhere: its own colour.
            ui.painter().rect_filled(
                r,
                CornerRadius::same(RADIUS_S),
                t.multiexec.gamma_multiply(0.18),
            );
            icons::paint(ui.painter(), r.center(), icon, 16.0, t.multiexec);
        } else {
            kit::paint_icon_button(ui, r, &resp, icon, on, true, t);
        }
        right -= 30.0;
        (resp.on_hover_text(tip(text, cmd, os)).clicked(), r)
    };
    let (clicked, bell) = button(
        ui,
        icons::BELL,
        "Notifications",
        AppCommand::ToggleInbox,
        v.inbox,
    );
    if clicked {
        action = Some(TabBarAction::Inbox);
    }
    if v.unread > 0 {
        kit::badge(ui.painter(), bell.center() + vec2(8.0, -7.0), v.unread, t);
    }
    if button(
        ui,
        icons::CARDS,
        "All tabs",
        AppCommand::ToggleOverview,
        v.overview,
    )
    .0
    {
        action = Some(TabBarAction::Overview);
    }
    if let Some(term) = &v.term {
        for (a, icon, text, on, cmd) in [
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
        ] {
            if button(ui, icon, text, cmd, on).0 {
                action = Some(TabBarAction::Terminal(a));
            }
        }
    }
    right -= 6.0;

    // `+` and its kind menu, right after the tabs.
    let plus_w = 28.0 + 18.0;
    let avail = (right - x - plus_w - 40.0).max(MIN_TAB_W);
    let wanted: Vec<f32> = v.tabs.iter().map(|tab| wanted_width(ui, tab)).collect();
    let (widths, scroll) = tab_widths(avail, &wanted);
    let total: f32 = widths.iter().sum();
    let tabs_w = if scroll { avail } else { total };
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
            let mut left = area.left();
            for (i, (tab, w)) in v.tabs.iter().zip(&widths).enumerate() {
                let rect = Rect::from_min_size(
                    egui::pos2(left, cy - pill_h / 2.0),
                    vec2(w - TAB_GAP, pill_h),
                );
                left += w;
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
    kit::name(&plus_resp, "New local terminal");
    kit::paint_icon_button(ui, plus, &plus_resp, icons::PLUS, false, true, t);
    if plus_resp
        .on_hover_text(tip("New local terminal", AppCommand::NewLocalTab, os))
        .clicked()
    {
        action = Some(TabBarAction::New);
    }
    let caret = Rect::from_min_size(egui::pos2(plus.right(), cy - 14.0), vec2(18.0, 28.0));
    let caret_resp = ui.interact(caret, ui.scope_id().with("tab-new-kind"), Sense::click());
    kit::name(&caret_resp, "New session…");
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

fn tab_font(selected: bool) -> FontId {
    if selected {
        kit::medium(kit::BODY)
    } else {
        FontId::proportional(kit::BODY)
    }
}

const TITLE_X: f32 = 28.0;
const CLOSE_W: f32 = 24.0;

fn extra_label(extra: usize) -> String {
    format!("+{extra}")
}

/// The width a tab needs to show its whole title.
fn wanted_width(ui: &egui::Ui, tab: &TabInfo) -> f32 {
    let width = |text: String, font: FontId| {
        ui.painter()
            .layout_no_wrap(text, font, egui::Color32::WHITE)
            .size()
            .x
    };
    // Measured in the selected face, so selecting a tab moves nothing.
    let mut w = TITLE_X + width(tab.title.clone(), tab_font(true)) + CLOSE_W + 2.0 + TAB_GAP;
    if tab.extra > 0 {
        w += width(extra_label(tab.extra), FontId::proportional(11.0)) + 6.0;
    }
    w.ceil()
}

/// The dot on a tab's icon: only what is worth a look, never "all is well".
fn tab_mark(tab: &TabInfo, selected: bool, t: &Tokens) -> Option<egui::Color32> {
    use crate::session::PaneStatus as S;
    match tab.status {
        S::Error(_) => Some(t.danger),
        S::Connecting => Some(t.warning),
        _ if tab.bell && !selected => Some(t.warning),
        _ if tab.fresh && !selected => Some(t.accent),
        _ => None,
    }
}

fn tab_menu(
    ui: &mut egui::Ui,
    i: usize,
    n: usize,
    color: Option<TagColor>,
    t: &Tokens,
) -> Option<TabBarAction> {
    let mut action = None;
    let mut item = |ui: &mut egui::Ui, icon, text, a| {
        if kit::menu_item(ui, icon, text, None, t).clicked() {
            action = Some(a);
        }
    };
    ui.set_min_width(210.0);
    item(
        ui,
        Some(icons::PENCIL),
        "Rename tab…",
        TabBarAction::Rename(i),
    );
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
    icons::paint(
        ui.painter(),
        row.left_center() + vec2(16.0, 0.0),
        icons::PALETTE,
        15.0,
        t.text_dim,
    );
    let mut picked = None;
    let dots = std::iter::once(None).chain(TagColor::ALL.map(Some));
    for (k, c) in dots.enumerate() {
        let at = row.left_center() + vec2(40.0 + k as f32 * 22.0, 0.0);
        let hit = Rect::from_center_size(at, vec2(20.0, 20.0));
        let r = ui.interact(hit, ui.scope_id().with(("tab-colour", k)), Sense::click());
        let label = c.map_or("The session's colour".into(), |c| format!("{c:?}"));
        kit::name(&r, &label);
        match c {
            Some(c) => {
                let [red, green, blue] = c.rgb();
                let c = egui::Color32::from_rgb(red, green, blue);
                ui.painter().circle_filled(at, 6.0, c);
            }
            None => {
                let s = egui::Stroke::new(1.5, t.text_dim);
                ui.painter().circle_stroke(at, 5.5, s);
            }
        }
        if c == color || r.hovered() {
            let k = if c == color { 1.0 } else { 0.5 };
            ui.painter()
                .circle_stroke(at, 8.5, egui::Stroke::new(1.5, t.text.gamma_multiply(k)));
        }
        if r.on_hover_text(label).clicked() {
            picked = Some(c);
        }
    }
    ui.separator();
    item(
        ui,
        Some(icons::COPY),
        "Duplicate in new tab",
        TabBarAction::Duplicate(i),
    );
    item(
        ui,
        Some(icons::REFRESH),
        "Reconnect",
        TabBarAction::Reconnect(i),
    );
    ui.separator();
    item(ui, Some(icons::X), "Close tab", TabBarAction::Close(i));
    if n > 1 {
        item(ui, None, "Close other tabs", TabBarAction::CloseOthers(i));
    }
    if i + 1 < n {
        item(
            ui,
            None,
            "Close tabs to the right",
            TabBarAction::CloseRight(i),
        );
    }
    if let Some(c) = picked {
        ui.close();
        return Some(TabBarAction::Color(i, c));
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
    resp.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::Role::Tab,
            true,
            selected,
            format!("Tab {}: {}", i + 1, tab.title),
        )
    });
    let mut about = tab.title.clone();
    for (on, what) in [
        (true, tab.type_label),
        (true, crate::ui::statusbar::status_word(&tab.status)),
        (tab.multi, "MultiExec on"),
        (tab.bell && !selected, "rang the bell"),
        (tab.fresh && !tab.bell && !selected, "new output"),
    ] {
        if on && !what.is_empty() {
            about.push_str(" · ");
            about.push_str(what);
        }
    }
    let resp = resp.on_hover_text(about);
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
    if let Some(d) = kit::dropped::<TabDrag>(&resp)
        && d.0 != i
    {
        action = Some(TabBarAction::Move { from: d.0, to: i });
    }
    resp.context_menu(|ui| {
        if let Some(a) = tab_menu(ui, i, n, tab.color, t) {
            action = Some(a);
        }
    });
    // `hovered()` turns false while the pointer is over the close button (it
    // is the top widget then), which made the button vanish on inactive tabs.
    let hovered = resp.hovered() || resp.contains_pointer();
    let p = ui.painter();
    let tag = tab.color.map(|c| {
        let [r, g, b] = c.rgb();
        egui::Color32::from_rgb(r, g, b)
    });
    if selected {
        let fill = match tag {
            Some(c) => c.gamma_multiply(if t.dark { 0.24 } else { 0.18 }),
            None if t.dark => t.selected(),
            None => t.card,
        };
        p.rect_filled(rect, CornerRadius::same(RADIUS_S), fill);
        if !t.dark {
            kit::hairline(p, rect, RADIUS_S, t.border);
        }
    } else if hovered {
        p.rect_filled(
            rect,
            CornerRadius::same(RADIUS_S),
            t.selected().gamma_multiply(0.6),
        );
    }
    let fg = if selected || hovered {
        t.text
    } else {
        t.text_dim
    };
    let icon_at = rect.left_center() + vec2(15.0, 0.0);
    let (icon, tint) = if tab.multi {
        (icons::BROADCAST, t.multiexec)
    } else {
        // The tag colours are mid-tones; lift them to read on either ground.
        let tint = tag.map(|c| facterm_term::palette::readable(c, t.window, 3.0));
        (tab.kind_icon, tint.unwrap_or(fg))
    };
    icons::paint(p, icon_at, icon, 15.0, tint);
    if let Some(c) = tab_mark(tab, selected, t) {
        let at = icon_at + vec2(6.0, 5.0);
        p.circle_filled(at, 4.5, t.window);
        p.circle_filled(at, 3.0, c);
    }
    let mut rx = rect.right() - CLOSE_W;
    if tab.extra > 0 {
        let small = FontId::proportional(11.0);
        let g = p.layout_no_wrap(extra_label(tab.extra), small, t.text_dim);
        rx -= g.size().x;
        p.galley(
            egui::pos2(rx, rect.center().y - g.size().y / 2.0),
            g,
            t.text_dim,
        );
        rx -= 6.0;
    }
    let font = tab_font(selected);
    let title_x = rect.left() + TITLE_X;
    let title = elide(ui, &tab.title, &font, (rx - title_x).max(10.0));
    ui.painter().text(
        egui::pos2(title_x, rect.center().y),
        Align2::LEFT_CENTER,
        title,
        font,
        fg,
    );
    if selected || hovered {
        let close = Rect::from_center_size(rect.right_center() - vec2(13.0, 0.0), vec2(18.0, 18.0));
        let close_resp = ui.interact(close, id.with("x"), Sense::click());
        kit::name(&close_resp, &format!("Close tab {}", i + 1));
        if close_resp.hovered() {
            ui.painter()
                .rect_filled(close, CornerRadius::same(4), t.selected());
        }
        icons::paint(ui.painter(), close.center(), icons::X, 11.0, fg);
        if close_resp.clicked() {
            action = Some(TabBarAction::Close(i));
        }
    }
    if action.is_none() {
        if resp.middle_clicked() {
            action = Some(TabBarAction::Close(i));
        } else if resp.double_clicked() {
            action = Some(TabBarAction::Rename(i));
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
    fn tabs_hug_their_titles_then_shrink_then_scroll() {
        // Room for all: every tab as wide as it asks, within limits.
        assert_eq!(
            tab_widths(2000.0, &[40.0, 130.0, 400.0]),
            (vec![MIN_TAB_W, 130.0, MAX_TAB_W], false)
        );
        // Too long: the long ones give way, the short ones keep their width.
        let (w, scroll) = tab_widths(400.0, &[100.0, 200.0, 220.0]);
        assert!(!scroll && w[0] == 100.0, "{w:?}");
        assert!((w[1] - w[2]).abs() <= 1.0, "{w:?}");
        let sum: f32 = w.iter().sum();
        assert!(sum <= 400.0 && sum > 390.0, "{w:?}");
        // Not even at the minimum: scroll.
        assert_eq!(tab_widths(300.0, &[200.0; 6]), (vec![MIN_TAB_W; 6], true));
        assert_eq!(tab_widths(900.0, &[]), (vec![], false));
    }

    #[test]
    fn marks_say_only_what_needs_a_look() {
        use crate::session::PaneStatus as S;
        let t = crate::theme::DARK;
        let tab = |status, fresh, bell| TabInfo {
            title: "x".into(),
            type_label: "SSH",
            kind_icon: icons::TERMINAL,
            status,
            extra: 0,
            color: None,
            multi: false,
            fresh,
            bell,
        };
        assert_eq!(tab_mark(&tab(S::Connected, false, false), false, &t), None);
        assert_eq!(
            tab_mark(&tab(S::Connected, true, false), false, &t),
            Some(t.accent)
        );
        assert_eq!(
            tab_mark(&tab(S::Connected, true, true), false, &t),
            Some(t.warning)
        );
        assert_eq!(
            tab_mark(&tab(S::Connected, true, true), true, &t),
            None,
            "the tab on screen is being looked at"
        );
        assert_eq!(
            tab_mark(&tab(S::Error("x".into()), true, false), true, &t),
            Some(t.danger)
        );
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
                overview: false,
                inbox: false,
                unread: 0,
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
