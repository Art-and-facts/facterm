//! Headless egui helpers for widget tests.

use egui::{Event, PointerButton, Pos2, RawInput, Rect};

/// Runs `f` for four frames inside `rect`, hovering then clicking at `at`.
/// Returns what `f` returned on every frame.
pub fn click_at<R>(rect: Rect, at: Pos2, mut f: impl FnMut(&mut egui::Ui) -> R) -> Vec<R> {
    let ctx = egui::Context::default();
    let mut out = Vec::new();
    for frame in 0..4 {
        let mut input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1400.0, 900.0))),
            ..Default::default()
        };
        let button = |pressed| Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        match frame {
            1 => input.events.push(Event::PointerMoved(at)),
            2 => input.events.push(button(true)),
            3 => input.events.push(button(false)),
            _ => {}
        }
        let mut o = ctx.run_ui(input, |ui| {
            ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
                out.push(f(ui));
            });
        });
        o.textures_delta.clear();
    }
    out
}
