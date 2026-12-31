//! The pane area of one tab: every pane is a card on the window's ground,
//! with its header, terminal and connection overlay (after Tern's "Tiles").

use crate::session::{PaneStatus, SessionRuntime};
use crate::shortcuts::{AppCommand, Os, label};
use crate::theme::Tokens;
use crate::ui::{icons, kit};
use egui::{Align2, Color32, CornerRadius, CursorIcon, FontId, Rect, Sense, Stroke, pos2, vec2};
use facterm_core::layout::{PaneId, Rect01, SplitDir};
use facterm_core::transport::TermSize;
use facterm_core::workspace::Tab;
use facterm_term::model::Match;
use facterm_term::palette::Palette;
use facterm_term::view::{CursorStyle, TerminalView};

pub const HEADER_H: f32 = 28.0;
/// Space between two cards; it is also what you grab to resize them.
pub const GAP: f32 = 6.0;
/// Room between a card's edge and its text. The right side is narrower
/// because the scrollbar lives there.
const PAD_LEFT: f32 = 10.0;
const PAD_RIGHT: f32 = 6.0;
const PAD_Y: f32 = 8.0;
/// Corners on the outer edge of the area, and where two cards meet.
const OUTER_RADIUS: u8 = crate::theme::RADIUS_M;
const INNER_RADIUS: u8 = 4;
/// How far the text of a pane without the keyboard fades.
const INACTIVE_FADE: f32 = 0.25;

#[derive(Debug, Clone, PartialEq)]
pub enum PaneEvent {
    Focus(PaneId),
    Close(PaneId),
    Connect(PaneId),
    Input(PaneId, Vec<u8>),
    Resize(PaneId, TermSize),
    SplitRight(PaneId),
    SplitDown(PaneId),
    Copy(PaneId),
    Paste(PaneId),
    SelectAll(PaneId),
    Clear(PaneId),
    Find(PaneId),
    Bell(PaneId),
    RemoteClipboard(String),
    /// Text the user just selected, with "copy on select" on.
    CopyText(String),
    /// A link the user clicked with the command key held.
    OpenLink(String),
    SendBreak(PaneId),
    /// Mouse / wheel bytes: never broadcast.
    Pointer(PaneId, Vec<u8>),
    /// Click on a pane's MultiExec chip.
    ToggleMultiExclude(PaneId),
    /// Maximize / restore button in the header.
    ToggleZoom(PaneId),
    QuickScan(PaneId),
    Analyze(PaneId),
}

/// Payload while a pane is dragged by its header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PaneDrag(pub PaneId);

pub struct PaneOpts<'a> {
    pub font_size: f32,
    /// Pane that should take keyboard focus this frame.
    pub grab_focus: Option<PaneId>,
    /// Find highlights for one pane.
    pub find: Option<(PaneId, &'a [Match], Option<usize>)>,
    /// False while the sidebar or explorer list owns the keyboard.
    pub terminal_autofocus: bool,
    /// MultiExec state while it is on.
    pub multiexec: Option<&'a facterm_core::input::MultiExec>,
    pub highlighter: Option<&'a facterm_core::highlight::Highlighter>,
    pub palette: Palette,
    /// Ground of split panes without the keyboard; `None` keeps the scheme's.
    pub inactive_bg: Option<Color32>,
    /// Fade the text of split panes without the keyboard.
    pub dim_inactive: bool,
    pub cursor: CursorStyle,
    pub copy_on_select: bool,
}

pub struct PaneFrame {
    pub events: Vec<PaneEvent>,
    /// Screen rectangle of each visible pane's terminal area.
    pub rects: Vec<(PaneId, Rect)>,
    /// Screen rectangle of each visible pane's whole card.
    pub cards: Vec<(PaneId, Rect)>,
}

pub fn pane_egui_id(pane: PaneId) -> egui::Id {
    egui::Id::unique(("facterm-pane", pane.0))
}

