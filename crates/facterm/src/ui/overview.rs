//! Every tab of every workspace at a glance, over the whole window: a search
//! field, then one grid of live thumbnails per workspace.

use crate::session::{PaneStatus, SessionRuntime};
use crate::theme::{RADIUS_S, SPACE_L, SPACE_S, Tokens};
use crate::ui::{icons, kit};
use egui::text::{LayoutJob, TextWrapping};
use egui::{
    Align2, Color32, CornerRadius, Event, FontId, Galley, Key, Painter, Pos2, Rect, Sense, Stroke,
    StrokeKind, UiBuilder, Vec2, pos2, vec2,
};
use facterm_core::layout::{Direction, PaneId, Rect01};
use facterm_core::profile::SessionProfile;
use facterm_core::workspace::{Tab, Workspace};
use std::sync::Arc;

pub struct View<'a> {
    pub workspaces: &'a [Workspace],
    pub active_ws: usize,
    pub sessions: &'a SessionRuntime,
    /// The title shown for a tab: (workspace index, tab index).
    pub title: &'a dyn Fn(usize, usize) -> String,
    pub t: &'a Tokens,
    /// The terminal background, for panes without a session.
    pub ground: Color32,
}

#[derive(Default)]
pub struct OverviewState {
    /// `None` until the first frame: the active tab of the active workspace.
    selected: Option<Target>,
    search: String,
    /// The first frame has been drawn (it takes the focus and jumps to the
    /// selection without animating).
    shown: bool,
    /// Bring the selection into view on the next frame drawn.
    reveal: bool,
}

impl OverviewState {
    pub fn open_at(ws: usize, tab: usize) -> OverviewState {
        OverviewState {
            selected: Some(Target { ws, tab: Some(tab) }),
            ..Default::default()
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Close,
    Select {
        ws: usize,
        tab: usize,
        pane: Option<PaneId>,
    },
    CloseTab {
        ws: usize,
        tab: usize,
    },
    NewTab {
        ws: usize,
    },
}

/// What a card stands for; no tab is the workspace's "new tab" card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Target {
    ws: usize,
    tab: Option<usize>,
}

impl Target {
    fn open(self) -> Action {
        match self.tab {
            Some(tab) => Action::Select {
                ws: self.ws,
                tab,
                pane: None,
            },
            None => Action::NewTab { ws: self.ws },
        }
    }
}

const MIN_CARD_W: f32 = 240.0;
const GAP: f32 = 16.0;
/// Wider than this and the eye has to travel; the page stays centred.
const MAX_PAGE_W: f32 = 1680.0;
const HEADER_H: f32 = 36.0;
const CAPTION_H: f32 = 30.0;
const SECTION_GAP: f32 = 24.0;
const PANE_GAP: f32 = 4.0;
/// The name strip on each pane of a split.
const PANE_HEADER_H: f32 = 22.0;
const PANE_RADIUS: u8 = RADIUS_S + 2;

/// The columns that fit a page, and where the page starts.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Grid {
    cols: usize,
    card: Vec2,
    left: f32,
    width: f32,
}

fn fit(avail: f32) -> Grid {
    let margin = (avail * 0.08).clamp(SPACE_L, 120.0);
    let room = (avail - 2.0 * margin).clamp(1.0, MAX_PAGE_W);
    let cols = (((room + GAP) / (MIN_CARD_W + GAP)) as usize).max(1);
    let gaps = GAP * (cols - 1) as f32;
    let w = ((room - gaps) / cols as f32).floor().max(1.0);
    let width = w * cols as f32 + gaps;
    Grid {
        cols,
        card: vec2(w, (w * 10.0 / 16.0).round()),
        left: ((avail - width) / 2.0).round(),
        width,
    }
}

struct Slot {
    target: Target,
    rect: Rect,
}

/// Where everything goes, from the top left of the scrolled page.
struct Page {
    /// Workspace index and its header line.
    headers: Vec<(usize, Rect)>,
    /// Cards in reading order.
    slots: Vec<Slot>,
    height: f32,
}

/// `groups` lists the tabs to show per workspace.
fn arrange(grid: &Grid, groups: &[(usize, Vec<usize>)], with_new: bool) -> Page {
    let mut page = Page {
        headers: Vec::with_capacity(groups.len()),
        slots: Vec::new(),
        height: 0.0,
    };
    let mut y = SPACE_S;
    for (ws, tabs) in groups {
        page.headers.push((
            *ws,
            Rect::from_min_size(pos2(grid.left, y), vec2(grid.width, HEADER_H)),
        ));
        y += HEADER_H;
        let cards = tabs
            .iter()
            .copied()
            .map(Some)
            .chain(with_new.then_some(None));
        let mut n = 0;
        for tab in cards {
            let (row, col) = ((n / grid.cols) as f32, (n % grid.cols) as f32);
            let at = pos2(
                grid.left + col * (grid.card.x + GAP),
                y + row * (grid.card.y + CAPTION_H + GAP),
            );
            page.slots.push(Slot {
                target: Target { ws: *ws, tab },
                rect: Rect::from_min_size(at, grid.card),
            });
            n += 1;
        }
        y += n.div_ceil(grid.cols) as f32 * (grid.card.y + CAPTION_H + GAP) + SECTION_GAP;
    }
    page.height = y;
    page
}

