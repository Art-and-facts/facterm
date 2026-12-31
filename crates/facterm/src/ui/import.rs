//! Import wizard: choose a source (MobaXterm, Remmina, Royal TS, OpenSSH),
//! preview what will be imported, choose sessions and a merge strategy,
//! import, and read the report. Parsing and merging live in
//! `facterm_core::import::framework`; this file only draws and collects
//! choices.

use crate::theme::Tokens;
use crate::ui::{icons, kit, tool_parts as parts};
use facterm_core::import::SecretState;
use facterm_core::import::framework::{
    Duplicate, ImportFile, MergeStrategy, Parsed, Preview, PreviewRow, Selection, SessionImporter,
};
use facterm_core::library::Library;

/// One instance lives in the app, so the size gap between steps is harmless.
#[allow(clippy::large_enum_variant)]
pub enum Step {
    Choose,
    Preview {
        importer: usize,
        source: String,
        parsed: Parsed,
        preview: Preview,
        sel: Selection,
        filter: String,
    },
    Report(String),
}

pub struct ImportUi {
    pub step: Step,
    pub error: Option<String>,
}

impl Default for ImportUi {
    fn default() -> Self {
        ImportUi {
            step: Step::Choose,
            error: None,
        }
    }
}

pub enum Action {
    /// Apply the selection with this importer.
    Import {
        importer: usize,
        parsed: Box<Parsed>,
        sel: Selection,
    },
}

/// Reads a file the user picked.
pub fn read_file(path: &std::path::Path) -> Result<ImportFile, String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if meta.len() > 64 * 1024 * 1024 {
        return Err(format!("{} is larger than 64 MB.", path.display()));
    }
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(ImportFile::new(path.to_string_lossy(), bytes))
}

/// Every `*.remmina` file of a folder, plus `remmina.pref` when present
/// there or in the usual config folder.
pub fn read_remmina_dir(dir: &std::path::Path) -> Result<Vec<ImportFile>, String> {
    let mut out = Vec::new();
    let rd = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for e in rd.flatten() {
        let p = e.path();
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if name.ends_with(".remmina") || name == "remmina.pref" {
            out.push(read_file(&p)?);
        }
    }
    if !out.iter().any(|f| f.file_name() == "remmina.pref")
        && let Some(cfg) = directories::BaseDirs::new()
            .map(|b| b.config_dir().join("remmina").join("remmina.pref"))
        && cfg.exists()
    {
        out.push(read_file(&cfg)?);
    }
    if !out.iter().any(|f| f.file_name().ends_with(".remmina")) {
        return Err(format!("{} holds no .remmina profile.", dir.display()));
    }
    Ok(out)
}

/// Builds the preview step for `files` read by `importers[i]`.
pub fn preview_step(
    importers: &[Box<dyn SessionImporter>],
    i: usize,
    source: String,
    files: &[ImportFile],
    lib: &Library,
) -> Step {
    let imp = &importers[i];
    let parsed = imp.parse(files);
    let preview = imp.preview(&parsed, lib);
    let mut sel = Selection::defaults(&preview);
    sel.root_folder = format!(
        "Imported/{}",
        imp.name().split(' ').next().unwrap_or("Sessions")
    );
    Step::Preview {
        importer: i,
        source,
        parsed,
        preview,
        sel,
        filter: String::new(),
    }
}

fn source_card(
    ui: &mut egui::Ui,
    imp: &dyn SessionImporter,
    width: f32,
    t: &Tokens,
    buttons: impl FnOnce(&mut egui::Ui),
) {
    let down = egui::Layout::top_down(egui::Align::Min);
    ui.allocate_ui_with_layout(egui::vec2(width, 0.0), down, |ui| {
        kit::card(ui, t, |ui| {
            ui.set_min_height(160.0);
            ui.add_space(6.0);
            ui.label(egui::RichText::new(imp.name()).font(kit::medium(14.0)));
            parts::help(ui, imp.hint(), t);
            ui.add_space(4.0);
            ui.horizontal_wrapped(buttons);
            ui.add_space(6.0);
        });
    });
}

fn state(d: &Duplicate, invalid: bool, t: &Tokens) -> (&'static str, egui::Color32) {
    if invalid {
        return ("Cannot be imported", t.danger);
    }
    match d {
        Duplicate::New => ("New", t.success),
        Duplicate::Same(_) => ("Already saved", t.text_dim),
        Duplicate::NameClash(_) => ("Name exists", t.warning),
    }
}