fn to_px(area: Rect, r: Rect01) -> Rect {
    Rect::from_min_size(
        pos2(
            area.left() + r.x * area.width(),
            area.top() + r.y * area.height(),
        ),
        vec2(r.w * area.width(), r.h * area.height()),
    )
}

/// A pane's card: its share of `area`, less half a gap on the sides where it
/// meets another card.
pub fn card_rect(area: Rect, r: Rect01) -> Rect {
    to_px(area.expand(GAP / 2.0), r).shrink(GAP / 2.0)
}

/// Round on the outer corners of the area, nearly square where cards meet.
pub fn card_corners(r: Rect01) -> CornerRadius {
    const EPS: f32 = 1e-3;
    let (l, t) = (r.x < EPS, r.y < EPS);
    let (right, b) = (r.x + r.w > 1.0 - EPS, r.y + r.h > 1.0 - EPS);
    let c = |outer: bool| if outer { OUTER_RADIUS } else { INNER_RADIUS };
    CornerRadius {
        nw: c(l && t),
        ne: c(right && t),
        sw: c(l && b),
        se: c(right && b),
    }
}

/// Maximize and close show on the focused pane, and on any pane under the pointer.
pub fn header_buttons_visible(hovered: bool, focused: bool) -> bool {
    hovered || focused
}

/// What a pane without a session shows. True when Connect was clicked.
#[allow(clippy::too_many_arguments)]
fn idle_view(
    ui: &mut egui::Ui,
    area: Rect,
    pane: PaneId,
    kind_icon: char,
    name: &str,
    endpoint: &str,
    error: Option<&str>,
    t: &Tokens,
) -> bool {
    let w = 320.0_f32.min(area.width() - 24.0).max(140.0);
    let x = area.center().x;
    let mut y = area.center().y - if error.is_some() { 84.0 } else { 72.0 };
    let p = ui.painter().with_clip_rect(area);
    let tile = Rect::from_center_size(pos2(x, y + 20.0), vec2(40.0, 40.0));
    p.rect_filled(tile, 10.0, t.selected());
    icons::paint(&p, tile.center(), kind_icon, 20.0, t.text);
    y = tile.bottom() + 20.0;
    let mut line = |ui: &egui::Ui, text: &str, font: FontId, color: Color32, step: f32| {
        let text = crate::ui::sidebar::elide(ui, text, &font, w);
        p.text(pos2(x, y), Align2::CENTER_CENTER, text, font, color);
        y += step;
    };
    line(ui, name, kit::semibold(14.0), t.text, 20.0);
    let small = FontId::proportional(kit::META);
    line(ui, endpoint, small.clone(), t.text_dim, 20.0);
    if let Some(e) = error {
        line(ui, e, small, t.danger, 20.0);
    }
    let btn = Rect::from_min_size(pos2(x - 70.0, y + 2.0), vec2(140.0, 30.0));
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(btn)
            .id_salt(("idle-btn", pane.0))
            .layout(egui::Layout::centered_and_justified(
                egui::Direction::LeftToRight,
            )),
    );
    child.set_clip_rect(area.intersect(ui.clip_rect()));
    let label = if error.is_some() {
        "Reconnect"
    } else {
        "Connect"
    };
    kit::primary_button_icon(&mut child, icons::PLUG, label, t)
        .on_hover_text("Enter")
        .clicked()
}

/// Included MultiExec panes of `tab` hidden behind its zoomed pane.
pub fn hidden_multi_targets(tab: &Tab, mx: &facterm_core::input::MultiExec) -> usize {
    match tab.zoomed.filter(|z| tab.root.contains(*z)) {
        Some(z) => tab
            .root
            .leaves()
            .into_iter()
            .filter(|p| *p != z && mx.includes(*p))
            .count(),
        None => 0,
    }
}

/// Whether typing (with MultiExec on) would reach any pane of `tab`.
pub fn tab_has_multi_targets(tab: &Tab, mx: &facterm_core::input::MultiExec) -> bool {
    tab.root.leaves().into_iter().any(|p| mx.includes(p))
}

