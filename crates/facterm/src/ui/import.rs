//! Import wizard: choose a source (MobaXterm, Remmina, Royal TS, OpenSSH),
//! preview what will be imported, choose sessions and a merge strategy,
//! import, and read the report. Parsing and merging live in
//! `facterm_core::import::framework`; this file only draws and collects
//! choices.

use crate::theme::Tokens;
use crate::ui::{icons, kit};
use facterm_core::import::SecretState;
use facterm_core::import::framework::{
    Duplicate, ImportFile, MergeStrategy, Parsed, Preview, Selection, SessionImporter,
};
use facterm_core::library::Library;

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

fn card(
    ui: &mut egui::Ui,
    imp: &dyn SessionImporter,
    t: &Tokens,
    buttons: impl FnOnce(&mut egui::Ui),
) {
    egui::Frame::new()
        .fill(t.card)
        .stroke(egui::Stroke::new(1.0, t.border))
        .corner_radius(crate::theme::RADIUS_M)
        .inner_margin(egui::Margin::same(14))
        .show(ui, |ui| {
            ui.set_width(300.0);
            ui.set_min_height(120.0);
            ui.label(egui::RichText::new(imp.name()).strong().size(14.0));
            ui.add_space(4.0);
            ui.add(
                egui::Label::new(egui::RichText::new(imp.hint()).color(t.text_dim).size(11.5))
                    .wrap(),
            );
            ui.add_space(8.0);
            ui.horizontal_wrapped(buttons);
        });
}

