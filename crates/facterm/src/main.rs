#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod ai;
mod ai_client;
mod app;
mod connect;
mod fonts;
mod library;
mod persist;
mod session;
mod settings;
mod shortcuts;
mod smoke;
mod theme;
mod ui;

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("facterm")
            .with_inner_size([1480.0, 920.0])
            .with_min_inner_size([900.0, 560.0]),
        // Ctrl+C/V/X must reach the shell on Windows/Linux; the app maps its own
        // copy/paste shortcuts (Cmd+C/V on macOS, Ctrl+Shift+C/V elsewhere).
        clipboard_shortcuts: false,
        ..Default::default()
    };
    eframe::run_native(
        "facterm",
        options,
        Box::new(|cc| Ok(Box::new(app::FactermApp::new(cc)))),
    )
}
