//! The window frame: on macOS the content runs under a transparent title bar
//! and the tab strip sits in the title-bar row beside the traffic lights.

use crate::shortcuts::Os;

/// Height of the title-bar row on macOS (the tab strip lives in it).
pub const TITLE_ROW_H: f32 = 38.0;

/// Room kept free on the left of the title-bar row for the traffic lights.
pub fn title_inset(os: Os, fullscreen: bool) -> f32 {
    match os {
        Os::Mac if !fullscreen => 78.0,
        _ => 0.0,
    }
}

/// Height of the tab strip.
pub fn strip_height(os: Os) -> f32 {
    match os {
        Os::Mac => TITLE_ROW_H,
        Os::Other => 36.0,
    }
}

/// Makes `rect` move the window when dragged and zoom it when double-clicked
/// (macOS only: elsewhere the native title bar does this).
pub fn drag_region(ui: &egui::Ui, rect: egui::Rect, os: Os) {
    drag_region_id(ui, rect, os, "window-drag");
}

/// `drag_region` with its own id, for several regions in one Ui.
pub fn drag_region_id(ui: &egui::Ui, rect: egui::Rect, os: Os, id: &str) {
    if os != Os::Mac {
        return;
    }
    let resp = ui.interact(rect, ui.scope_id().with(id), egui::Sense::click_and_drag());
    if resp.double_clicked() {
        let max = ui.ctx().input(|i| i.viewport().maximized.unwrap_or(false));
        ui.ctx()
            .send_viewport_cmd(egui::ViewportCommand::Maximized(!max));
    } else if resp.drag_started() {
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
    }
}

/// Whether the window is in full screen.
pub fn fullscreen(ctx: &egui::Context) -> bool {
    ctx.input(|i| i.viewport().fullscreen.unwrap_or(false))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shortcuts::Os;

    #[test]
    fn title_inset_by_os_and_fullscreen() {
        assert_eq!(title_inset(Os::Mac, false), 78.0);
        assert_eq!(title_inset(Os::Mac, true), 0.0);
        assert_eq!(title_inset(Os::Other, false), 0.0);
        assert_eq!(title_inset(Os::Other, true), 0.0);
    }

    #[test]
    fn strip_height_by_os() {
        assert_eq!(strip_height(Os::Mac), TITLE_ROW_H);
        assert_eq!(strip_height(Os::Other), 36.0);
    }
}
