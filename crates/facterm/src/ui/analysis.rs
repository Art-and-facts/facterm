//! Device analysis dialog (baseline §9.12): Quick scan or AI result.

use crate::ai::{Analysis, AnalysisKind};
use crate::theme::Tokens;
use crate::ui::{icons, kit, tool_parts as parts};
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
    let modal = egui::Modal::new(egui::Id::unique("device-analysis"))
        .frame(parts::dialog_frame(t))
        .show(ctx, |ui| {
            ui.set_width(768.0_f32.min(ctx.content_rect().width() - 80.0));
            ui.horizontal(|ui| {
                kit::title(ui, "Device analysis");
                if matches!(a.result, Some(Ok(_))) {
                    let how = match a.kind {
                        AnalysisKind::Quick => "Quick scan",
                        AnalysisKind::Ai => "Read by AI",
                    };
                    ui.label(parts::meta(how, t));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if kit::icon_button(ui, icons::X, "Close", false, t).clicked() {
                        out = Some(AnalysisAction::Close);
                    }
                });
            });
            ui.add_space(4.0);
            match &a.result {
                None => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Reading the session output…");
                    });
                }
                Some(Err(e)) => parts::error(ui, e, t),
                Some(Ok(d)) => {
                    let max_h = (ctx.content_rect().height() - 190.0).max(160.0);
                    egui::ScrollArea::vertical()
                        .max_height(max_h)
                        .show(ui, |ui| result(ui, d, t));
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        let export =
                            kit::secondary_button_icon(ui, icons::EXPORT, "Export JSON…", t);
                        let copy = kit::secondary_button_icon(ui, icons::COPY, "Copy as JSON", t);
                        if !export.clicked() && !copy.clicked() {
                            return;
                        }
                        let json = serde_json::to_string_pretty(d).unwrap_or_default();
                        out = Some(if copy.clicked() {
                            AnalysisAction::CopyJson(json)
                        } else {
                            AnalysisAction::ExportJson {
                                name: file_name(d),
                                json,
                            }
                        });
                    });
                }
            }
        });
    if modal.should_close() && out.is_none() {
        out = Some(AnalysisAction::Close);
    }
    out
}

fn result(ui: &mut egui::Ui, d: &DeviceAnalysis, t: &Tokens) {
    kit::card(ui, t, |ui| {
        let (rect, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 44.0), egui::Sense::hover());
        let facts = [
            ("Vendor", &d.vendor),
            ("Model", &d.model),
            ("System", &d.os_version),
            ("Host name", &d.hostname),
        ];
        for (r, (name, value)) in parts::columns(rect, [0.0; 4]).into_iter().zip(facts) {
            let (top, bottom) = r.split_top_bottom_at_fraction(0.45);
            parts::cell(ui, top, parts::meta(name, t), false);
            let value = if value.is_empty() { "Unknown" } else { value };
            parts::cell(ui, bottom, value, false).on_hover_text(value);
        }
    });
    ui.add_space(8.0);
    kit::section_header(ui, &format!("Interfaces ({})", d.interfaces.len()), t);
    kit::card(ui, t, |ui| {
        if d.interfaces.is_empty() {
            parts::help(ui, "None found in this session.", t);
        } else {
            interfaces(ui, d, t);
        }
    });
    ui.add_space(8.0);
    kit::section_header(ui, "Neighbors", t);
    kit::card(ui, t, |ui| {
        if d.neighbors.is_empty() {
            parts::help(
                ui,
                "None found. Run a CDP or LLDP neighbor command in the session, then analyze it again.",
                t,
            );
        } else {
            topology(ui, d, t);
        }
    });
    if !d.notes.is_empty() {
        ui.add_space(8.0);
        kit::section_header(ui, "Notes", t);
        for n in &d.notes {
            ui.add(egui::Label::new(format!("• {n}")).wrap());
        }
    }
}

fn interfaces(ui: &mut egui::Ui, d: &DeviceAnalysis, t: &Tokens) {
    const W: [f32; 4] = [190.0, 104.0, 150.0, 0.0];
    ui.spacing_mut().item_spacing.y = 0.0;
    parts::table_header(
        ui,
        W,
        [
            ("Name", false),
            ("Status", false),
            ("IP address", false),
            ("Description", false),
        ],
        t,
    );
    for i in &d.interfaces {
        let (rect, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 26.0), egui::Sense::hover());
        if ui.rect_contains_pointer(rect) {
            ui.painter().rect_filled(
                rect,
                crate::theme::RADIUS_S,
                t.selected().gamma_multiply(0.5),
            );
        }
        let [name, status, ip, about] = parts::columns(rect.shrink2(egui::vec2(8.0, 0.0)), W);
        parts::cell(ui, name, parts::mono(&i.name), false);
        let (words, color) = match i.status {
            IfaceStatus::Up => ("Up", t.success),
            IfaceStatus::Down => ("Down", t.danger),
            IfaceStatus::AdminDown => ("Admin down", t.text_dim),
            IfaceStatus::Unknown => ("Unknown", t.text_dim),
        };
        let mut at = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(status)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        parts::status(&mut at, color, words, t);
        parts::cell(ui, ip, parts::mono(i.ip.as_deref().unwrap_or("—")), false);
        parts::cell(ui, about, i.description.as_deref().unwrap_or("—"), false);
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
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, 260.0), egui::Sense::hover());
    let p = ui.painter_at(rect);
    let c = rect.center();
    let r = (w.min(260.0) / 2.0 - 70.0)
        .max(40.0)
        .max(rect.height() / 2.0 - 40.0)
        .min(rect.height() / 2.0 - 20.0);
    let rx = (w / 2.0 - 70.0).max(r);
    let font = egui::FontId::proportional(kit::META);
    let n = d.neighbors.len();
    let mut nodes = Vec::new();
    let mut links = Vec::new();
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
        let ports = p.layout_no_wrap(
            format!("{lp} ↔ {rp}"),
            egui::FontId::monospace(11.0),
            t.text_dim,
        );
        // A gap in the line keeps the ports readable.
        let gap = egui::Rect::from_center_size(mid, ports.size() + egui::vec2(8.0, 2.0));
        links.push((gap, ports));
        nodes.push((pos, nb));
    }
    for (gap, ports) in links {
        p.rect_filled(gap, 4.0, t.surface);
        p.galley(gap.center() - ports.size() / 2.0, ports, t.text_dim);
    }
    let centre = egui::Rect::from_center_size(c, egui::vec2(140.0, 40.0));
    p.rect_filled(centre, crate::theme::RADIUS_S, t.accent);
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
        t.on_accent,
    );
    for (pos, nb) in nodes {
        let card = egui::Rect::from_center_size(pos, egui::vec2(120.0, 32.0));
        p.rect_filled(card, crate::theme::RADIUS_S, t.field);
        kit::hairline(&p, card, crate::theme::RADIUS_S, t.border);
        p.text(
            pos,
            egui::Align2::CENTER_CENTER,
            trunc(&nb.remote_device, 16),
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