/// The card an arrow key leads to. Left and right follow the reading order;
/// up and down go to the closest card of the next row, whichever workspace
/// it belongs to.
fn step(slots: &[Slot], from: usize, dir: Direction) -> usize {
    let Some(cur) = slots.get(from) else {
        return 0;
    };
    let row = match dir {
        Direction::Left => return from.saturating_sub(1),
        Direction::Right => return (from + 1).min(slots.len() - 1),
        Direction::Up => slots[..from]
            .iter()
            .rev()
            .map(|s| s.rect.top())
            .find(|y| *y < cur.rect.top()),
        Direction::Down => slots[from..]
            .iter()
            .map(|s| s.rect.top())
            .find(|y| *y > cur.rect.top()),
    };
    let away = |s: &Slot| (s.rect.left() - cur.rect.left()).abs();
    slots
        .iter()
        .enumerate()
        .filter(|(_, s)| Some(s.rect.top()) == row)
        .min_by(|(_, a), (_, b)| away(a).total_cmp(&away(b)))
        .map_or(from, |(i, _)| i)
}

/// The card to select when `want` may be gone (closed or filtered out): the
/// last tab before it in its workspace, else the first card.
fn settle(slots: &[Slot], want: Target) -> usize {
    slots
        .iter()
        .position(|s| s.target == want)
        .or_else(|| {
            slots.iter().rposition(|s| {
                s.target.ws == want.ws && s.target.tab.is_some() && s.target.tab < want.tab
            })
        })
        .unwrap_or(0)
}

/// Whether every word of `needle` (lowercase) is in one of the `texts`.
fn matches<'a>(needle: &str, texts: impl Iterator<Item = &'a str>) -> bool {
    let texts: Vec<String> = texts.map(str::to_lowercase).collect();
    needle
        .split_whitespace()
        .all(|word| texts.iter().any(|t| t.contains(word)))
}

fn tab_matches(needle: &str, ws: &Workspace, tab: &Tab, title: &str) -> bool {
    let sessions: Vec<(&str, Option<String>)> = tab
        .root
        .leaves()
        .into_iter()
        .filter_map(|p| tab.root.profile(p))
        .map(|p| (p.name.as_str(), p.endpoint().map(|(host, _)| host)))
        .collect();
    matches(
        needle,
        [ws.name.as_str(), title].into_iter().chain(
            sessions
                .iter()
                .flat_map(|(name, host)| [*name, host.as_deref().unwrap_or("")]),
        ),
    )
}

/// The tabs to show, per workspace. A search drops workspaces without a match.
fn groups(v: &View, search: &str) -> Vec<(usize, Vec<usize>)> {
    let needle = search.trim().to_lowercase();
    v.workspaces
        .iter()
        .enumerate()
        .map(|(w, ws)| {
            let tabs = ws
                .tabs
                .iter()
                .enumerate()
                .filter(|(i, tab)| {
                    needle.is_empty() || tab_matches(&needle, ws, tab, &(v.title)(w, *i))
                })
                .map(|(i, _)| i)
                .collect::<Vec<_>>();
            (w, tabs)
        })
        .filter(|(_, tabs)| needle.is_empty() || !tabs.is_empty())
        .collect()
}

/// A pane's place on its card, half a gap short of each neighbour.
fn pane_rect(card: Rect, r: Rect01) -> Rect {
    let edge = |at: f32, inner: f32| {
        if at <= 0.001 || at >= 0.999 {
            0.0
        } else {
            inner
        }
    };
    let g = PANE_GAP / 2.0;
    let (x1, y1) = (r.x + r.w, r.y + r.h);
    Rect::from_min_max(
        card.min + vec2(r.x * card.width(), r.y * card.height()) + vec2(edge(r.x, g), edge(r.y, g)),
        card.min + vec2(x1 * card.width(), y1 * card.height()) - vec2(edge(x1, g), edge(y1, g)),
    )
}

/// How much a pane's state wants attention.
fn severity(s: &PaneStatus) -> u8 {
    match s {
        PaneStatus::Connected => 0,
        PaneStatus::Idle => 1,
        PaneStatus::Closed => 2,
        PaneStatus::Connecting => 3,
        PaneStatus::Error(_) => 4,
    }
}

fn count(n: usize, what: &str) -> String {
    match n {
        0 => format!("No {what}s"),
        1 => format!("1 {what}"),
        _ => format!("{n} {what}s"),
    }
}