/// The sources to import from. Returns the one the user pressed.
fn choose(
    ui: &mut egui::Ui,
    importers: &[Box<dyn SessionImporter>],
    t: &Tokens,
) -> Option<(usize, PickHow)> {
    let mut chosen = None;
    parts::help(
        ui,
        "Bring your saved sessions from another client. Nothing is changed until you confirm, and passwords are only stored if you ask.",
        t,
    );
    ui.add_space(4.0);
    let gap = 12.0;
    ui.spacing_mut().item_spacing = egui::vec2(gap, gap);
    let across = if ui.available_width() < 560.0 { 1 } else { 2 };
    let width = (ui.available_width() - gap * (across as f32 - 1.0)) / across as f32;
    for (n, pair) in importers.chunks(across).enumerate() {
        ui.horizontal_top(|ui| {
            for (k, imp) in pair.iter().enumerate() {
                let i = n * across + k;
                source_card(ui, imp.as_ref(), width, t, |ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(8.0, 6.0);
                    if kit::secondary_button_icon(ui, icons::FILE_TEXT, "Choose file…", t).clicked()
                    {
                        chosen = Some((i, PickHow::File));
                    }
                    if imp.id() == "remmina"
                        && kit::secondary_button_icon(
                            ui,
                            icons::FOLDER_SIMPLE,
                            "Profile folder…",
                            t,
                        )
                        .clicked()
                    {
                        chosen = Some((i, PickHow::Folder));
                    }
                    if imp.id() == "openssh"
                        && kit::secondary_button_icon(ui, icons::KEY, "~/.ssh/config", t).clicked()
                    {
                        chosen = Some((i, PickHow::Default));
                    }
                });
            }
        });
    }
    ui.horizontal(|ui| {
        ui.label(parts::meta("Not sure which client wrote the file?", t));
        if kit::secondary_button_icon(ui, icons::SEARCH, "Detect the format of a file…", t)
            .clicked()
        {
            chosen = Some((usize::MAX, PickHow::Detect));
        }
    });
    chosen
}

fn import_options(ui: &mut egui::Ui, preview: &Preview, sel: &mut Selection, t: &Tokens) {
    ui.add_space(4.0);
    parts::form_row(ui, "Into folder", |ui| {
        let width = ui.available_width().min(320.0);
        let edit = egui::TextEdit::singleline(&mut sel.root_folder).hint_text("Top level");
        parts::named(parts::field(ui, edit, width, t), "Into folder");
    });
    parts::form_row(ui, "If it exists", |ui| {
        kit::segmented(
            ui,
            &mut sel.strategy,
            &[
                (MergeStrategy::Skip, None, "Skip"),
                (MergeStrategy::Replace, None, "Replace"),
                (MergeStrategy::KeepBoth, None, "Keep both"),
            ],
            t,
        );
    });
    let any_secret = preview
        .rows
        .iter()
        .flat_map(|r| &r.secrets)
        .any(|(_, s)| matches!(s, SecretState::Available(_)));
    if any_secret {
        kit::card_line(ui, t);
        kit::toggle_row(
            ui,
            &mut sel.import_secrets,
            "Import the passwords found in the file",
            Some("They go to the system keychain, never to sessions.json or the report."),
            t,
        );
    }
    ui.add_space(4.0);
}

fn preview_row(ui: &mut egui::Ui, r: &PreviewRow, sel: &mut Selection, t: &Tokens) {
    let valid = r.invalid.is_empty();
    let was = sel.keys.contains(&r.key);
    let mut on = was;
    let row = parts::row(ui, &r.name, false, parts::ROW, t, |ui| {
        let [tick, name, kind, endpoint, status] =
            parts::columns(ui.max_rect(), [18.0, 0.0, 64.0, 200.0, 148.0]);
        let mut at = ui.new_child(egui::UiBuilder::new().max_rect(tick).layout(*ui.layout()));
        at.add_enabled_ui(valid, |ui| {
            parts::named(parts::check(ui, &mut on, "", t), &r.name)
        });
        let mut title = r.name.clone();
        if r.helper {
            title.push_str(" (jump host)");
        }
        parts::cell(
            ui,
            name,
            egui::RichText::new(title).font(kit::medium(kit::BODY)),
            false,
        );
        parts::cell(ui, kind, parts::meta(r.type_label, t), false);
        parts::cell(
            ui,
            endpoint,
            parts::mono(&r.endpoint).color(t.text_dim),
            false,
        );
        let mut at = ui.new_child(egui::UiBuilder::new().max_rect(status).layout(*ui.layout()));
        let (words, color) = state(&r.duplicate, !valid, t);
        parts::status(&mut at, color, words, t);
        let missing = r
            .secrets
            .iter()
            .any(|(_, s)| !matches!(s, SecretState::Available(_)));
        if missing {
            at.label(icons::rich(icons::LOCK, 13.0).color(t.text_dim))
                .on_hover_text(
                    "A password must be typed when connecting (encrypted or not saved by the source).",
                );
        }
    });
    if row.clicked() && valid {
        on = !was;
    }
    if on && !was {
        sel.keys.insert(r.key.clone());
    } else if was && !on {
        sel.keys.remove(&r.key);
    }
    if r.invalid.is_empty() && r.warnings.is_empty() && r.unsupported.is_empty() {
        return;
    }
    ui.horizontal(|ui| {
        ui.add_space(38.0);
        ui.vertical(|ui| {
            for n in &r.invalid {
                parts::error(ui, n, t);
            }
            for n in &r.warnings {
                parts::notice(ui, icons::WARNING, t.warning, n);
            }
            if !r.unsupported.is_empty() {
                let n = parts::plural(r.unsupported.len(), "setting");
                ui.collapsing(parts::meta(format!("{n} not used by facterm"), t), |ui| {
                    for u in &r.unsupported {
                        ui.add(egui::Label::new(parts::mono(u)).wrap());
                    }
                });
            }
        });
    });
}