/// One pane's header, as drawn this frame.
struct Header<'a> {
    pane: PaneId,
    active: bool,
    status: &'a PaneStatus,
    profile: Option<&'a facterm_core::profile::SessionProfile>,
    zoomed: bool,
    /// The tab has other panes (so this one can be maximized or moved).
    split: bool,
    multiexec: Option<&'a facterm_core::input::MultiExec>,
    /// MultiExec panes hidden behind this maximized one.
    hidden: usize,
}

fn header(ui: &mut egui::Ui, rect: Rect, h: &Header, events: &mut Vec<PaneEvent>, t: &Tokens) {
    let pane = h.pane;
    let sense = if h.split && !h.zoomed {
        Sense::click_and_drag()
    } else {
        Sense::click()
    };
    let resp = ui.interact(rect, pane_egui_id(pane).with("hdr"), sense);
    if resp.clicked() || resp.drag_started() {
        events.push(PaneEvent::Focus(pane));
    }
    if resp.double_clicked() && (h.split || h.zoomed) {
        events.push(PaneEvent::ToggleZoom(pane));
    }
    if h.split && !h.zoomed {
        resp.dnd_set_drag_payload(PaneDrag(pane));
    }
    let hovered = ui.rect_contains_pointer(rect);
    let fg = if h.active { t.text } else { t.text_dim };
    let cy = rect.center().y;

    // From the right edge: close, maximize, MultiExec.
    let mut right = rect.right() - 6.0;
    if header_buttons_visible(hovered, h.active) {
        let mut button = |ui: &egui::Ui, icon: char, tip: String, danger: bool| {
            let r = Rect::from_min_size(pos2(right - 22.0, cy - 11.0), vec2(22.0, 22.0));
            let b = ui.interact(r, pane_egui_id(pane).with(icon), Sense::click());
            kit::name(&b, &tip);
            if b.hovered() {
                let wash = if danger {
                    t.danger.gamma_multiply(0.18)
                } else {
                    t.selected()
                };
                ui.painter().rect_filled(r, 5.0, wash);
            }
            let color = match (b.hovered(), danger) {
                (true, true) => t.danger,
                (true, false) => t.text,
                _ => t.text_dim,
            };
            icons::paint(ui.painter(), r.center(), icon, 13.0, color);
            right -= 24.0;
            b.on_hover_text(tip).clicked()
        };
        let os = Os::current();
        let tip = |text: &str, cmd| format!("{text}  ({})", label(cmd, os));
        if button(ui, icons::X, tip("Close pane", AppCommand::ClosePane), true) {
            events.push(PaneEvent::Close(pane));
        }
        if h.split || h.zoomed {
            let (icon, text) = if h.zoomed {
                (icons::ARROWS_IN, "Restore pane")
            } else {
                (icons::ARROWS_OUT, "Maximize pane")
            };
            if button(ui, icon, tip(text, AppCommand::ToggleZoom), false) {
                events.push(PaneEvent::ToggleZoom(pane));
            }
        }
    }
    if let Some(mx) = h.multiexec {
        let included = mx.includes(pane);
        let (text, col) = if included {
            ("Multi", t.multiexec)
        } else {
            ("Excluded", t.text_dim)
        };
        let w = ui.fonts_mut(|f| {
            f.layout_no_wrap(text.to_string(), kit::semibold(10.0), col)
                .size()
                .x
        }) + 10.0;
        // Too narrow for the chip: the pane's outline still shows MultiExec.
        if right - w - 4.0 > rect.left() + 40.0 {
            let chip = kit::chip_at(ui.painter(), pos2(right - w - 4.0, cy), text, col);
            let r = ui.interact(chip, pane_egui_id(pane).with("multi"), Sense::click());
            let tip = if included {
                "Typing here goes to every MultiExec pane. Click to leave this one out."
            } else {
                "Click to include this pane in MultiExec"
            };
            kit::name(&r, tip);
            if r.on_hover_text(tip).clicked() {
                events.push(PaneEvent::ToggleMultiExclude(pane));
            }
            right = chip.left() - 4.0;
        }
        if h.hidden > 0 && right - rect.left() > 320.0 {
            let r = ui.painter().text(
                pos2(right - 4.0, cy),
                Align2::RIGHT_CENTER,
                format!(
                    "+{} hidden pane{} also receive input",
                    h.hidden,
                    if h.hidden == 1 { "" } else { "s" }
                ),
                FontId::proportional(11.0),
                t.multiexec,
            );
            right = r.left() - 4.0;
        }
    }

    // Icon, name, then where it is connected, in the room left.
    let mut x = rect.left() + PAD_LEFT;
    let icon = h
        .profile
        .map(|p| icons::for_kind(&p.kind))
        .unwrap_or(icons::TERMINAL);
    icons::paint(ui.painter(), pos2(x + 7.0, cy), icon, 14.0, fg);
    x += 20.0;
    // A live pane is the normal case and needs no mark.
    if !matches!(h.status, PaneStatus::Connected) {
        kit::status_dot(ui.painter(), pos2(x + 3.0, cy), Some(h.status), t);
        x += 13.0;
    }
    let Some(profile) = h.profile else { return };
    let font = if h.active {
        kit::medium(kit::META)
    } else {
        FontId::proportional(kit::META)
    };
    let name = crate::ui::sidebar::elide(ui, &profile.name, &font, (right - x - 6.0).max(0.0));
    let r = ui
        .painter()
        .text(pos2(x, cy), Align2::LEFT_CENTER, name, font, fg);
    let small = FontId::proportional(kit::META);
    let place = if matches!(
        profile.kind,
        facterm_core::profile::SessionKind::Local { .. }
    ) {
        String::new()
    } else {
        crate::ui::statusbar::endpoint(profile)
    };
    let room = right - r.right() - 16.0;
    if !place.is_empty() && place != profile.name && room > 48.0 {
        let place = crate::ui::sidebar::elide(ui, &place, &small, room);
        ui.painter().text(
            pos2(r.right() + 8.0, cy),
            Align2::LEFT_CENTER,
            place,
            small,
            t.text_dim,
        );
    }
}