/// One line that ends in an ellipsis when it is wider than `max`.
fn line(p: &Painter, text: &str, font: FontId, color: Color32, max: f32) -> Arc<Galley> {
    let mut job = LayoutJob::simple_singleline(text.to_string(), font, color);
    job.wrap = TextWrapping::truncate_at_width(max.max(0.0));
    p.layout_job(job)
}

/// Paints `g` with its left edge at `at`, centred on its height.
fn put(p: &Painter, at: Pos2, g: Arc<Galley>) {
    let y = at.y - g.size().y / 2.0;
    p.galley(pos2(at.x, y), g, Color32::PLACEHOLDER);
}

/// Takes the presses of a bare key out of the input and counts them.
fn take(ui: &egui::Ui, want: Key, repeats: bool) -> usize {
    ui.input_mut(|i| {
        let before = i.events.len();
        i.events.retain(|e| {
            !matches!(e, Event::Key { key, pressed: true, repeat, modifiers, .. }
                if *key == want && modifiers.is_none() && (repeats || !repeat))
        });
        before - i.events.len()
    })
}

/// Runs before the search field, which would otherwise take these keys.
fn keyboard(ui: &egui::Ui, st: &mut OverviewState, slots: &[Slot]) -> Option<Action> {
    if take(ui, Key::Escape, false) > 0 {
        if st.search.is_empty() {
            return Some(Action::Close);
        }
        st.search.clear();
        st.reveal = true;
        return None;
    }
    let mut at = settle(slots, st.selected?);
    for (key, dir) in [
        (Key::ArrowLeft, Direction::Left),
        (Key::ArrowRight, Direction::Right),
        (Key::ArrowUp, Direction::Up),
        (Key::ArrowDown, Direction::Down),
    ] {
        for _ in 0..take(ui, key, true) {
            at = step(slots, at, dir);
            st.reveal = true;
        }
    }
    let target = slots.get(at)?.target;
    st.selected = Some(target);
    if take(ui, Key::Enter, false) > 0 {
        return Some(target.open());
    }
    // A held Backspace that has just emptied the search must not go on to
    // close tabs, hence no repeats.
    if st.search.is_empty()
        && let Some(tab) = target.tab
        && take(ui, Key::Delete, false) + take(ui, Key::Backspace, false) > 0
    {
        return Some(Action::CloseTab { ws: target.ws, tab });
    }
    None
}

/// Fills `ui` with the overview. Keys are left alone while `ui` is disabled,
/// under a modal, or while another widget has the focus.
pub fn show(ui: &mut egui::Ui, st: &mut OverviewState, v: &View) -> Option<Action> {
    let t = v.t;
    let full = ui.max_rect();
    ui.painter().rect_filled(full, 0.0, t.window);
    let grid = fit(full.width());
    let no_tabs = v.workspaces.iter().all(|w| w.tabs.is_empty());
    let page_for = |search: &str| {
        if no_tabs {
            arrange(&grid, &[], false)
        } else {
            arrange(&grid, &groups(v, search), search.trim().is_empty())
        }
    };

    if !st.shown {
        st.reveal = true;
        st.selected.get_or_insert_with(|| Target {
            ws: v.active_ws,
            tab: v.workspaces.get(v.active_ws).map(|w| w.active_tab),
        });
    }

    let search_id = ui.scope_id().with("search");
    let layer = ui.layer_id();
    let reachable = ui.is_enabled() && ui.memory(|m| m.allows_interaction(layer));
    let focused = ui.memory(|m| m.focused());
    let mut action = None;
    if reachable && (!st.shown || focused.is_none() || focused == Some(search_id)) {
        if focused != Some(search_id) {
            ui.memory_mut(|m| m.request_focus(search_id));
        }
        if no_tabs && take(ui, Key::Enter, false) > 0 {
            action = Some(Action::NewTab { ws: v.active_ws });
        } else {
            action = keyboard(ui, st, &page_for(&st.search).slots);
        }
    }

    let field = Rect::from_center_size(
        pos2(full.center().x, full.top() + SPACE_L + 15.0),
        vec2(grid.width.min(420.0), 30.0),
    );
    let changed = ui
        .scope_builder(UiBuilder::new().max_rect(field), |ui| {
            kit::search_field(
                ui,
                &mut st.search,
                "Search tabs, sessions and workspaces",
                search_id,
                t,
            )
            .changed()
        })
        .inner;
    st.reveal |= changed;

    let page = page_for(&st.search);
    let body = Rect::from_min_max(pos2(full.left(), field.bottom() + SPACE_S), full.max);
    if page.slots.is_empty() {
        let clicked = empty(ui, body, no_tabs, &st.search, t);
        if clicked && no_tabs {
            action = Some(Action::NewTab { ws: v.active_ws });
        } else if clicked {
            st.search.clear();
            st.reveal = true;
        }
        st.shown = true;
        return action;
    }

    if let Some(want) = st.selected {
        st.selected = Some(page.slots[settle(&page.slots, want)].target);
    }
    ui.scope_builder(UiBuilder::new().max_rect(body), |ui| {
        egui::ScrollArea::vertical()
            .id_salt("overview")
            .auto_shrink(false)
            .show_viewport(ui, |ui, viewport| {
                let (area, _) =
                    ui.allocate_exact_size(vec2(full.width(), page.height), Sense::hover());
                let shift = area.min.to_vec2();
                for (ws, rect) in &page.headers {
                    if viewport.intersects(*rect) {
                        header(ui, rect.translate(shift), *ws, v, &page.slots, &st.search);
                    }
                }
                for s in &page.slots {
                    let whole = s.rect.with_max_y(s.rect.bottom() + CAPTION_H);
                    let selected = st.selected == Some(s.target);
                    if selected && st.reveal {
                        // With the line above it, so a first row shows its
                        // workspace name.
                        let target = whole.with_min_y(whole.top() - HEADER_H).translate(shift);
                        let anim = if st.shown && kit::anim_time(ui.ctx()) > 0.0 {
                            ui.style().scroll_animation
                        } else {
                            egui::style::ScrollAnimation::none()
                        };
                        ui.scroll_to_rect_animation(target, None, anim);
                        st.reveal = false;
                    }
                    if !viewport.intersects(whole) {
                        continue;
                    }
                    let rect = s.rect.translate(shift);
                    let out = match s.target.tab {
                        Some(tab) => tab_card(ui, rect, s.target.ws, tab, selected, v),
                        None => new_card(ui, rect, s.target.ws, selected, v),
                    };
                    if out.focused {
                        st.selected = Some(s.target);
                    }
                    action = out.action.or(action.take());
                }
            });
    });
    st.shown = true;
    action
}

