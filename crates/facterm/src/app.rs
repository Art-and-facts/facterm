//! Top-level application state and frame layout.

use crate::session::{PaneStatus, SessionRuntime};
use facterm_core::layout::PaneId;
use facterm_core::profile::SessionProfile;
use facterm_term::view::TerminalView;

pub struct FactermApp {
    _rt: tokio::runtime::Runtime,
    sessions: SessionRuntime,
    pane: PaneId,
    font_size: f32,
    smoke: crate::smoke::Smoke,
}

impl FactermApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> FactermApp {
        crate::fonts::install_fonts(&cc.egui_ctx);
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("facterm-io")
            .enable_all()
            .build()
            .expect("tokio runtime");
        let sessions = SessionRuntime::new(rt.handle().clone(), cc.egui_ctx.clone());
        FactermApp {
            _rt: rt,
            sessions,
            pane: PaneId(1),
            font_size: 13.0,
            smoke: crate::smoke::Smoke::from_env(),
        }
    }
}

impl eframe::App for FactermApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.smoke.tick(ui.ctx());
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(facterm_term::palette::BG)
                    .inner_margin(4.0),
            )
            .show(ui, |ui| {
                let pane = self.pane;
                if self.sessions.status(pane) == PaneStatus::Idle {
                    let cell = TerminalView::cell_size(ui.ctx(), self.font_size);
                    let size = facterm_term::view::grid_size(ui.available_size(), cell)
                        .unwrap_or_default();
                    self.sessions
                        .start(pane, &SessionProfile::local_default(), size);
                }
                let Some(model) = self.sessions.model(pane) else {
                    return;
                };
                let out = TerminalView::new(
                    &model,
                    self.font_size,
                    egui::Id::unique(("pane", pane.0)),
                    true,
                )
                .show(ui);
                if let Some(s) = out.resized {
                    self.sessions.resize(pane, s);
                }
                if self.sessions.status(pane) == PaneStatus::Connected
                    && let Some(text) = self.smoke.input.take()
                {
                    self.sessions.input(pane, text.into_bytes());
                }
                if !out.input.is_empty() {
                    self.sessions.input(pane, out.input);
                }
            });
    }

    fn on_exit(&mut self) {
        self.sessions.close_all();
    }
}