fn preview_list(
    ui: &mut egui::Ui,
    preview: &Preview,
    sel: &mut Selection,
    filter: &str,
    t: &Tokens,
) {
    let f = filter.to_lowercase();
    let words: Vec<&str> = f.split_whitespace().collect();
    let mut folder = None::<&str>;
    let mut shown = false;
    ui.spacing_mut().item_spacing.y = 2.0;
    for r in &preview.rows {
        let hay = format!("{} {} {} {}", r.name, r.folder, r.endpoint, r.type_label).to_lowercase();
        if !words.iter().all(|w| hay.contains(w)) {
            continue;
        }
        shown = true;
        if folder != Some(r.folder.as_str()) {
            folder = Some(r.folder.as_str());
            let name = if r.folder.is_empty() {
                "No folder"
            } else {
                r.folder.as_str()
            };
            kit::section_header(ui, name, t);
        }
        // A file can hold thousands: only those in view are drawn. Notes make
        // a row taller, so those rows are always laid out.
        let plain = r.invalid.is_empty() && r.warnings.is_empty() && r.unsupported.is_empty();
        let size = egui::vec2(ui.available_width(), parts::ROW);
        if plain && !ui.is_rect_visible(egui::Rect::from_min_size(ui.cursor().min, size)) {
            ui.allocate_space(size);
            continue;
        }
        ui.push_id(&r.key, |ui| preview_row(ui, r, sel, t));
    }
    if !shown {
        let text = if preview.rows.is_empty() {
            "This file holds no session. Go back and choose another one."
        } else {
            "No session matches the filter."
        };
        parts::empty(ui, icons::SEARCH, text, t, |_| {});
    }
    if !preview.new_folders.is_empty() {
        ui.add_space(8.0);
        let title = format!("Folders to create ({})", preview.new_folders.len());
        ui.collapsing(parts::meta(title, t), |ui| {
            for fo in &preview.new_folders {
                let full =
                    facterm_core::library::normalize_folder(&format!("{}/{fo}", sel.root_folder));
                ui.label(parts::mono(full));
            }
        });
    }
}