/// The page without cards. True when its button was clicked.
fn empty(ui: &mut egui::Ui, body: Rect, no_tabs: bool, search: &str, t: &Tokens) -> bool {
    let (icon, title, help) = if no_tabs {
        (
            icons::TERMINAL,
            "No open tabs".to_string(),
            "Tabs you open in any workspace show up here.",
        )
    } else {
        (
            icons::SEARCH,
            format!("No tab matches “{}”", search.trim()),
            "The search looks at tab titles, session names, hosts and workspace names.",
        )
    };
    let c = pos2(body.center().x, body.top() + body.height() * 0.4);
    let max = body.width() - 2.0 * SPACE_L;
    let p = ui.painter();
    icons::paint(p, c - vec2(0.0, 44.0), icon, 32.0, t.text_dim);
    for (dy, text, font, color) in [
        (-8.0, title.as_str(), kit::semibold(16.0), t.text),
        (14.0, help, FontId::proportional(kit::BODY), t.text_dim),
    ] {
        let g = line(p, text, font, color, max);
        put(p, c + vec2(-g.size().x / 2.0, dy), g);
    }
    let at = Rect::from_min_size(pos2(body.left(), c.y + 36.0), vec2(body.width(), 30.0));
    ui.scope_builder(
        UiBuilder::new()
            .max_rect(at)
            .layout(egui::Layout::top_down(egui::Align::Center)),
        |ui| {
            let (label, resp) = if no_tabs {
                ("New tab", kit::primary_button(ui, "New tab", t))
            } else {
                ("Clear search", kit::secondary_button(ui, "Clear search", t))
            };
            kit::name(&resp, label);
            resp.clicked()
        },
    )
    .inner
}

/// A workspace's name, whether it is the current one, and what it holds.
fn header(ui: &egui::Ui, rect: Rect, ws: usize, v: &View, slots: &[Slot], search: &str) {
    let (p, t, w) = (ui.painter(), v.t, &v.workspaces[ws]);
    let cy = rect.top() + 14.0;
    let panes: usize = w.tabs.iter().map(|tab| tab.root.leaves().len()).sum();
    let tabs = if search.trim().is_empty() {
        count(w.tabs.len(), "tab")
    } else {
        let shown = slots.iter().filter(|s| s.target.ws == ws).count();
        format!("{shown} of {}", count(w.tabs.len(), "tab"))
    };
    let info = if panes == 0 {
        tabs
    } else {
        format!("{tabs} · {}", count(panes, "pane"))
    };
    let info = p.layout_no_wrap(info, FontId::proportional(kit::META), t.text_dim);
    let mut room = rect.width() - info.size().x - SPACE_L;
    put(p, pos2(rect.right() - info.size().x, cy), info);

    let chip = (ws == v.active_ws)
        .then(|| p.layout_no_wrap("current".to_string(), kit::medium(kit::META), t.accent));
    if let Some(c) = &chip {
        room -= c.size().x + 16.0 + SPACE_S;
    }
    let name = line(p, &w.name, kit::semibold(15.0), t.text, room);
    let x = rect.left() + name.size().x + SPACE_S;
    put(p, pos2(rect.left(), cy), name);
    if let Some(c) = chip {
        let r = Rect::from_min_size(pos2(x, cy - 10.0), vec2(c.size().x + 16.0, 20.0));
        p.rect_filled(r, 10.0, t.tint());
        kit::hairline(p, r, 10.0, t.accent.gamma_multiply(0.4));
        put(p, pos2(r.left() + 8.0, cy), c);
    }
}

