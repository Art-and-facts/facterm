//! The pane area of one tab: split layout, dividers, pane headers, terminals
//! and connection overlays (baseline spec §9.6).

use crate::session::{PaneStatus, SessionRuntime};
use crate::theme::{self, Tokens};
use egui::{Align2, CursorIcon, FontFamily, FontId, Rect, Sense, Stroke, pos2, vec2};
use facterm_core::layout::{PaneId, Rect01, SplitDir};
use facterm_core::transport::TermSize;
use facterm_core::workspace::Tab;
use facterm_term::model::Match;
use facterm_term::palette;
use facterm_term::view::TerminalView;

pub const HEADER_H: f32 = 20.0;
const DIVIDER_HIT: f32 = 6.0;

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
    SendBreak(PaneId),
    /// Mouse / wheel bytes: never broadcast.
    Pointer(PaneId, Vec<u8>),
    /// Click on a pane's MULTI chip.
    ToggleMultiExclude(PaneId),
    QuickScan(PaneId),
    Analyze(PaneId),
}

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
}

pub struct PaneFrame {
    pub events: Vec<PaneEvent>,
    /// Screen rectangle of each visible pane's terminal area.
    pub rects: Vec<(PaneId, Rect)>,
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

fn status_color(s: &PaneStatus, t: &Tokens) -> egui::Color32 {
    match s {
        PaneStatus::Connected => t.success,
        PaneStatus::Connecting => t.warning,
        PaneStatus::Error(_) => t.destructive,
        PaneStatus::Idle | PaneStatus::Closed => t.muted_fg,
    }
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

pub fn show(
    ui: &mut egui::Ui,
    tab: &mut Tab,
    sessions: &SessionRuntime,
    opts: &PaneOpts<'_>,
    t: &Tokens,
) -> PaneFrame {
    let area = ui.available_rect_before_wrap();
    ui.allocate_rect(area, Sense::hover());
    ui.painter().rect_filled(area, 0.0, palette::BG);
    let mut events = Vec::new();
    let mut rects = Vec::new();

    let zoomed = tab.zoomed.filter(|z| tab.root.contains(*z));
    let layout: Vec<(PaneId, Rect01)> = match zoomed {
        Some(z) => vec![(z, Rect01::FULL)],
        None => tab.root.rects(Rect01::FULL),
    };
    let multi = layout.len() > 1 || opts.multiexec.is_some();
    let enter_pressed = ui.input(|i| i.key_pressed(egui::Key::Enter));
    let nothing_focused = ui.memory(|m| m.focused().is_none());

    for (pane, r01) in &layout {
        let pane = *pane;
        let mut rect = to_px(area, *r01);
        if multi {
            rect = rect.shrink(0.5);
        }
        let active = pane == tab.focused;
        let status = sessions.status(pane);
        let profile = tab.root.profile(pane).cloned();

        // Header.
        if multi {
            let header = Rect::from_min_size(rect.min, vec2(rect.width(), HEADER_H));
            let (bg, fg) = if active {
                (theme::PANE_HEADER_ACTIVE_BG, theme::PANE_HEADER_ACTIVE_FG)
            } else {
                (
                    theme::PANE_HEADER_INACTIVE_BG,
                    theme::PANE_HEADER_INACTIVE_FG,
                )
            };
            let hresp = ui.interact(header, pane_egui_id(pane).with("hdr"), Sense::click());
            if hresp.clicked() {
                events.push(PaneEvent::Focus(pane));
            }
            ui.painter().rect_filled(header, 0.0, bg);
            let font = FontId::new(11.0, FontFamily::Proportional);
            ui.painter().circle_filled(
                header.left_center() + vec2(9.0, 0.0),
                3.0,
                status_color(&status, t),
            );
            let name = profile.as_ref().map(|p| p.name.as_str()).unwrap_or("");
            let label = profile.as_ref().map(|p| p.type_label()).unwrap_or("");
            let name_rect = ui.painter().text(
                header.left_center() + vec2(18.0, 0.0),
                Align2::LEFT_CENTER,
                name,
                font.clone(),
                fg,
            );
            ui.painter().text(
                name_rect.right_center() + vec2(8.0, 0.0),
                Align2::LEFT_CENTER,
                label,
                FontId::new(9.5, FontFamily::Proportional),
                theme::PANE_HEADER_INACTIVE_FG,
            );
            if let Some(mx) = opts.multiexec {
                let hidden = hidden_multi_targets(tab, mx);
                if hidden > 0 {
                    ui.painter().text(
                        header.right_center() - vec2(92.0, 0.0),
                        Align2::RIGHT_CENTER,
                        format!(
                            "+{hidden} hidden pane{} also receive input",
                            if hidden == 1 { "" } else { "s" }
                        ),
                        FontId::new(9.5, FontFamily::Proportional),
                        theme::MULTIEXEC,
                    );
                }
                let included = !mx.excluded.contains(&pane);
                let (text, col) = if included {
                    ("MULTI", theme::MULTIEXEC)
                } else {
                    ("excluded", theme::PANE_HEADER_INACTIVE_FG)
                };
                let chip = Rect::from_center_size(
                    header.right_center() - vec2(56.0, 0.0),
                    vec2(58.0, 14.0),
                );
                let cr = ui.interact(chip, pane_egui_id(pane).with("multi"), Sense::click());
                ui.painter().rect_stroke(
                    chip,
                    3.0,
                    egui::Stroke::new(1.0, col),
                    egui::StrokeKind::Inside,
                );
                ui.painter().text(
                    chip.center(),
                    Align2::CENTER_CENTER,
                    text,
                    FontId::new(9.5, FontFamily::Proportional),
                    col,
                );
                if cr
                    .on_hover_text(if included {
                        "Typing here goes to every MULTI pane. Click to exclude this pane."
                    } else {
                        "Click to include this pane in MultiExec"
                    })
                    .clicked()
                {
                    events.push(PaneEvent::ToggleMultiExclude(pane));
                }
            }
            let x =
                Rect::from_center_size(header.right_center() - vec2(10.0, 0.0), vec2(14.0, 14.0));
            let xr = ui.interact(x, pane_egui_id(pane).with("close"), Sense::click());
            ui.painter().text(
                x.center(),
                Align2::CENTER_CENTER,
                "×",
                font,
                if xr.hovered() { t.destructive } else { fg },
            );
            if xr.on_hover_text("Close pane").clicked() {
                events.push(PaneEvent::Close(pane));
            }
            rect.min.y += HEADER_H;
        }

        let term_rect = rect.shrink2(vec2(4.0, 2.0));
        rects.push((pane, term_rect));
        if let Some(mx) = opts.multiexec
            && !mx.excluded.contains(&pane)
        {
            let frame = to_px(area, *r01).shrink(1.0);
            ui.painter().rect_stroke(
                frame,
                0.0,
                egui::Stroke::new(2.0, theme::MULTIEXEC),
                egui::StrokeKind::Inside,
            );
        }

        match sessions.model(pane) {
            Some(model) => {
                let mut child = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(term_rect)
                        .id_salt(("pane-ui", pane.0)),
                );
                let mut view =
                    TerminalView::new(&model, opts.font_size, pane_egui_id(pane), active)
                        .grab_focus(opts.grab_focus == Some(pane))
                        .auto_focus(opts.terminal_autofocus)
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
                let has_selection = facterm_term::view::selection_text(&model.lock()).is_some();
                let breakable = profile.as_ref().is_some_and(|p| {
                    matches!(
                        p.kind,
                        facterm_core::profile::SessionKind::Telnet(_)
                            | facterm_core::profile::SessionKind::Serial(_)
                    )
                });
                out.response.context_menu(|ui| {
                    ui.set_min_width(180.0);
                    if ui
                        .add_enabled(has_selection, egui::Button::new("Copy"))
                        .clicked()
                    {
                        events.push(PaneEvent::Copy(pane));
                        ui.close();
                    }
                    if ui.button("Paste").clicked() {
                        events.push(PaneEvent::Paste(pane));
                        ui.close();
                    }
                    if ui.button("Select all").clicked() {
                        events.push(PaneEvent::SelectAll(pane));
                        ui.close();
                    }
                    ui.separator();
                    if ui.button("Clear").clicked() {
                        events.push(PaneEvent::Clear(pane));
                        ui.close();
                    }
                    if ui.button("Find…").clicked() {
                        events.push(PaneEvent::Find(pane));
                        ui.close();
                    }
                    if breakable
                        && ui
                            .button("Send BREAK")
                            .on_hover_text("Serial break / Telnet BRK (e.g. password recovery)")
                            .clicked()
                    {
                        events.push(PaneEvent::SendBreak(pane));
                        ui.close();
                    }
                    ui.separator();
                    if ui
                        .button("Quick scan device output")
                        .on_hover_text("Find interfaces and the device in this output, offline")
                        .clicked()
                    {
                        events.push(PaneEvent::QuickScan(pane));
                        ui.close();
                    }
                    if ui
                        .button("Analyze device with AI…")
                        .on_hover_text("Send the last 400 lines, redacted, to your AI provider")
                        .clicked()
                    {
                        events.push(PaneEvent::Analyze(pane));
                        ui.close();
                    }
                    ui.separator();
                    if ui.button("Split right").clicked() {
                        events.push(PaneEvent::SplitRight(pane));
                        ui.close();
                    }
                    if ui.button("Split down").clicked() {
                        events.push(PaneEvent::SplitDown(pane));
                        ui.close();
                    }
                    if ui.button("Reconnect").clicked() {
                        events.push(PaneEvent::Connect(pane));
                        ui.close();
                    }
                    ui.separator();
                    if ui
                        .button(egui::RichText::new("Close pane").color(t.destructive))
                        .clicked()
                    {
                        events.push(PaneEvent::Close(pane));
                        ui.close();
                    }
                });
                overlay(ui, &status, term_rect, pane, &mut events, t);
            }
            None => {
                // Idle: not connected yet.
                let resp = ui.interact(term_rect, pane_egui_id(pane).with("idle"), Sense::click());
                if resp.clicked() {
                    events.push(PaneEvent::Focus(pane));
                }
                let c = term_rect.center();
                ui.painter().text(
                    c,
                    Align2::CENTER_CENTER,
                    "Not connected",
                    FontId::new(13.0, FontFamily::Proportional),
                    theme::PANE_HEADER_ACTIVE_FG,
                );
                let btn = Rect::from_center_size(c + vec2(0.0, 30.0), vec2(110.0, 26.0));
                let mut child = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(btn)
                        .id_salt(("idle-btn", pane.0)),
                );
                if child
                    .add_sized(btn.size(), egui::Button::new("Connect (Enter)"))
                    .clicked()
                    || (active && enter_pressed && nothing_focused)
                {
                    events.push(PaneEvent::Connect(pane));
                }
            }
        }

        if active && multi {
            ui.painter().rect_stroke(
                to_px(area, *r01).shrink(1.0),
                0.0,
                Stroke::new(1.0, t.primary.gamma_multiply(0.7)),
                egui::StrokeKind::Inside,
            );
        }
    }

