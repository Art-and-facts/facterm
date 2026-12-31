//! Snippets and automation: a snippet library with `{{variables}}`, and runs
//! on several saved SSH sessions (sequential or parallel with a concurrency
//! limit). Risky commands need an explicit confirmation after a preview;
//! every run is kept (redacted) in the run history.

use crate::headless::Link;
use crate::theme::Tokens;
use crate::ui::{icons, kit, tool_parts as parts};
use facterm_core::profile::SessionProfile;
use facterm_core::snippets::{
    RiskLevel, RunHistory, RunMode, RunPlan, RunRecord, Snippet, SnippetLibrary, TargetRef,
    TargetResult, compare_outputs,
};
use parking_lot::Mutex;
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

#[derive(Default)]
pub struct AutomationUi {
    pub lib: SnippetLibrary,
    pub history: RunHistory,
    pub dirty: bool,
    selected: Option<String>,
    filter: String,
    targets: BTreeSet<String>,
    values: HashMap<String, String>,
    parallel: bool,
    max: usize,
    stop_on_error: bool,
    confirm: bool,
    /// Waiting for connections, then running.
    run: Option<Run>,
    last: Option<RunRecord>,
}

struct Run {
    snippet: Snippet,
    plan: RunPlan,
    values: HashMap<String, String>,
    started: SystemTime,
    results: Option<Arc<Mutex<Vec<TargetResult>>>>,
    total: usize,
    done: Arc<Mutex<bool>>,
}

fn now() -> SystemTime {
    SystemTime::now()
}

fn unix(t: SystemTime) -> i64 {
    t.duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

impl AutomationUi {
    pub fn target_ids(&self) -> Vec<String> {
        match &self.run {
            Some(r) if r.results.is_none() => r
                .plan
                .targets
                .iter()
                .map(|t| t.session_id.clone())
                .collect(),
            _ => Vec::new(),
        }
    }

    /// Starts the run once every target link has settled; collects results.
    pub fn tick(&mut self, rt: &tokio::runtime::Handle, links: &HashMap<String, Link>) {
        let Some(run) = &mut self.run else { return };
        if run.results.is_none() {
            let settled = run.plan.targets.iter().all(|t| {
                matches!(
                    links.get(&t.session_id),
                    Some(Link::Ready(_) | Link::Failed(_)) | None
                )
            });
            if !settled {
                return;
            }
            let planned = run.plan.render(&run.snippet.body, &run.values, run.started);
            let results = Arc::new(Mutex::new(Vec::new()));
            run.results = Some(results.clone());
            run.total = planned.len();
            let conns: Vec<(
                Option<Arc<facterm_transports::ssh::conn::SshConnection>>,
                String,
            )> = run
                .plan
                .targets
                .iter()
                .map(|t| match links.get(&t.session_id) {
                    Some(Link::Ready(c)) => (Some(c.clone()), String::new()),
                    Some(Link::Failed(e)) => (None, e.clone()),
                    _ => (None, "the session was deleted".into()),
                })
                .collect();
            let plan = run.plan.clone();
            let done = run.done.clone();
            rt.spawn(async move {
                let sem = Arc::new(tokio::sync::Semaphore::new(plan.concurrency().max(1)));
                let limit = plan.timeout().unwrap_or(Duration::from_secs(300));
                let mut handles = Vec::new();
                for (p, (conn, err)) in planned.into_iter().zip(conns) {
                    let permit = sem.clone().acquire_owned().await;
                    {
                        let so_far = results.lock().clone();
                        if !plan.should_continue(&so_far) {
                            let cmd = p.command.clone().unwrap_or_default();
                            results.lock().push(TargetResult::skipped(p.target, cmd));
                            continue;
                        }
                    }
                    let results = results.clone();
                    handles.push(tokio::spawn(async move {
                        let _permit = permit;
                        let start = Instant::now();
                        let r = match (p.command, conn) {
                            (Err(m), _) => TargetResult::failed(
                                p.target,
                                String::new(),
                                &format!("missing values: {}", m.0.join(", ")),
                                start.elapsed(),
                            ),
                            (Ok(cmd), None) => {
                                TargetResult::failed(p.target, cmd, &err, start.elapsed())
                            }
                            (Ok(cmd), Some(c)) => match c.exec(&cmd, limit).await {
                                Ok(o) => TargetResult::from_exec(
                                    p.target,
                                    cmd,
                                    &o.stdout,
                                    &o.stderr,
                                    o.exit,
                                    start.elapsed(),
                                ),
                                Err(e) => TargetResult::failed(p.target, cmd, &e, start.elapsed()),
                            },
                        };
                        results.lock().push(r);
                    }));
                    if plan.concurrency() == 1
                        && let Some(h) = handles.pop()
                    {
                        let _ = h.await;
                    }
                }
                for h in handles {
                    let _ = h.await;
                }
                *done.lock() = true;
            });
            return;
        }
        if *run.done.lock() {
            let results = run
                .results
                .as_ref()
                .map(|r| r.lock().clone())
                .unwrap_or_default();
            let rec = RunRecord {
                id: facterm_core::library::new_id(),
                snippet_id: Some(run.snippet.id.clone()),
                snippet_name: run.snippet.name.clone(),
                started: unix(run.started),
                finished: unix(now()),
                mode: run.plan.mode,
                stop_on_error: run.plan.stop_on_error,
                risk: run.snippet.risk().level,
                results,
            };
            self.history.push(rec.clone());
            self.last = Some(rec);
            self.dirty = true;
            self.run = None;
        }
    }
}

fn risk_color(l: RiskLevel, t: &Tokens) -> egui::Color32 {
    match l {
        RiskLevel::Safe => t.success,
        RiskLevel::Caution => t.warning,
        RiskLevel::Dangerous => t.danger,
    }
}

fn risk_word(l: RiskLevel) -> &'static str {
    match l {
        RiskLevel::Safe => "Safe",
        RiskLevel::Caution => "Caution",
        RiskLevel::Dangerous => "Dangerous",
    }
}