struct CardOut {
    action: Option<Action>,
    /// The Tab key landed on the card.
    focused: bool,
}

fn outline(p: &Painter, rect: Rect, t: &Tokens) {
    p.rect_stroke(
        rect.expand(2.0),
        CornerRadius::same(PANE_RADIUS + 2),
        Stroke::new(2.0, t.accent),
        StrokeKind::Outside,
    );
}

fn tab_card(ui: &egui::Ui, rect: Rect, ws: usize, at: usize, selected: bool, v: &View) -> CardOut {
    let t = v.t;
    let p = ui.painter();
    let tab = &v.workspaces[ws].tabs[at];
    let title = (v.title)(ws, at);
    let id = ui.scope_id().with(("tab", tab.id));
    let whole = rect.with_max_y(rect.bottom() + CAPTION_H);
    let resp = ui.interact(whole, id, Sense::click());
    kit::name(&resp, &title);
    let hovered = ui.rect_contains_pointer(whole);
    let select = |pane| Some(Action::Select { ws, tab: at, pane });
    let mut out = CardOut {
        action: resp.clicked().then(|| select(None)).flatten(),
        focused: resp.gained_focus(),
    };

    let panes = tab.root.rects(Rect01::FULL);
    let split = panes.len() > 1;
    let mut worst = PaneStatus::Connected;
    for (i, (pane, r)) in panes.iter().enumerate() {
        let status = v.sessions.status(*pane);
        if severity(&status) > severity(&worst) {
            worst = status;
        }
        let Some(profile) = tab.root.profile(*pane) else {
            continue;
        };
        let r = pane_rect(rect, *r);
        let mut edge = if hovered {
            t.text_dim.gamma_multiply(0.5)
        } else {
            t.border
        };
        if split {
            let resp = ui.interact(r, id.with(pane.0), Sense::click());
            kit::name(&resp, &format!("{title}, pane {}: {}", i + 1, profile.name));
            if resp.hovered() || resp.has_focus() {
                edge = t.ring();
            }
            if resp.clicked() {
                out.action = select(Some(*pane));
            }
            out.focused |= resp.gained_focus();
        }
        paint_pane(p, r, *pane, profile, split, v);
        kit::hairline(p, r, PANE_RADIUS, edge);
    }
    if selected {
        outline(p, rect, t);
    }

    // The caption.
    let cy = rect.bottom() + 16.0;
    kit::status_dot(p, pos2(rect.left() + 7.0, cy), Some(&worst), t);
    let x = rect.left() + 18.0;
    let mut right = rect.right() - 4.0;
    if split {
        let n = count(panes.len(), "pane");
        let g = p.layout_no_wrap(n, FontId::proportional(kit::META), t.text_dim);
        right -= g.size().x;
        put(p, pos2(right, cy), g);
        right -= SPACE_S;
    }
    let color = tab
        .color
        .or_else(|| tab.root.profile(tab.focused).and_then(|p| p.color));
    let swatch = if color.is_some() { 14.0 } else { 0.0 };
    let ink = if selected || hovered {
        t.text
    } else {
        t.text_dim
    };
    let g = line(p, &title, kit::medium(kit::BODY), ink, right - x - swatch);
    if let Some(c) = color {
        let [r, g_, b] = c.rgb();
        let at = pos2(x + g.size().x + 10.0, cy);
        p.rect_filled(
            Rect::from_center_size(at, Vec2::splat(8.0)),
            2.0,
            Color32::from_rgb(r, g_, b),
        );
    }
    put(p, pos2(x, cy), g);

    // Registered last so it wins over the pane under it.
    if hovered {
        let r = Rect::from_min_size(rect.right_top() + vec2(-30.0, 6.0), Vec2::splat(24.0));
        let resp = ui.interact(r, id.with("close"), Sense::click());
        kit::name(&resp, &format!("Close {title}"));
        p.rect_filled(r, CornerRadius::same(RADIUS_S), t.card);
        kit::paint_icon_button(ui, r, &resp, icons::X, false, true, t);
        kit::hairline(p, r, RADIUS_S, t.border);
        if resp.on_hover_text("Close tab").clicked() {
            out.action = Some(Action::CloseTab { ws, tab: at });
        }
    }
    out
}

