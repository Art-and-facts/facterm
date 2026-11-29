//! Device analysis dialog (baseline §9.12): Quick scan or AI result.

use crate::ai::{Analysis, AnalysisKind};
use crate::theme::Tokens;
use facterm_core::parsers::{DeviceAnalysis, IfaceStatus};

pub enum AnalysisAction {
    Close,
    CopyJson(String),
    ExportJson { name: String, json: String },
}

pub fn file_name(a: &DeviceAnalysis) -> String {
    let host = a.hostname.trim();
    let base = if host.is_empty() || host == "unknown" {
        "device"
    } else {
        host
    };
    let safe: String = base
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || "-_.".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect();
    format!("{safe}-analysis.json")
}

pub fn show(ctx: &egui::Context, a: &Analysis, t: &Tokens) -> Option<AnalysisAction> {
    let mut out = None;
    let modal = egui::Modal::new(egui::Id::unique("device-analysis")).show(ctx, |ui| {
        ui.set_width(768.0_f32.min(ctx.content_rect().width() - 48.0));
        ui.horizontal(|ui| {
            ui.heading("Device analysis");
            if matches!(a.result, Some(Ok(_))) {
                let pill = if a.kind == AnalysisKind::Quick {
                    "QUICK SCAN"
                } else {
                    "AI"
                };
                ui.label(
                    egui::RichText::new(pill)
                        .size(10.0)
                        .strong()
                        .color(t.accent),
                );
            }
        });
        ui.add_space(6.0);
        match &a.result {
            None => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Analyzing session output…");
                });
            }
            Some(Err(e)) => {
                ui.add(
                    egui::Label::new(egui::RichText::new(format!("⚠ {e}")).color(t.danger)).wrap(),
                );
            }
            Some(Ok(d)) => {
                let max_h = ctx.content_rect().height() * 0.7;
                egui::ScrollArea::vertical()
                    .max_height(max_h)
                    .show(ui, |ui| result(ui, d, t));
            }
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if let Some(Ok(d)) = &a.result {
                let json = serde_json::to_string_pretty(d).unwrap_or_default();
                if crate::ui::kit::secondary_button_icon(
                    ui,
                    crate::ui::icons::DOWNLOAD,
                    "Export JSON…",
                    &crate::ui::kit::tokens(ui),
                )
                .clicked()
                {
                    out = Some(AnalysisAction::ExportJson {
                        name: file_name(d),
                        json: json.clone(),
                    });
                }
                if crate::ui::kit::secondary_button_icon(
                    ui,
                    crate::ui::icons::COPY,
                    "Copy as JSON",
                    &crate::ui::kit::tokens(ui),
                )
                .clicked()
                {
                    out = Some(AnalysisAction::CopyJson(json));
                }
            }
            if crate::ui::kit::secondary_button(ui, "Close", &crate::ui::kit::tokens(ui)).clicked()
            {
                out = Some(AnalysisAction::Close);
            }
        });
    });
    if modal.should_close() && out.is_none() {
        out = Some(AnalysisAction::Close);
    }
    out
}