fn new_snippet(st: &mut AutomationUi) {
    let s = Snippet::new("New snippet", "uptime", now());
    st.selected = Some(s.id.clone());
    st.lib.upsert(s, now());
    st.dirty = true;
    st.confirm = false;
}

fn library(ui: &mut egui::Ui, st: &mut AutomationUi, t: &Tokens) {
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
        ui.set_height(30.0);
        if kit::icon_button_sized(ui, icons::PLUS, "New snippet", false, true, 30.0, t).clicked() {
            new_snippet(st);
        }
        kit::search_field(
            ui,
            &mut st.filter,
            "Search snippets",
            egui::Id::unique("snip-filter"),
            t,
        );
    });
    ui.add_space(4.0);
    let mut picked = None;
    egui::ScrollArea::vertical()
        .id_salt("snips")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let found = st.lib.search(&st.filter);
            if found.is_empty() && !st.filter.trim().is_empty() {
                parts::help(ui, "No snippet matches.", t);
            }
            for s in found {
                let on = st.selected.as_deref() == Some(&s.id);
                let r = ui
                    .push_id(&s.id, |ui| {
                        parts::row(ui, &s.name, on, parts::ROW_TALL, t, |ui| {
                            let risk = s.risk().level;
                            let word = if s.folder.is_empty() {
                                risk_word(risk).to_string()
                            } else {
                                format!("{} · {}", risk_word(risk), s.folder)
                            };
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 1.0;
                                ui.spacing_mut().interact_size.y = 0.0;
                                ui.add_space(5.0);
                                ui.add(egui::Label::new(&s.name).truncate());
                                parts::status(ui, risk_color(risk, t), &word, t);
                            });
                        })
                    })
                    .inner;
                if r.clicked() {
                    picked = Some(s.id.clone());
                }
            }
        });
    if picked.is_some() {
        st.selected = picked;
        st.confirm = false;
    }
}

/// Name, folder, commands and description of the snippet `id`.
fn snippet_form(ui: &mut egui::Ui, st: &mut AutomationUi, s: &mut Snippet, t: &Tokens) {
    let before = s.clone();
    parts::form_row(ui, "Name", |ui| {
        let width = ui.available_width() - 36.0;
        let edit = egui::TextEdit::singleline(&mut s.name);
        parts::named(parts::field(ui, edit, width, t), "Name");
        if kit::icon_button(ui, icons::TRASH, "Delete snippet", false, t).clicked() {
            st.lib.remove(&s.id);
            st.selected = None;
            st.dirty = true;
        }
    });
    if st.selected.is_none() {
        return;
    }
    parts::form_row(ui, "Folder", |ui| {
        let width = ui.available_width();
        let edit = egui::TextEdit::singleline(&mut s.folder).hint_text("None");
        parts::named(parts::field(ui, edit, width, t), "Folder");
    });
    parts::form_row(ui, "Description", |ui| {
        let width = ui.available_width();
        let edit = egui::TextEdit::singleline(&mut s.description).hint_text("What it is for");
        parts::named(parts::field(ui, edit, width, t), "Description");
    });
    let edit = egui::TextEdit::multiline(&mut s.body)
        .font(egui::FontId::monospace(kit::BODY))
        .desired_rows(5)
        .hint_text("One command per line");
    parts::named(parts::text_area(ui, edit, t), "Commands");
    if *s != before {
        st.lib.upsert(s.clone(), now());
        st.dirty = true;
        st.confirm = false;
    }
    let risk = s.risk();
    ui.horizontal_wrapped(|ui| {
        parts::status(ui, risk_color(risk.level, t), risk_word(risk.level), t);
        for r in risk.reasons.iter().take(3) {
            ui.label(parts::meta(format!("· {r}"), t));
        }
    });
}