/// Draws the wizard. `pick` is called when a source button is pressed and
/// returns the next step (the caller owns file dialogs and disk access).
pub fn show(
    ctx: &egui::Context,
    open: &mut bool,
    st: &mut ImportUi,
    importers: &[Box<dyn SessionImporter>],
    t: &Tokens,
    mut pick: impl FnMut(usize, PickHow) -> Option<Result<Step, String>>,
) -> Option<Action> {
    let mut out = None;
    let mut next: Option<Step> = None;
    parts::window(ctx, "Import sessions", open, [760.0, 580.0])
        .min_width(560.0)
        .show(ctx, |ui| {
            if let Some(e) = &st.error {
                parts::error(ui, e, t);
                ui.add_space(4.0);
            }
            match &mut st.step {
                Step::Choose => {
                    let chosen = egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| choose(ui, importers, t))
                        .inner;
                    if let Some((i, how)) = chosen {
                        match pick(i, how) {
                            Some(Ok(s)) => {
                                st.error = None;
                                next = Some(s);
                            }
                            Some(Err(e)) => st.error = Some(e),
                            None => {}
                        }
                    }
                }
                Step::Preview {
                    importer,
                    source,
                    parsed,
                    preview,
                    sel,
                    filter,
                } => {
                    ui.horizontal(|ui| {
                        let name = importers[*importer].name();
                        ui.label(egui::RichText::new(name).font(kit::semibold(15.0)));
                        ui.add(
                            egui::Label::new(parts::mono(source.as_str()).color(t.text_dim))
                                .truncate(),
                        );
                    });
                    let invalid = preview
                        .rows
                        .iter()
                        .filter(|r| !r.invalid.is_empty())
                        .count();
                    let dups = preview
                        .rows
                        .iter()
                        .filter(|r| !matches!(r.duplicate, Duplicate::New))
                        .count();
                    parts::help(
                        ui,
                        &format!(
                            "{} found · {dups} already saved or same name · {invalid} invalid · {}",
                            parts::plural(preview.rows.len(), "session"),
                            parts::plural(preview.new_folders.len(), "new folder"),
                        ),
                        t,
                    );
                    for g in &preview.general {
                        parts::notice(ui, icons::WARNING, t.warning, &g.message);
                    }
                    ui.add_space(4.0);
                    kit::card(ui, t, |ui| import_options(ui, preview, sel, t));
                    ui.add_space(4.0);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                        ui.set_height(30.0);
                        if kit::secondary_button(ui, "Select none", t).clicked() {
                            sel.keys.clear();
                        }
                        if kit::secondary_button(ui, "Select all valid", t).clicked() {
                            sel.keys = preview
                                .rows
                                .iter()
                                .filter(|r| r.invalid.is_empty())
                                .map(|r| r.key.clone())
                                .collect();
                        }
                        let id = egui::Id::unique("import-filter");
                        kit::search_field(ui, filter, "Filter", id, t);
                    });
                    egui::ScrollArea::vertical()
                        .max_height((ui.available_height() - 44.0).max(80.0))
                        .auto_shrink([false, false])
                        .show(ui, |ui| preview_list(ui, preview, sel, filter, t));
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        if kit::secondary_button(ui, "Back", t).clicked() {
                            next = Some(Step::Choose);
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let n = sel.keys.len();
                            let label = format!("Import {}", parts::plural(n, "session"));
                            let go = ui
                                .add_enabled_ui(n > 0, |ui| {
                                    kit::primary_button_icon(ui, icons::IMPORT, &label, t)
                                })
                                .inner
                                .on_disabled_hover_text("Select at least one session");
                            if go.clicked() && n > 0 {
                                out = Some(Action::Import {
                                    importer: *importer,
                                    parsed: Box::new(parsed.clone()),
                                    sel: sel.clone(),
                                });
                            }
                        });
                    });
                }
                Step::Report(text) => {
                    ui.label(egui::RichText::new("Import report").font(kit::semibold(15.0)));
                    ui.add_space(4.0);
                    parts::code_frame(ui, t, |ui| {
                        egui::ScrollArea::vertical()
                            .max_height((ui.available_height() - 52.0).max(80.0))
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                let r = ui.add(
                                    egui::TextEdit::multiline(&mut text.as_str())
                                        .font(egui::FontId::monospace(kit::META))
                                        .frame(egui::Frame::NONE)
                                        .desired_width(f32::INFINITY),
                                );
                                parts::named(r, "Import report");
                            });
                    });
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        if kit::secondary_button_icon(ui, icons::COPY, "Copy", t).clicked() {
                            ui.ctx().copy_text(text.clone());
                        }
                        if kit::secondary_button_icon(ui, icons::FLOPPY, "Save…", t).clicked()
                            && let Some(p) = rfd::FileDialog::new()
                                .set_file_name("facterm-import-report.txt")
                                .save_file()
                            && let Err(e) = std::fs::write(&p, text.as_bytes())
                        {
                            st.error = Some(format!("Could not save the report: {e}"));
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if kit::primary_button(ui, "Import another file", t).clicked() {
                                next = Some(Step::Choose);
                            }
                        });
                    });
                }
            }
        });
    if let Some(s) = next {
        st.step = s;
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickHow {
    File,
    Folder,
    /// The source's default location (OpenSSH: ~/.ssh/config).
    Default,
    /// Any file; the importer is detected.
    Detect,
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::kittest::{NodeT, Queryable};

    #[test]
    fn clicking_a_row_takes_it_out_of_the_import() {
        let importers = facterm_core::import::all_importers();
        let i = importers.iter().position(|x| x.id() == "openssh").unwrap();
        let file = ImportFile::new("config", "Host web01\n  HostName 192.0.2.1\n");
        let step = preview_step(&importers, i, "config".into(), &[file], &Library::default());
        let st = ImportUi { step, error: None };
        let selected = |st: &ImportUi| match &st.step {
            Step::Preview { sel, .. } => sel.keys.len(),
            _ => panic!("not the preview"),
        };
        let mut h = parts::harness(st, |ui, st, t| {
            show(ui.ctx(), &mut true, st, &importers, t, |_, _| None);
        });
        assert_eq!(selected(h.state()), 1);
        h.get_all_by_label("web01")
            .find(|n| n.accesskit_node().role() == egui::Role::Button)
            .unwrap()
            .click();
        h.run_steps(3);
        assert_eq!(selected(h.state()), 0);
    }
}