fn context_menu(
    ui: &mut egui::Ui,
    pane: PaneId,
    has_selection: bool,
    breakable: bool,
    events: &mut Vec<PaneEvent>,
    t: &Tokens,
) {
    let os = Os::current();
    ui.set_min_width(230.0);
    let mut item = |ui: &mut egui::Ui, icon, text: &str, cmd: Option<AppCommand>, ev| {
        let keys = cmd.map(|c| label(c, os));
        if kit::menu_item(ui, Some(icon), text, keys.as_deref(), t).clicked() {
            events.push(ev);
        }
    };
    use AppCommand as C;
    if has_selection {
        item(
            ui,
            icons::COPY,
            "Copy",
            Some(C::Copy),
            PaneEvent::Copy(pane),
        );
    }
    item(
        ui,
        icons::CLIPBOARD,
        "Paste",
        Some(C::Paste),
        PaneEvent::Paste(pane),
    );
    item(
        ui,
        icons::SELECTION_ALL,
        "Select all",
        None,
        PaneEvent::SelectAll(pane),
    );
    ui.separator();
    item(
        ui,
        icons::SEARCH,
        "Find…",
        Some(C::Find),
        PaneEvent::Find(pane),
    );
    item(
        ui,
        icons::ERASER,
        "Clear",
        Some(C::Clear),
        PaneEvent::Clear(pane),
    );
    if breakable {
        // Serial break / Telnet BRK, e.g. for password recovery.
        item(
            ui,
            icons::LIGHTNING,
            "Send BREAK",
            None,
            PaneEvent::SendBreak(pane),
        );
    }
    ui.separator();
    item(
        ui,
        icons::GAUGE,
        "Quick scan device output",
        None,
        PaneEvent::QuickScan(pane),
    );
    item(
        ui,
        icons::SPARKLE,
        "Analyze device with AI…",
        None,
        PaneEvent::Analyze(pane),
    );
    ui.separator();
    item(
        ui,
        icons::SPLIT_H,
        "Split right",
        Some(C::SplitRight),
        PaneEvent::SplitRight(pane),
    );
    item(
        ui,
        icons::SPLIT_V,
        "Split down",
        Some(C::SplitDown),
        PaneEvent::SplitDown(pane),
    );
    item(
        ui,
        icons::REFRESH,
        "Reconnect",
        Some(C::Reconnect),
        PaneEvent::Connect(pane),
    );
    item(
        ui,
        icons::X,
        "Close pane",
        Some(C::ClosePane),
        PaneEvent::Close(pane),
    );
}