/// Where and how the snippet runs.
fn run_options(
    ui: &mut egui::Ui,
    st: &mut AutomationUi,
    s: &Snippet,
    ssh: &[&SessionProfile],
    t: &Tokens,
) {
    ui.add_space(4.0);
    if ssh.is_empty() {
        parts::help(
            ui,
            "No SSH session is saved yet. Save one to run snippets on it.",
            t,
        );
    }
    egui::ScrollArea::vertical()
        .id_salt("targets")
        .max_height(96.0)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 16.0;
                for p in ssh {
                    let mut on = st.targets.contains(&p.id);
                    if parts::check(ui, &mut on, &p.name, t).changed() {
                        if on {
                            st.targets.insert(p.id.clone());
                        } else {
                            st.targets.remove(&p.id);
                        }
                    }
                }
            });
        });
    for v in s.variables().into_iter().filter(|v| !v.builtin) {
        parts::form_row(ui, &v.name, |ui| {
            let width = ui.available_width();
            let e = st
                .values
                .entry(v.name.clone())
                .or_insert_with(|| v.default.clone().unwrap_or_default());
            let edit = egui::TextEdit::singleline(e);
            parts::named(parts::field(ui, edit, width, t), &v.name);
        });
    }
    kit::card_line(ui, t);
    parts::form_row(ui, "Order", |ui| {
        kit::segmented(
            ui,
            &mut st.parallel,
            &[(false, None, "One by one"), (true, None, "In parallel")],
            t,
        );
        if st.parallel {
            if st.max == 0 {
                st.max = 4;
            }
            ui.label(egui::RichText::new("at most").color(t.text_dim));
            let max = ui.add(egui::DragValue::new(&mut st.max).range(1..=64));
            parts::named(max, "Sessions at the same time");
        }
    });
    kit::card_line(ui, t);
    kit::toggle_row(
        ui,
        &mut st.stop_on_error,
        "Stop at the first error",
        Some("The sessions left are skipped."),
        t,
    );
    ui.add_space(4.0);
}

fn run_ui(
    ui: &mut egui::Ui,
    st: &mut AutomationUi,
    s: &Snippet,
    ssh: &[&SessionProfile],
    t: &Tokens,
) {
    kit::section_header(ui, "Run on", t);
    kit::card(ui, t, |ui| run_options(ui, st, s, ssh, t));
    let targets: Vec<TargetRef> = ssh
        .iter()
        .filter(|p| st.targets.contains(&p.id))
        .map(|p| {
            let sp = p.ssh().cloned().unwrap_or_default();
            TargetRef {
                session_id: p.id.clone(),
                name: p.name.clone(),
                host: sp.host,
                user: sp.username,
            }
        })
        .collect();
    let risk = s.risk().level;
    if risk != RiskLevel::Safe
        && let Some(first) = targets.first()
    {
        parts::notice(
            ui,
            icons::WARNING,
            risk_color(risk, t),
            &format!(
                "Read what will run on {}. Shown as it runs on {}:",
                parts::plural(targets.len(), "session"),
                first.name
            ),
        );
        let rendered = facterm_core::snippets::render_for(&s.body, &st.values, first, now())
            .unwrap_or_else(|m| format!("(missing values: {})", m.0.join(", ")));
        parts::code_frame(ui, t, |ui| {
            ui.add(egui::Label::new(parts::mono(rendered)).wrap());
        });
        parts::check(
            ui,
            &mut st.confirm,
            "I reviewed these commands and want to run them",
            t,
        );
    }
    let can = !targets.is_empty() && st.run.is_none() && (risk == RiskLevel::Safe || st.confirm);
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        let why = if st.run.is_some() {
            "A run is in progress"
        } else if targets.is_empty() {
            "Choose a session first"
        } else {
            "Review the commands first"
        };
        let go = ui
            .add_enabled_ui(can, |ui| {
                kit::primary_button_icon(ui, icons::PLAY, "Run", t)
            })
            .inner
            .on_disabled_hover_text(why);
        if go.clicked() && can {
            let plan = RunPlan {
                targets,
                mode: if st.parallel {
                    RunMode::Parallel {
                        max_concurrency: st.max.max(1),
                    }
                } else {
                    RunMode::Sequential
                },
                stop_on_error: st.stop_on_error,
                ..RunPlan::default()
            };
            st.run = Some(Run {
                snippet: s.clone(),
                plan,
                values: st.values.clone(),
                started: now(),
                results: None,
                total: 0,
                done: Default::default(),
            });
            st.confirm = false;
        }
        if let Some(r) = &st.run {
            ui.spinner();
            ui.label(match &r.results {
                None => "Connecting…".to_string(),
                Some(x) => format!("{} of {} done", x.lock().len(), r.total),
            });
        }
    });
}