    // Dividers.
    if zoomed.is_none() {
        for (i, d) in tab.root.dividers(Rect01::FULL).into_iter().enumerate() {
            let region = to_px(area, d.region);
            let (line, hit, cursor) = match d.dir {
                SplitDir::Row => {
                    let x = region.left() + region.width() * d.ratio;
                    (
                        [pos2(x, region.top()), pos2(x, region.bottom())],
                        Rect::from_center_size(
                            pos2(x, region.center().y),
                            vec2(DIVIDER_HIT, region.height()),
                        ),
                        CursorIcon::ResizeColumn,
                    )
                }
                SplitDir::Col => {
                    let y = region.top() + region.height() * d.ratio;
                    (
                        [pos2(region.left(), y), pos2(region.right(), y)],
                        Rect::from_center_size(
                            pos2(region.center().x, y),
                            vec2(region.width(), DIVIDER_HIT),
                        ),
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
            let color = if resp.hovered() || resp.dragged() {
                t.primary
            } else {
                egui::Color32::from_white_alpha(26)
            };
            ui.painter().line_segment(line, Stroke::new(1.0, color));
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

    PaneFrame { events, rects }
}

fn overlay(
    ui: &egui::Ui,
    status: &PaneStatus,
    rect: Rect,
    pane: PaneId,
    events: &mut Vec<PaneEvent>,
    t: &Tokens,
) {
    let small = FontId::new(11.0, FontFamily::Proportional);
    match status {
        PaneStatus::Connecting => {
            ui.painter().text(
                rect.right_top() + vec2(-8.0, 6.0),
                Align2::RIGHT_TOP,
                "↻ connecting",
                small,
                theme::PANE_HEADER_INACTIVE_FG,
            );
        }
        PaneStatus::Closed | PaneStatus::Error(_) => {
            let (dot, msg) = match status {
                PaneStatus::Error(e) => (t.destructive, format!("Connection failed: {e}")),
                _ => (theme::PANE_HEADER_INACTIVE_FG, "Session closed".to_string()),
            };
            let msg: String = msg.chars().take(90).collect();
            let text_w = ui.fonts_mut(|f| {
                f.layout_no_wrap(msg.clone(), small.clone(), egui::Color32::WHITE)
                    .size()
                    .x
            });
            let w = text_w + 150.0;
            let chip =
                Rect::from_min_size(rect.right_bottom() - vec2(w + 10.0, 38.0), vec2(w, 30.0));
            ui.painter().rect(
                chip,
                4.0,
                theme::PANE_HEADER_ACTIVE_BG,
                Stroke::new(1.0, egui::Color32::from_white_alpha(26)),
                egui::StrokeKind::Inside,
            );
            ui.painter()
                .circle_filled(chip.left_center() + vec2(12.0, 0.0), 3.5, dot);
            ui.painter().text(
                chip.left_center() + vec2(22.0, 0.0),
                Align2::LEFT_CENTER,
                &msg,
                small.clone(),
                egui::Color32::from_rgb(0x9a, 0xa2, 0xab),
            );
            let btn = Rect::from_min_size(chip.right_top() + vec2(-118.0, 3.0), vec2(112.0, 24.0));
            let r = ui.interact(btn, pane_egui_id(pane).with("reconnect"), Sense::click());
            ui.painter().rect_filled(
                btn,
                3.0,
                if r.hovered() {
                    t.primary
                } else {
                    t.primary.gamma_multiply(0.8)
                },
            );
            ui.painter().text(
                btn.center(),
                Align2::CENTER_CENTER,
                "Reconnect (Enter)",
                small,
                egui::Color32::WHITE,
            );
            if r.clicked() {
                events.push(PaneEvent::Connect(pane));
            }
        }
        _ => {}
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