pub fn show(
    ui: &mut egui::Ui,
    tab: &mut Tab,
    sessions: &SessionRuntime,
    opts: &PaneOpts<'_>,
    t: &Tokens,
) -> PaneFrame {
    let area = ui.available_rect_before_wrap();
    ui.allocate_rect(area, Sense::hover());
    let mut events = Vec::new();
    let mut rects = Vec::new();
    let mut cards = Vec::new();

    let zoomed = tab.zoomed.filter(|z| tab.root.contains(*z));
    let layout: Vec<(PaneId, Rect01)> = match zoomed {
        Some(z) => vec![(z, Rect01::FULL)],
        None => tab.root.rects(Rect01::FULL),
    };
    let split = layout.len() > 1;
    let headed = split || zoomed.is_some() || opts.multiexec.is_some();
    let hidden = opts.multiexec.map_or(0, |mx| hidden_multi_targets(tab, mx));
    let enter_pressed = ui.input(|i| i.key_pressed(egui::Key::Enter));
    let nothing_focused = ui.memory(|m| m.focused().is_none());

    for (pane, r01) in &layout {
        let pane = *pane;
        let card = card_rect(area, *r01);
        let radius = card_corners(*r01);
        let active = pane == tab.focused;
        let status = sessions.status(pane);
        let profile = tab.root.profile(pane).cloned();
        let model = sessions.model(pane);
        // A pane that receives MultiExec typing is as awake as the active one.
        let typed_into = active || opts.multiexec.is_some_and(|mx| mx.includes(pane));
        let mut colors = opts.palette;
        if !typed_into && let Some(bg) = opts.inactive_bg {
            colors.bg = bg;
        }
        let fill = if model.is_some() {
            colors.bg
        } else {
            t.surface
        };
        ui.painter().rect_filled(card, radius, fill);
        cards.push((pane, card));

        let mut body = card;
        if headed {
            let rect = Rect::from_min_size(card.min, vec2(card.width(), HEADER_H));
            // On a scheme's own ground the header keeps the interface's
            // colours, so its text reads whatever the scheme.
            if model.is_some() && opts.palette.bg != t.surface {
                let top = CornerRadius {
                    sw: 0,
                    se: 0,
                    ..radius
                };
                ui.painter().rect_filled(rect, top, t.surface);
            }
            let h = Header {
                pane,
                active,
                status: &status,
                profile: profile.as_ref(),
                zoomed: zoomed.is_some(),
                split,
                multiexec: opts.multiexec,
                hidden,
            };
            header(ui, rect, &h, &mut events, t);
            body.min.y += HEADER_H;
        }
        let term_rect = Rect::from_min_max(
            body.min + vec2(PAD_LEFT, if headed { 2.0 } else { PAD_Y }),
            body.max - vec2(PAD_RIGHT, PAD_Y),
        );
        rects.push((pane, term_rect));

        match model {
            Some(model) => {
                {
                    let mut m = model.lock();
                    if m.palette() != colors {
                        m.set_palette(colors);
                    }
                }
                let mut child = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(term_rect)
                        .id_salt(("pane-ui", pane.0)),
                );
                let mut view =
                    TerminalView::new(&model, opts.font_size, pane_egui_id(pane), active)
                        .grab_focus(opts.grab_focus == Some(pane))
                        .auto_focus(opts.terminal_autofocus)
                        .cursor(
                            opts.cursor,
                            facterm_term::palette::readable(t.accent, colors.bg, 2.0),
                        )
                        .fade(if split && opts.dim_inactive && !typed_into {
                            INACTIVE_FADE
                        } else {
                            0.0
                        })
                        .copy_on_select(opts.copy_on_select)
                        .highlighter(opts.highlighter);
                if let Some((fp, matches, idx)) = opts.find
                    && fp == pane
                {
                    view = view.find_highlights(matches, idx);
                }
                let out = view.show(&mut child);
                if out.response.clicked()
                    || out.response.drag_started()
                    || out.response.secondary_clicked()
                {
                    events.push(PaneEvent::Focus(pane));
                }
                if let Some(s) = out.resized {
                    events.push(PaneEvent::Resize(pane, s));
                }
                if let Some(text) = out.clipboard {
                    events.push(PaneEvent::RemoteClipboard(text));
                }
                if let Some(text) = out.selected {
                    events.push(PaneEvent::CopyText(text));
                }
                if let Some(url) = out.open_link {
                    events.push(PaneEvent::OpenLink(url));
                }
                if out.bell {
                    events.push(PaneEvent::Bell(pane));
                }
                let live = matches!(status, PaneStatus::Connected | PaneStatus::Connecting);
                if live && !out.pointer.is_empty() {
                    events.push(PaneEvent::Pointer(pane, out.pointer));
                }
                if !out.input.is_empty() {
                    if live {
                        events.push(PaneEvent::Input(pane, out.input));
                    } else if out.input.contains(&b'\r') {
                        events.push(PaneEvent::Connect(pane));
                    }
                }
                let breakable = profile.as_ref().is_some_and(|p| {
                    matches!(
                        p.kind,
                        facterm_core::profile::SessionKind::Telnet(_)
                            | facterm_core::profile::SessionKind::Serial(_)
                    )
                });
                out.response.context_menu(|ui| {
                    let selected = facterm_term::view::selection_text(&model.lock()).is_some();
                    context_menu(ui, pane, selected, breakable, &mut events, t);
                });
                overlay(ui, &status, term_rect, pane, &mut events, t);
            }
            None => {
                // Idle: not connected yet.
                let resp = ui.interact(body, pane_egui_id(pane).with("idle"), Sense::click());
                if resp.clicked() {
                    events.push(PaneEvent::Focus(pane));
                }
                let kind_icon = profile
                    .as_ref()
                    .map(|p| icons::for_kind(&p.kind))
                    .unwrap_or(icons::TERMINAL);
                let name = profile.as_ref().map(|p| p.name.clone()).unwrap_or_default();
                let endpoint = profile
                    .as_ref()
                    .map(crate::ui::statusbar::endpoint)
                    .unwrap_or_default();
                let error = match &status {
                    PaneStatus::Error(e) => Some(e.as_str()),
                    _ => None,
                };
                if idle_view(ui, body, pane, kind_icon, &name, &endpoint, error, t)
                    || (active && enter_pressed && nothing_focused)
                {
                    events.push(PaneEvent::Connect(pane));
                }
            }
        }

        let multi = opts.multiexec.is_some_and(|mx| mx.includes(pane));
        if multi {
            ui.painter().rect_stroke(
                card,
                radius,
                Stroke::new(1.5, t.multiexec),
                egui::StrokeKind::Inside,
            );
        } else {
            kit::hairline(ui.painter(), card, radius, t.border);
        }
        if active && split {
            kit::focus_edge(ui.painter(), card, radius, t.accent);
        }
    }

    if zoomed.is_none() {
        dividers(ui, area, tab, t);
    }
    PaneFrame {
        events,
        rects,
        cards,
    }
}

