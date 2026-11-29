//! Command palette (baseline §9.8): go to a tab, open a session, run a command.

use crate::theme::Tokens;
use facterm_core::palette::rank;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Tab { ws: usize, tab: usize },
    Session(String),
    Local,
    Workspace(usize),
    Command(crate::shortcuts::AppCommand),
}

#[derive(Debug, Clone)]
pub struct Item {
    pub label: String,
    pub detail: String,
    pub hint: String,
    pub target: Target,
}

pub struct Palette {
    pub items: Vec<Item>,
    pub query: String,
    pub selected: usize,
    focus: bool,
}

impl Palette {
    pub fn new(items: Vec<Item>) -> Palette {
        Palette {
            items,
            query: String::new(),
            selected: 0,
            focus: true,
        }
    }

    pub fn visible(&self) -> Vec<usize> {
        let pairs: Vec<(String, String)> = self
            .items
            .iter()
            .map(|i| (i.label.clone(), i.detail.clone()))
            .collect();
        rank(&self.query, &pairs)
    }
}

pub enum Outcome {
    Close,
    /// Run the target; `alt` = Shift held (open sessions in a split).
    Run(Target, bool),
}

pub fn show(ctx: &egui::Context, p: &mut Palette, t: &Tokens) -> Option<Outcome> {
    let mut out = None;
    let vis = p.visible();
    if p.selected >= vis.len() {
        p.selected = vis.len().saturating_sub(1);
    }
    let (up, down, enter, shift) = ctx.input(|i| {
        (
            i.key_pressed(egui::Key::ArrowUp),
            i.key_pressed(egui::Key::ArrowDown),
            i.key_pressed(egui::Key::Enter),
            i.modifiers.shift,
        )
    });
    if down && p.selected + 1 < vis.len() {
        p.selected += 1;
    }
    if up {
        p.selected = p.selected.saturating_sub(1);
    }
    let resp = egui::Modal::new(egui::Id::unique("palette"))
        .backdrop_color(egui::Color32::from_black_alpha(100))
        .area(
            egui::Area::new(egui::Id::unique("palette-area"))
                .anchor(egui::Align2::CENTER_TOP, [0.0, 80.0]),
        )
        .show(ctx, |ui| {
            ui.set_width(576.0);
            let r = ui.add_sized(
                [576.0, 28.0],
                egui::TextEdit::singleline(&mut p.query)
                    .hint_text("Go to session, switch tab, run command…"),
            );
            if p.focus {
                r.request_focus();
                p.focus = false;
            }
            if r.changed() {
                p.selected = 0;
            }
            ui.add_space(4.0);
            egui::ScrollArea::vertical()
                .max_height(420.0)
                .show(ui, |ui| {
                    if vis.is_empty() {
                        ui.label(egui::RichText::new("Nothing matches.").color(t.muted_fg));
                    }
                    for (row, &i) in vis.iter().enumerate() {
                        let item = &p.items[i];
                        let sel = row == p.selected;
                        let (rect, resp) = ui.allocate_exact_size(
                            egui::vec2(ui.available_width(), 26.0),
                            egui::Sense::click(),
                        );
                        if sel {
                            ui.painter()
                                .rect_filled(rect, 3.0, t.primary.gamma_multiply(0.25));
                            resp.scroll_to_me(None);
                        } else if resp.hovered() {
                            ui.painter().rect_filled(rect, 3.0, t.accent);
                        }
                        let f = egui::FontId::new(12.5, egui::FontFamily::Proportional);
                        let small = egui::FontId::new(11.0, egui::FontFamily::Proportional);
                        let lr = ui.painter().text(
                            rect.left_center() + egui::vec2(8.0, 0.0),
                            egui::Align2::LEFT_CENTER,
                            &item.label,
                            f,
                            t.foreground,
                        );
                        ui.painter().text(
                            lr.right_center() + egui::vec2(10.0, 0.0),
                            egui::Align2::LEFT_CENTER,
                            &item.detail,
                            small.clone(),
                            t.muted_fg,
                        );
                        ui.painter().text(
                            rect.right_center() - egui::vec2(8.0, 0.0),
                            egui::Align2::RIGHT_CENTER,
                            &item.hint,
                            egui::FontId::new(11.0, egui::FontFamily::Monospace),
                            t.muted_fg,
                        );
                        if resp.hovered() && ui.input(|i| i.pointer.delta() != egui::Vec2::ZERO) {
                            p.selected = row;
                        }
                        if resp.clicked() {
                            out = Some(Outcome::Run(
                                item.target.clone(),
                                ui.input(|i| i.modifiers.shift),
                            ));
                        }
                    }
                });
        });
    if out.is_none()
        && enter
        && let Some(&i) = vis.get(p.selected)
    {
        out = Some(Outcome::Run(p.items[i].target.clone(), shift));
    }
    if out.is_none() && resp.should_close() {
        out = Some(Outcome::Close);
    }
    out
}
