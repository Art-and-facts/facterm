#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod about_panel;
mod agent;
mod ai;
mod ai_client;
mod app;
mod connect;
mod fonts;
mod headless;
mod icon;
mod library;
mod persist;
mod remote;
mod session;
mod settings;
mod shortcuts;
mod smoke;
mod theme;
mod tools;
mod ui;
#[cfg(test)]
mod ui_tests;

/// The app's data folder (`FACTERM_DATA_DIR` overrides it).
pub fn data_dir() -> std::path::PathBuf {
    std::env::var_os("FACTERM_DATA_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(facterm_core::store::Store::default_dir)
}

fn main() -> eframe::Result<()> {
    // `facterm mcp`: the stdio MCP server that forwards to the running app.
    if std::env::args().nth(1).as_deref() == Some("mcp") {
        let ep = facterm_mcp::shim::Endpoint::load(&data_dir());
        let code = facterm_mcp::shim::run(std::io::stdin().lock(), std::io::stdout(), ep);
        std::process::exit(code);
    }
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("facterm")
        .with_icon(std::sync::Arc::new(icon::app_icon()))
        .with_inner_size([1480.0, 920.0])
        .with_min_inner_size([900.0, 560.0]);
    if cfg!(target_os = "macos") {
        // The tab strip sits in the title-bar row, beside the traffic lights.
        viewport = viewport
            .with_fullsize_content_view(true)
            .with_titlebar_shown(false)
            .with_title_shown(false);
    }
    let options = eframe::NativeOptions {
        viewport,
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