fn results(ui: &mut egui::Ui, rec: &RunRecord, t: &Tokens) {
    let (ok, fail) = rec.summary();
    kit::section_header(ui, &format!("Last run: {}", rec.snippet_name), t);
    kit::card(ui, t, |ui| {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            parts::status(ui, t.success, &format!("{ok} succeeded"), t);
            if fail > 0 {
                parts::status(ui, t.danger, &format!("{fail} failed"), t);
            }
        });
        let groups = compare_outputs(&rec.results);
        if groups.len() > 1 {
            parts::notice(
                ui,
                icons::GIT_DIFF,
                t.warning,
                &format!("The sessions gave {} different outputs.", groups.len()),
            );
        }
        for g in &groups {
            let title = format!(
                "{}: {}",
                parts::plural(g.targets.len(), "session"),
                g.targets.join(", ")
            );
            ui.collapsing(title, |ui| {
                parts::code_frame(ui, t, |ui| {
                    ui.add(egui::Label::new(parts::mono(&g.output)).wrap());
                });
            });
        }
        for r in rec.results.iter().filter(|r| !r.success()) {
            let why = match (&r.error, r.exit) {
                (Some(e), _) => e.clone(),
                (None, Some(code)) => format!("ended with exit code {code}"),
                (None, None) => "ended without an exit code".into(),
            };
            parts::error(ui, &format!("{}: {why}", r.target.name), t);
        }
        ui.add_space(4.0);
    });
}

pub fn show(
    ctx: &egui::Context,
    open: &mut bool,
    st: &mut AutomationUi,
    ssh: &[&SessionProfile],
    t: &Tokens,
) {
    parts::window(ctx, "Snippets and automation", open, [900.0, 600.0])
        .min_width(620.0)
        .show(ctx, |ui| {
            let [mut left, mut right] = parts::split(ui, 220.0, t);
            library(&mut left, st, t);
            let ui = &mut right;
            let Some(mut s) = st.selected.as_ref().and_then(|id| st.lib.get(id)).cloned() else {
                st.selected = None;
                let text = if st.lib.snippets.is_empty() {
                    "No snippet yet. A snippet is a set of commands you can run on several sessions at once."
                } else {
                    "Choose a snippet on the left, or create one."
                };
                parts::empty(ui, icons::CODE, text, t, |ui| {
                    if kit::primary_button_icon(ui, icons::PLUS, "New snippet", t).clicked() {
                        new_snippet(st);
                    }
                    ui.add_space(8.0);
                    ui.set_max_width(420.0);
                    parts::help(
                        ui,
                        "Write {{name}} or {{name|default}} for a value asked at run time. {{host}}, {{user}}, {{session}} and {{date}} are filled for each session.",
                        t,
                    );
                });
                return;
            };
            egui::ScrollArea::vertical()
                .id_salt("snippet")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    // Room for the scroll bar and the focus outlines.
                    ui.set_width(ui.available_width() - 8.0);
                    snippet_form(ui, st, &mut s, t);
                    if st.selected.is_none() {
                        return;
                    }
                    ui.add_space(4.0);
                    run_ui(ui, st, &s, ssh, t);
                    if let Some(rec) = &st.last {
                        ui.add_space(4.0);
                        results(ui, rec, t);
                    }
                    parts::help(
                        ui,
                        &format!(
                            "{} in the history (outputs redacted).",
                            parts::plural(st.history.runs.len(), "run")
                        ),
                        t,
                    );
                });
        });
}