/// The gaps between cards: drag to resize, double-click to even out. They
/// show a line only under the pointer.
fn dividers(ui: &mut egui::Ui, area: Rect, tab: &mut Tab, t: &Tokens) {
    let outer = area.expand(GAP / 2.0);
    for (i, d) in tab.root.dividers(Rect01::FULL).into_iter().enumerate() {
        let region = to_px(outer, d.region);
        let (hit, line, cursor) = match d.dir {
            SplitDir::Row => {
                let x = region.left() + region.width() * d.ratio;
                let c = pos2(x, region.center().y);
                (
                    Rect::from_center_size(c, vec2(GAP + 2.0, region.height() - GAP)),
                    Rect::from_center_size(c, vec2(2.0, region.height() - GAP)),
                    CursorIcon::ResizeColumn,
                )
            }
            SplitDir::Col => {
                let y = region.top() + region.height() * d.ratio;
                let c = pos2(region.center().x, y);
                (
                    Rect::from_center_size(c, vec2(region.width() - GAP, GAP + 2.0)),
                    Rect::from_center_size(c, vec2(region.width() - GAP, 2.0)),
                    CursorIcon::ResizeRow,
                )
            }
        };
        let resp = ui
            .interact(
                hit,
                ui.scope_id().with(("divider", tab.id, i)),
                Sense::click_and_drag(),
            )
            .on_hover_cursor(cursor);
        let k = ui.ctx().animate_bool_with_time(
            resp.id.with("h"),
            resp.hovered() || resp.dragged(),
            kit::anim_time(ui.ctx()),
        );
        if k > 0.0 {
            ui.painter()
                .rect_filled(line, 1.0, t.ring().gamma_multiply(k));
        }
        if resp.double_clicked() {
            tab.root.set_ratio(&d.path, 0.5);
        } else if resp.dragged()
            && let Some(p) = resp.interact_pointer_pos()
        {
            let ratio = match d.dir {
                SplitDir::Row => (p.x - region.left()) / region.width(),
                SplitDir::Col => (p.y - region.top()) / region.height(),
            };
            tab.root.set_ratio(&d.path, ratio);
        }
    }
}