fn dup_label(d: &Duplicate, invalid: bool, t: &Tokens) -> (&'static str, egui::Color32) {
    if invalid {
        return ("invalid", t.danger);
    }
    match d {
        Duplicate::New => ("new", t.success),
        Duplicate::Same(_) => ("already saved", t.text_dim),
        Duplicate::NameClash(_) => ("name exists", t.warning),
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
    egui::Window::new("Import sessions")
        .open(open)
        .collapsible(false)
        .default_width(760.0)
        .default_height(560.0)
        .show(ctx, |ui| {
            if let Some(e) = &st.error {
                ui.colored_label(t.danger, e);
            }
            match &mut st.step {
                Step::Choose => {
                    ui.label(
                        egui::RichText::new(
                            "Bring your saved sessions from another client. Nothing is changed until you confirm, and passwords are only stored if you ask.",
                        )
                        .color(t.text_dim),
                    );
                    ui.add_space(10.0);
                    let mut chosen = None;
                    ui.horizontal_wrapped(|ui| {
                        for (i, imp) in importers.iter().enumerate() {
                            card(ui, imp.as_ref(), t, |ui| {
                                if kit::secondary_button_icon(ui, icons::FILE_TEXT, "Choose file…", t)
                                    .clicked()
                                {
                                    chosen = Some((i, PickHow::File));
                                }
                                match imp.id() {
                                    "remmina" => {
                                        if kit::secondary_button_icon(ui, icons::FOLDER_SIMPLE, "Profile folder…", t)
                                            .clicked()
                                        {
                                            chosen = Some((i, PickHow::Folder));
                                        }
                                    }
                                    "openssh" => {
                                        if kit::secondary_button_icon(ui, icons::KEY, "~/.ssh/config", t)
                                            .clicked()
                                        {
                                            chosen = Some((i, PickHow::Default));
                                        }
                                    }
                                    _ => {}
                                }
                            });
                        }
                    });
                    ui.add_space(8.0);
                    if kit::secondary_button_icon(ui, icons::SEARCH, "Detect the format of a file…", t)
                        .clicked()
                    {
                        chosen = Some((usize::MAX, PickHow::Detect));
                    }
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
                    let imp = &importers[*importer];
                    ui.horizontal(|ui| {
                        kit::title(ui, imp.name());
                        ui.label(egui::RichText::new(source.as_str()).color(t.text_dim).monospace());
                    });
                    let invalid = preview.rows.iter().filter(|r| !r.invalid.is_empty()).count();
                    let dups = preview
                        .rows
                        .iter()
                        .filter(|r| !matches!(r.duplicate, Duplicate::New))
                        .count();
                    ui.label(format!(
                        "{} session(s) found · {} already saved or same name · {} invalid · {} new folder(s)",
                        preview.rows.len(),
                        dups,
                        invalid,
                        preview.new_folders.len()
                    ));
                    for g in &preview.general {
                        ui.colored_label(t.warning, &g.message);
                    }
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        kit::field_label(ui, "Put under folder", 120.0);
                        ui.add_sized(
                            [240.0, 24.0],
                            egui::TextEdit::singleline(&mut sel.root_folder).hint_text("(root)"),
                        );
                    });
                    ui.horizontal(|ui| {
                        kit::field_label(ui, "If it exists", 120.0);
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
                    let any_secret = preview.rows.iter().any(|r| {
                        r.secrets
                            .iter()
                            .any(|(_, s)| matches!(s, SecretState::Available(_)))
                    });
                    if any_secret {
                        kit::toggle_row(
                            ui,
                            &mut sel.import_secrets,
                            "Import the passwords found in the file",
                            Some("They go to the system keychain, never to sessions.json or the report."),
                            t,
                        );
                    }
                    ui.horizontal(|ui| {
                        kit::search_field(ui, filter, "Filter", egui::Id::unique("import-filter"), t);
                        if ui.small_button("Select all valid").clicked() {
                            sel.keys = preview
                                .rows
                                .iter()
                                .filter(|r| r.invalid.is_empty())
                                .map(|r| r.key.clone())
                                .collect();
                        }
                        if ui.small_button("Select none").clicked() {
                            sel.keys.clear();
                        }
                    });
                    ui.separator();
                    let f = filter.to_lowercase();
                    egui::ScrollArea::vertical()
                        .max_height(300.0)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            let mut folder = None::<String>;
                            for r in &preview.rows {
                                let hay = format!("{} {} {} {}", r.name, r.folder, r.endpoint, r.type_label)
                                    .to_lowercase();
                                if !f.is_empty() && !f.split_whitespace().all(|w| hay.contains(w)) {
                                    continue;
                                }
                                if folder.as_deref() != Some(r.folder.as_str()) {
                                    folder = Some(r.folder.clone());
                                    ui.add_space(4.0);
                                    ui.label(
                                        egui::RichText::new(if r.folder.is_empty() {
                                            "(no folder)".to_string()
                                        } else {
                                            r.folder.clone()
                                        })
                                        .color(t.text_dim)
                                        .size(11.0),
                                    );
                                }
                                ui.push_id(&r.key, |ui| {
                                    ui.horizontal(|ui| {
                                        let valid = r.invalid.is_empty();
                                        let mut on = sel.keys.contains(&r.key);
                                        if ui
                                            .add_enabled(valid, egui::Checkbox::without_text(&mut on))
                                            .changed()
                                        {
                                            if on {
                                                sel.keys.insert(r.key.clone());
                                            } else {
                                                sel.keys.remove(&r.key);
                                            }
                                        }
                                        kit::chip(ui, r.type_label, t.text_dim);
                                        ui.label(egui::RichText::new(&r.name).strong());
                                        if r.helper {
                                            ui.label(egui::RichText::new("(jump host)").color(t.text_dim));
                                        }
                                        ui.label(egui::RichText::new(&r.endpoint).monospace().color(t.text_dim));
                                        let (lbl, c) = dup_label(&r.duplicate, !valid, t);
                                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                            kit::chip(ui, lbl, c);
                                            let missing = r
                                                .secrets
                                                .iter()
                                                .filter(|(_, s)| !matches!(s, SecretState::Available(_)))
                                                .count();
                                            if missing > 0 {
                                                ui.label(egui::RichText::new(icons::LOCK.to_string()).font(icons::font(13.0)).color(t.warning))
                                                    .on_hover_text("A password must be typed when connecting (encrypted or not saved by the source).");
                                            }
                                        });
                                    });
                                    let notes: Vec<&String> = r
                                        .invalid
                                        .iter()
                                        .chain(r.warnings.iter())
                                        .collect();
                                    if !notes.is_empty() || !r.unsupported.is_empty() {
                                        ui.indent("notes", |ui| {
                                            for n in &r.invalid {
                                                ui.colored_label(t.danger, n);
                                            }
                                            for n in &r.warnings {
                                                ui.colored_label(t.warning, n);
                                            }
                                            if !r.unsupported.is_empty() {
                                                ui.collapsing(
                                                    format!("{} setting(s) not used by facterm", r.unsupported.len()),
                                                    |ui| {
                                                        for u in &r.unsupported {
                                                            ui.label(egui::RichText::new(u).monospace().size(11.0));
                                                        }
                                                    },
                                                );
                                            }
                                        });
                                    }
                                });
                            }
                        });
                    if !preview.new_folders.is_empty() {
                        ui.collapsing(format!("Folders to create ({})", preview.new_folders.len()), |ui| {
                            for fo in &preview.new_folders {
                                let full = facterm_core::library::normalize_folder(&format!("{}/{fo}", sel.root_folder));
                                ui.label(egui::RichText::new(full).monospace());
                            }
                        });
                    }
                    ui.separator();
                    ui.horizontal(|ui| {
                        if kit::secondary_button(ui, "Back", t).clicked() {
                            next = Some(Step::Choose);
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let n = sel.keys.len();
                            let label = format!("Import {n} session(s)");
                            if ui
                                .add_enabled_ui(n > 0, |ui| kit::primary_button_icon(ui, icons::DOWNLOAD, &label, t))
                                .inner
                                .clicked()
                                && n > 0
                            {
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
                    kit::title(ui, "Import report");
                    egui::ScrollArea::vertical().max_height(380.0).show(ui, |ui| {
                        ui.add(
                            egui::TextEdit::multiline(&mut text.as_str())
                                .font(egui::TextStyle::Monospace)
                                .desired_width(f32::INFINITY),
                        );
                    });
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
                        if kit::primary_button(ui, "Import another file", t).clicked() {
                            next = Some(Step::Choose);
                        }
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