fn paint_pane(
    p: &Painter,
    rect: Rect,
    pane: PaneId,
    profile: &SessionProfile,
    named: bool,
    v: &View,
) {
    let icon = icons::for_kind(&profile.kind);
    let model = v.sessions.model(pane);
    // Panes can have a ground of their own; the margin around the thumbnail
    // has to match it.
    let ground = model.as_ref().map_or(v.ground, |m| m.lock().palette().bg);
    p.rect_filled(rect, CornerRadius::same(PANE_RADIUS), ground);
    let mut body = rect;
    if named && rect.height() >= 3.0 * PANE_HEADER_H {
        let t = v.t;
        let head = rect.with_max_y(rect.top() + PANE_HEADER_H);
        let r = CornerRadius {
            nw: PANE_RADIUS,
            ne: PANE_RADIUS,
            sw: 0,
            se: 0,
        };
        p.rect_filled(head, r, t.surface);
        p.hline(head.x_range(), head.bottom(), Stroke::new(1.0, t.border));
        let c = head.left_center();
        icons::paint(p, c + vec2(13.0, 0.0), icon, 13.0, t.text_dim);
        let max = head.width() - 24.0 - SPACE_S;
        let font = FontId::proportional(kit::META);
        put(
            p,
            c + vec2(24.0, 0.0),
            line(p, &profile.name, font, t.text_dim, max),
        );
        body.min.y = head.bottom() + 1.0;
    }
    // Kept off the rounded corners, which a thumbnail would square off.
    let inner = body.shrink(5.0);
    if !inner.is_positive() {
        return;
    }
    if let Some(model) = model {
        let clip = p.with_clip_rect(inner.intersect(p.clip_rect()));
        facterm_term::view::paint_preview(&clip, &model.lock(), inner);
        return;
    }
    // The terminal's background need not follow the app's theme.
    let ink = crate::theme::tokens(egui::Rgba::from(v.ground).intensity() < 0.2).text_dim;
    let c = inner.center();
    if inner.height() < 44.0 || named && body != rect {
        icons::paint(p, c, icon, 18.0, ink);
        return;
    }
    icons::paint(p, c - vec2(0.0, 11.0), icon, 22.0, ink);
    let g = line(
        p,
        &profile.name,
        FontId::proportional(kit::META),
        ink,
        inner.width(),
    );
    put(p, c + vec2(-g.size().x / 2.0, 14.0), g);
}