/// What a pane says about its connection, over its terminal.
fn overlay(
    ui: &mut egui::Ui,
    status: &PaneStatus,
    rect: Rect,
    pane: PaneId,
    events: &mut Vec<PaneEvent>,
    t: &Tokens,
) {
    let small = FontId::proportional(kit::META);
    let plate = |ui: &egui::Ui, r: Rect, radius: u8| {
        ui.painter().rect_filled(r, radius, t.card);
        kit::hairline(ui.painter(), r, radius, t.border);
    };
    match status {
        PaneStatus::Connecting => {
            let galley = ui
                .painter()
                .layout_no_wrap("Connecting…".into(), small, t.text_dim);
            let r = Rect::from_min_size(
                rect.right_top() - vec2(galley.size().x + 38.0, -2.0),
                vec2(galley.size().x + 34.0, 26.0),
            );
            plate(ui, r, 13);
            let spinner =
                Rect::from_center_size(r.left_center() + vec2(15.0, 0.0), vec2(12.0, 12.0));
            egui::Spinner::new()
                .size(12.0)
                .color(t.warning)
                .paint_at(ui, spinner);
            ui.painter().galley(
                pos2(r.left() + 26.0, r.center().y - galley.size().y / 2.0),
                galley,
                t.text_dim,
            );
        }
        PaneStatus::Closed | PaneStatus::Error(_) => {
            let (icon, color, msg) = match status {
                PaneStatus::Error(e) => (
                    icons::WARNING_CIRCLE,
                    t.danger,
                    format!("Connection failed: {e}"),
                ),
                _ => (icons::INFO, t.text_dim, "Session closed".to_string()),
            };
            let msg = msg.lines().next().unwrap_or_default().to_string();
            let text_w = ui.fonts_mut(|f| {
                f.layout_no_wrap(msg.clone(), small.clone(), t.text)
                    .size()
                    .x
            });
            let w = (text_w + 174.0).min(rect.width() - 8.0);
            if w < 150.0 {
                return;
            }
            let r = Rect::from_min_size(rect.right_bottom() - vec2(w + 4.0, 50.0), vec2(w, 44.0));
            plate(ui, r, crate::theme::RADIUS_M);
            icons::paint(
                ui.painter(),
                r.left_center() + vec2(18.0, 0.0),
                icon,
                16.0,
                color,
            );
            let text = crate::ui::sidebar::elide(ui, &msg, &small, (w - 160.0).max(0.0));
            ui.painter().text(
                r.left_center() + vec2(34.0, 0.0),
                Align2::LEFT_CENTER,
                &text,
                small,
                t.text,
            );
            let btn = Rect::from_min_max(
                pos2(r.right() - 122.0, r.top() + 7.0),
                pos2(r.right() - 7.0, r.bottom() - 7.0),
            );
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(btn)
                    .id_salt(("reconnect", pane.0))
                    .layout(egui::Layout::right_to_left(egui::Align::Center)),
            );
            if kit::primary_button_icon(&mut child, icons::REFRESH, "Reconnect", t)
                .on_hover_text("Enter")
                .clicked()
            {
                events.push(PaneEvent::Connect(pane));
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod card_tests {
    use super::*;

    fn r(x: f32, y: f32, w: f32, h: f32) -> Rect01 {
        Rect01 { x, y, w, h }
    }

    #[test]
    fn cards_fill_the_area_with_one_gap_between_them() {
        let area = Rect::from_min_size(pos2(10.0, 20.0), vec2(800.0, 600.0));
        assert_eq!(card_rect(area, Rect01::FULL), area);
        let left = card_rect(area, r(0.0, 0.0, 0.5, 1.0));
        let right = card_rect(area, r(0.5, 0.0, 0.5, 1.0));
        assert_eq!(left.left(), area.left());
        assert_eq!(right.right(), area.right());
        assert!((right.left() - left.right() - GAP).abs() < 0.01);
        assert_eq!((left.top(), left.bottom()), (area.top(), area.bottom()));
    }

    #[test]
    fn only_the_corners_of_the_area_are_round() {
        assert_eq!(card_corners(Rect01::FULL), CornerRadius::same(OUTER_RADIUS));
        let c = card_corners(r(0.5, 0.5, 0.5, 0.5));
        assert_eq!(
            (c.nw, c.ne, c.sw),
            (INNER_RADIUS, INNER_RADIUS, INNER_RADIUS)
        );
        assert_eq!(c.se, OUTER_RADIUS);
    }
}

#[cfg(test)]
mod multi_tests {
    use super::*;
    use facterm_core::input::MultiExec;
    use facterm_core::layout::{PaneNode, SplitDir};
    use facterm_core::profile::SessionProfile;

    fn tab3() -> Tab {
        let mut root = PaneNode::Leaf {
            pane: PaneId(1),
            profile: SessionProfile::local_default(),
        };
        root.split(
            PaneId(1),
            SplitDir::Row,
            PaneId(2),
            SessionProfile::local_default(),
            false,
        );
        root.split(
            PaneId(2),
            SplitDir::Col,
            PaneId(3),
            SessionProfile::local_default(),
            false,
        );
        Tab {
            id: 9,
            title: None,
            color: None,
            root,
            focused: PaneId(1),
            zoomed: Some(PaneId(1)),
            explorer: false,
        }
    }

    #[test]
    fn zoom_hides_included_panes_and_they_are_counted() {
        let t = tab3();
        let mx = MultiExec {
            on: true,
            excluded: [PaneId(3)].into_iter().collect(),
        };
        assert_eq!(
            hidden_multi_targets(&t, &mx),
            1,
            "pane 2 is included but hidden"
        );
        let mut t2 = t.clone();
        t2.zoomed = None;
        assert_eq!(hidden_multi_targets(&t2, &mx), 0);
        assert!(tab_has_multi_targets(&t, &mx));
        let all_out = MultiExec {
            on: true,
            excluded: [PaneId(1), PaneId(2), PaneId(3)].into_iter().collect(),
        };
        assert!(!tab_has_multi_targets(&t, &all_out));
    }
}

#[cfg(test)]
mod header_tests {
    use super::*;

    #[test]
    fn header_buttons_visible_rules() {
        assert!(header_buttons_visible(true, false));
        assert!(header_buttons_visible(false, true));
        assert!(header_buttons_visible(true, true));
        assert!(!header_buttons_visible(false, false));
    }
}