fn result(ui: &mut egui::Ui, d: &DeviceAnalysis, t: &Tokens) {
    ui.horizontal_wrapped(|ui| {
        for (k, v) in [
            ("Vendor", &d.vendor),
            ("Model", &d.model),
            ("OS", &d.os_version),
            ("Hostname", &d.hostname),
        ] {
            egui::Frame::new()
                .fill(t.field)
                .corner_radius(4.0)
                .inner_margin(egui::Margin::symmetric(8, 3))
                .show(ui, |ui| {
                    ui.label(
                        egui::RichText::new(format!("{k}: "))
                            .color(t.text_dim)
                            .size(11.0),
                    );
                    ui.label(
                        egui::RichText::new(if v.is_empty() { "unknown" } else { v.as_str() })
                            .size(11.0),
                    );
                });
        }
    });
    ui.add_space(8.0);
    ui.strong(format!("Interfaces ({})", d.interfaces.len()));
    if d.interfaces.is_empty() {
        ui.label(egui::RichText::new("None found.").color(t.text_dim));
    } else {
        egui::Grid::new("analysis-ifaces")
            .striped(true)
            .num_columns(4)
            .spacing([14.0, 4.0])
            .show(ui, |ui| {
                for h in ["Name", "Status", "IP address", "Description"] {
                    ui.label(egui::RichText::new(h).color(t.text_dim).size(11.0));
                }
                ui.end_row();
                for i in &d.interfaces {
                    ui.monospace(&i.name);
                    let (label, color) = match i.status {
                        IfaceStatus::Up => ("up", t.success),
                        IfaceStatus::Down => ("down", t.danger),
                        IfaceStatus::AdminDown => ("admin down", t.text_dim),
                        IfaceStatus::Unknown => ("unknown", t.text_dim),
                    };
                    egui::Frame::new()
                        .fill(color.gamma_multiply(0.15))
                        .corner_radius(8.0)
                        .inner_margin(egui::Margin::symmetric(6, 1))
                        .show(ui, |ui| {
                            ui.label(egui::RichText::new(label).color(color).size(11.0));
                        });
                    ui.monospace(i.ip.as_deref().unwrap_or("—"));
                    ui.label(i.description.as_deref().unwrap_or("—"));
                    ui.end_row();
                }
            });
    }
    ui.add_space(8.0);
    ui.strong("Neighbor topology");
    if d.neighbors.is_empty() {
        ui.label(
            egui::RichText::new("No CDP/LLDP neighbor data found in this session.")
                .color(t.text_dim),
        );
    } else {
        topology(ui, d, t);
    }
    if !d.notes.is_empty() {
        ui.add_space(8.0);
        ui.strong("Notes");
        for n in &d.notes {
            ui.label(format!("• {n}"));
        }
    }
}

fn trunc(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(n - 1).collect::<String>())
    }
}

/// The device in the middle, neighbours on a circle (§9.12).
fn topology(ui: &mut egui::Ui, d: &DeviceAnalysis, t: &Tokens) {
    let w = ui.available_width().min(640.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, 260.0), egui::Sense::hover());
    let p = ui.painter_at(rect);
    let c = rect.center();
    let r = (w.min(260.0) / 2.0 - 70.0)
        .max(40.0)
        .max(rect.height() / 2.0 - 40.0)
        .min(rect.height() / 2.0 - 20.0);
    let rx = (w / 2.0 - 70.0).max(r);
    let font = egui::FontId::proportional(11.0);
    let n = d.neighbors.len();
    let mut nodes = Vec::new();
    for (i, nb) in d.neighbors.iter().enumerate() {
        let a = -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::TAU / n as f32;
        let pos = c + egui::vec2(rx * a.cos(), r * a.sin());
        p.line_segment([c, pos], egui::Stroke::new(1.0, t.border));
        let mid = c + (pos - c) * 0.5;
        let lp = if nb.local_port.is_empty() {
            "?"
        } else {
            &nb.local_port
        };
        let rp = if nb.remote_port.is_empty() {
            "?"
        } else {
            &nb.remote_port
        };
        p.text(
            mid,
            egui::Align2::CENTER_CENTER,
            format!("{lp} ↔ {rp}"),
            egui::FontId::monospace(10.0),
            t.text_dim,
        );
        nodes.push((pos, nb));
    }
    let centre = egui::Rect::from_center_size(c, egui::vec2(140.0, 40.0));
    p.rect_filled(centre, 6.0, t.accent);
    let host = if d.hostname.is_empty() || d.hostname == "unknown" {
        "This device"
    } else {
        &d.hostname
    };
    p.text(
        c,
        egui::Align2::CENTER_CENTER,
        trunc(host, 20),
        font.clone(),
        egui::Color32::WHITE,
    );
    for (pos, nb) in nodes {
        let card = egui::Rect::from_center_size(pos, egui::vec2(120.0, 32.0));
        p.rect_filled(card, 6.0, t.card);
        p.rect_stroke(
            card,
            6.0,
            egui::Stroke::new(1.0, t.border),
            egui::StrokeKind::Inside,
        );
        p.text(
            pos,
            egui::Align2::CENTER_CENTER,
            trunc(&nb.remote_device, 18),
            font.clone(),
            t.text,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_name_from_hostname() {
        let mut d = DeviceAnalysis {
            vendor: "Cisco".into(),
            model: String::new(),
            os_version: String::new(),
            hostname: "core-sw/01".into(),
            interfaces: vec![],
            neighbors: vec![],
            notes: vec![],
        };
        assert_eq!(file_name(&d), "core-sw_01-analysis.json");
        d.hostname = "unknown".into();
        assert_eq!(file_name(&d), "device-analysis.json");
    }
}