fn new_card(ui: &egui::Ui, rect: Rect, ws: usize, selected: bool, v: &View) -> CardOut {
    let (p, t) = (ui.painter(), v.t);
    let w = &v.workspaces[ws];
    let resp = ui.interact(rect, ui.scope_id().with(("new", w.id)), Sense::click());
    kit::name(&resp, &format!("New tab in {}", w.name));
    let ink = if resp.hovered() || selected {
        t.text
    } else {
        t.text_dim
    };
    if resp.hovered() {
        p.rect_filled(rect, CornerRadius::same(PANE_RADIUS), t.selected());
    }
    kit::hairline(p, rect, PANE_RADIUS, t.border);
    icons::paint(p, rect.center() - vec2(0.0, 10.0), icons::PLUS, 20.0, ink);
    p.text(
        rect.center() + vec2(0.0, 14.0),
        Align2::CENTER_CENTER,
        "New tab",
        kit::medium(kit::BODY),
        ink,
    );
    if selected {
        outline(p, rect, t);
    }
    CardOut {
        action: resp.clicked().then_some(Action::NewTab { ws }),
        focused: resp.gained_focus(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;
    use facterm_core::layout::{PaneNode, SplitDir};
    use facterm_core::profile::{SessionKind, SshProfile, TagColor};
    use facterm_core::workspace::WorkspaceState;

    fn ssh(name: &str, host: &str) -> SessionProfile {
        SessionProfile {
            name: name.into(),
            kind: SessionKind::Ssh(SshProfile {
                host: host.into(),
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    fn tab(id: u64, title: &str, profile: SessionProfile) -> Tab {
        Tab {
            id,
            title: Some(title.into()),
            color: None,
            root: PaneNode::Leaf {
                pane: PaneId(id),
                profile,
            },
            focused: PaneId(id),
            zoomed: None,
            explorer: false,
        }
    }

    /// "Core" holds edge (one pane), pair (two panes) and logs; "Lab" holds
    /// one tab; "Spare" is empty.
    fn sample() -> Vec<Workspace> {
        let mut s = WorkspaceState::default();
        s.rename(0, "Core");
        s.add("Lab");
        s.add("Spare");
        let mut pair = tab(20, "pair", ssh("left", "10.0.0.1"));
        pair.root.split(
            PaneId(20),
            SplitDir::Row,
            PaneId(21),
            ssh("right", "10.0.0.2"),
            false,
        );
        pair.color = Some(TagColor::Amber);
        s.workspaces[0].tabs = vec![
            tab(10, "edge", ssh("Edge router", "edge.example.net")),
            pair,
            tab(30, "logs", SessionProfile::local_default()),
        ];
        s.workspaces[1].tabs = vec![tab(40, "bench", ssh("Bench", "bench.example.net"))];
        s.workspaces
    }

    struct World {
        workspaces: Vec<Workspace>,
        sessions: SessionRuntime,
        st: OverviewState,
        actions: Vec<Action>,
        dark: bool,
        ready: bool,
        _rt: tokio::runtime::Runtime,
    }

    fn harness(workspaces: Vec<Workspace>, size: Vec2) -> Harness<'static, World> {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let world = World {
            workspaces,
            sessions: SessionRuntime::new(rt.handle().clone(), egui::Context::default()),
            st: OverviewState::open_at(0, 0),
            actions: Vec::new(),
            dark: true,
            ready: false,
            _rt: rt,
        };
        let mut h = Harness::builder().with_size(size).build_ui_state(
            |ui, w: &mut World| {
                let t = crate::theme::tokens(w.dark);
                if !w.ready {
                    // Fonts are only usable from the next frame on.
                    crate::fonts::install_fonts(ui.ctx());
                    w.ready = true;
                    return;
                }
                crate::theme::apply(ui.ctx(), &t);
                let workspaces = &w.workspaces;
                let title = |ws: usize, tab: usize| {
                    workspaces[ws].tabs[tab].title.clone().unwrap_or_default()
                };
                let view = View {
                    workspaces,
                    active_ws: 0,
                    sessions: &w.sessions,
                    title: &title,
                    t: &t,
                    ground: t.surface,
                };
                w.actions.extend(show(ui, &mut w.st, &view));
            },
            world,
        );
        h.step();
        h.step();
        h
    }

    fn press(h: &mut Harness<World>, key: Key) {
        h.key_press(key);
        h.step();
        h.step();
    }

    fn selected(h: &Harness<World>) -> (usize, Option<usize>) {
        let s = h.state().st.selected.unwrap();
        (s.ws, s.tab)
    }

    #[test]
    fn columns_fit_the_width() {
        for w in [200.0, 320.0, 560.0, 800.0, 1280.0, 1920.0, 3840.0] {
            let g = fit(w);
            assert!(g.left >= SPACE_L - 1.0, "{w}: {g:?}");
            assert!(g.left + g.width <= w - SPACE_L + 1.0, "{w}: {g:?}");
            assert!((w - g.width - 2.0 * g.left).abs() <= 1.0, "{w}: centred");
            assert!(g.cols == 1 || g.card.x >= MIN_CARD_W, "{w}: {g:?}");
        }
        assert_eq!(fit(320.0).cols, 1);
        assert_eq!(fit(1280.0).cols, 4);
        assert!(fit(3840.0).width <= MAX_PAGE_W);
    }

    #[test]
    fn arrows_cross_rows_and_workspaces() {
        // Three columns: five tabs, one tab, four tabs (no "new tab" cards).
        let grid = Grid {
            cols: 3,
            card: vec2(240.0, 150.0),
            left: 20.0,
            width: 752.0,
        };
        let groups = [
            (0, (0..5).collect::<Vec<_>>()),
            (1, vec![0]),
            (2, (0..4).collect()),
        ];
        let s = arrange(&grid, &groups, false).slots;
        use Direction::*;
        // 0 1 2 / 3 4 || 5 || 6 7 8 / 9
        for (from, dir, to) in [
            (0, Left, 0),
            (0, Up, 0),
            (0, Right, 1),
            (2, Right, 3),
            (3, Left, 2),
            (1, Down, 4),
            (2, Down, 4),
            (4, Down, 5),
            (4, Right, 5),
            (5, Up, 3),
            (5, Down, 6),
            (8, Up, 5),
            (8, Down, 9),
            (9, Down, 9),
            (9, Right, 9),
            (9, Up, 6),
        ] {
            assert_eq!(step(&s, from, dir), to, "{from} {dir:?}");
        }
    }

    #[test]
    fn a_closed_selection_moves_to_its_neighbour() {
        let grid = fit(900.0);
        let s = arrange(&grid, &[(0, vec![0, 1]), (1, vec![0])], true).slots;
        let at = |ws, tab| s[settle(&s, Target { ws, tab })].target;
        assert_eq!(
            at(0, Some(2)),
            Target {
                ws: 0,
                tab: Some(1)
            }
        );
        assert_eq!(at(1, None), Target { ws: 1, tab: None });
        assert_eq!(
            at(7, Some(0)),
            Target {
                ws: 0,
                tab: Some(0)
            }
        );
    }

    #[test]
    fn panes_keep_a_gap_only_between_them() {
        let card = Rect::from_min_size(pos2(10.0, 10.0), vec2(240.0, 150.0));
        assert_eq!(pane_rect(card, Rect01::FULL), card);
        let half = Rect01 {
            w: 0.5,
            ..Rect01::FULL
        };
        let a = pane_rect(card, half);
        let b = pane_rect(card, Rect01 { x: 0.5, ..half });
        assert_eq!(b.left() - a.right(), PANE_GAP);
        assert_eq!((a.left(), b.right()), (card.left(), card.right()));
    }

    #[test]
    fn search_looks_at_titles_sessions_hosts_and_workspaces() {
        let ws = sample();
        let hits = |needle: &str| -> Vec<(usize, usize)> {
            ws.iter()
                .enumerate()
                .flat_map(|(w, s)| {
                    s.tabs
                        .iter()
                        .enumerate()
                        .filter(|(_, t)| tab_matches(needle, s, t, t.title.as_deref().unwrap()))
                        .map(move |(i, _)| (w, i))
                })
                .collect()
        };
        assert_eq!(hits("logs"), [(0, 2)]);
        assert_eq!(hits("router"), [(0, 0)]);
        assert_eq!(hits("10.0.0.2"), [(0, 1)]);
        assert_eq!(hits("lab"), [(1, 0)]);
        assert_eq!(hits("example core"), [(0, 0)]);
        assert!(hits("nothing").is_empty());
    }

    #[test]
    fn clicks_return_what_was_clicked() {
        let select = |tab, pane| Action::Select { ws: 0, tab, pane };
        for (label, want) in [
            ("edge", select(0, None)),
            ("pair, pane 2: right", select(1, Some(PaneId(21)))),
            ("New tab in Core", Action::NewTab { ws: 0 }),
        ] {
            let mut h = harness(sample(), vec2(1280.0, 800.0));
            h.get_by_label(label).click();
            h.step();
            h.step();
            assert_eq!(h.state().actions, [want], "{label}");
        }
    }

    #[test]
    fn hovering_a_card_offers_to_close_it() {
        let mut h = harness(sample(), vec2(1280.0, 800.0));
        assert!(h.query_by_label("Close pair").is_none());
        h.get_by_label("pair, pane 2: right").hover();
        h.step();
        h.step();
        h.get_by_label("Close pair").click();
        h.step();
        h.step();
        assert_eq!(h.state().actions, [Action::CloseTab { ws: 0, tab: 1 }]);
    }

    #[test]
    fn keys_move_open_and_close() {
        let mut h = harness(sample(), vec2(1280.0, 800.0));
        press(&mut h, Key::ArrowRight);
        press(&mut h, Key::ArrowRight);
        assert_eq!(selected(&h), (0, Some(2)));
        press(&mut h, Key::ArrowDown);
        // "Lab" has a tab and its "new tab" card.
        assert_eq!(selected(&h), (1, None));
        press(&mut h, Key::ArrowLeft);
        press(&mut h, Key::Enter);
        press(&mut h, Key::Backspace);
        press(&mut h, Key::Escape);
        assert_eq!(
            h.state().actions,
            [
                Action::Select {
                    ws: 1,
                    tab: 0,
                    pane: None
                },
                Action::CloseTab { ws: 1, tab: 0 },
                Action::Close,
            ]
        );
    }

    #[test]
    fn typing_filters_and_escape_clears_first() {
        let mut h = harness(sample(), vec2(1280.0, 800.0));
        h.event(Event::Text("bench".into()));
        h.step();
        h.step();
        assert_eq!(h.state().st.search, "bench");
        assert_eq!(selected(&h), (1, Some(0)));
        assert!(h.query_by_label("edge").is_none());
        // Backspace edits the search instead of closing the tab.
        press(&mut h, Key::Backspace);
        assert_eq!(h.state().st.search, "benc");
        press(&mut h, Key::Escape);
        assert!(h.state().st.search.is_empty() && h.state().actions.is_empty());
        assert!(h.query_by_label("edge").is_some());
        press(&mut h, Key::Escape);
        assert_eq!(h.state().actions, [Action::Close]);
    }

    #[test]
    fn a_search_without_a_match_can_be_cleared() {
        let mut h = harness(sample(), vec2(1280.0, 800.0));
        h.event(Event::Text("zzz".into()));
        h.step();
        h.step();
        press(&mut h, Key::Enter);
        assert!(h.state().actions.is_empty());
        h.get_by_label("Clear search").click();
        h.step();
        h.step();
        assert!(h.query_by_label("edge").is_some());
    }

    #[test]
    fn without_tabs_it_offers_a_new_one() {
        let mut h = harness(WorkspaceState::default().workspaces, vec2(900.0, 600.0));
        h.get_by_label("New tab").click();
        h.step();
        h.step();
        press(&mut h, Key::Enter);
        assert_eq!(
            h.state().actions,
            [Action::NewTab { ws: 0 }, Action::NewTab { ws: 0 }]
        );
    }

    #[test]
    fn the_selection_scrolls_into_view() {
        let mut ws = sample();
        ws[0].tabs = (0..30)
            .map(|i| {
                tab(
                    100 + i,
                    &format!("tab {i}"),
                    SessionProfile::local_default(),
                )
            })
            .collect();
        let mut h = harness(ws, vec2(900.0, 600.0));
        assert!(h.query_by_label("tab 29").is_none(), "not painted yet");
        for _ in 0..29 {
            press(&mut h, Key::ArrowRight);
        }
        for _ in 0..60 {
            h.step();
        }
        let r = h.get_by_label("tab 29").rect();
        assert!(r.top() >= 0.0 && r.bottom() <= 600.0, "{r:?}");
    }
}
