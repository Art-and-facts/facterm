//! Snippets and automation: a snippet library with `{{variables}}`, and runs
//! on several saved SSH sessions (sequential or parallel with a concurrency
//! limit). Risky commands need an explicit confirmation after a preview;
//! every run is kept (redacted) in the run history.

use crate::headless::Link;
use crate::theme::Tokens;
use crate::ui::{icons, kit};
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

pub fn show(
    ctx: &egui::Context,
    open: &mut bool,
    st: &mut AutomationUi,
    ssh: &[&SessionProfile],
    t: &Tokens,
) {
    egui::Window::new("Snippets and automation")
        .open(open)
        .collapsible(false)
        .default_size([960.0, 600.0])
        .show(ctx, |ui| {
            ui.horizontal_top(|ui| {
                // Library.
                ui.vertical(|ui| {
                    ui.set_width(220.0);
                    kit::search_field(ui, &mut st.filter, "Search snippets", egui::Id::unique("snip-filter"), t);
                    if kit::secondary_button_icon(ui, icons::PLUS, "New snippet", t).clicked() {
                        let s = Snippet::new("New snippet", "uptime", now());
                        st.selected = Some(s.id.clone());
                        st.lib.upsert(s, now());
                        st.dirty = true;
                    }
                    egui::ScrollArea::vertical().id_salt("snips").max_height(460.0).show(ui, |ui| {
                        for s in st.lib.search(&st.filter) {
                            let r = s.risk();
                            ui.horizontal(|ui| {
                                let (rect, _) = ui.allocate_exact_size(egui::vec2(8.0, 8.0), egui::Sense::hover());
                                ui.painter().circle_filled(rect.center(), 3.5, risk_color(r.level, t));
                                let label = if s.folder.is_empty() { s.name.clone() } else { format!("{}/{}", s.folder, s.name) };
                                if ui.selectable_label(st.selected.as_deref() == Some(&s.id), label).clicked() {
                                    st.selected = Some(s.id.clone());
                                    st.confirm = false;
                                }
                            });
                        }
                    });
                });
                ui.separator();
                let Some(id) = st.selected.clone() else {
                    ui.label(egui::RichText::new("Choose or create a snippet. Use {{name}} or {{name|default}} for values asked at run time; {{host}}, {{user}}, {{session}} and {{date}} are filled per session.").color(t.text_dim));
                    return;
                };
                let Some(mut s) = st.lib.get(&id).cloned() else {
                    st.selected = None;
                    return;
                };
                ui.vertical(|ui| {
                    let before = s.clone();
                    ui.horizontal(|ui| {
                        kit::field_label(ui, "Name", 80.0);
                        ui.add_sized([240.0, 24.0], egui::TextEdit::singleline(&mut s.name));
                        kit::field_label(ui, "Folder", 50.0);
                        ui.add_sized([160.0, 24.0], egui::TextEdit::singleline(&mut s.folder));
                        if kit::icon_button(ui, icons::TRASH, "Delete snippet", false, t).clicked() {
                            st.lib.remove(&id);
                            st.selected = None;
                            st.dirty = true;
                        }
                    });
                    ui.add_sized(
                        [ui.available_width(), 110.0],
                        egui::TextEdit::multiline(&mut s.body).font(egui::TextStyle::Monospace).hint_text("one command per line"),
                    );
                    ui.add(egui::TextEdit::singleline(&mut s.description).hint_text("description").desired_width(f32::INFINITY));
                    if s != before {
                        st.lib.upsert(s.clone(), now());
                        st.dirty = true;
                        st.confirm = false;
                    }
                    let risk = s.risk();
                    ui.horizontal(|ui| {
                        kit::chip(ui, match risk.level {
                            RiskLevel::Safe => "safe",
                            RiskLevel::Caution => "caution",
                            RiskLevel::Dangerous => "dangerous",
                        }, risk_color(risk.level, t));
                        for r in risk.reasons.iter().take(3) {
                            ui.label(egui::RichText::new(r).size(11.0).color(t.text_dim));
                        }
                    });
                    ui.separator();
                    // Targets.
                    ui.label(egui::RichText::new("Run on").strong());
                    egui::ScrollArea::vertical().id_salt("targets").max_height(90.0).show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            for p in ssh {
                                let mut on = st.targets.contains(&p.id);
                                if ui.checkbox(&mut on, &p.name).changed() {
                                    if on { st.targets.insert(p.id.clone()); } else { st.targets.remove(&p.id); }
                                }
                            }
                        });
                    });
                    let vars: Vec<_> = s.variables().into_iter().filter(|v| !v.builtin).collect();
                    for v in &vars {
                        ui.horizontal(|ui| {
                            kit::field_label(ui, &v.name, 120.0);
                            let e = st.values.entry(v.name.clone()).or_insert_with(|| v.default.clone().unwrap_or_default());
                            ui.add_sized([220.0, 22.0], egui::TextEdit::singleline(e));
                        });
                    }
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut st.parallel, "Parallel");
                        if st.parallel {
                            if st.max == 0 { st.max = 4; }
                            ui.label("at most");
                            ui.add(egui::DragValue::new(&mut st.max).range(1..=64));
                        }
                        ui.checkbox(&mut st.stop_on_error, "Stop at the first error");
                    });
                    let targets: Vec<TargetRef> = ssh
                        .iter()
                        .filter(|p| st.targets.contains(&p.id))
                        .map(|p| {
                            let sp = p.ssh().cloned().unwrap_or_default();
                            TargetRef { session_id: p.id.clone(), name: p.name.clone(), host: sp.host, user: sp.username }
                        })
                        .collect();
                    if risk.level != RiskLevel::Safe && !targets.is_empty() {
                        egui::Frame::new().fill(t.card).inner_margin(egui::Margin::same(8)).show(ui, |ui| {
                            ui.colored_label(risk_color(risk.level, t), "Preview of what will run:");
                            let first = &targets[0];
                            let rendered = facterm_core::snippets::render_for(&s.body, &st.values, first, now())
                                .unwrap_or_else(|m| format!("(missing values: {})", m.0.join(", ")));
                            ui.label(egui::RichText::new(format!("on {} ({} session(s) in total):\n{rendered}", first.name, targets.len())).monospace().size(11.0));
                            ui.checkbox(&mut st.confirm, "I reviewed these commands and want to run them");
                        });
                    }
                    let busy = st.run.is_some();
                    let can = !targets.is_empty() && !busy && (risk.level == RiskLevel::Safe || st.confirm);
                    ui.horizontal(|ui| {
                        if ui.add_enabled_ui(can, |ui| kit::primary_button_icon(ui, icons::PLAY, "Run", t)).inner.clicked() && can {
                            let plan = RunPlan {
                                targets,
                                mode: if st.parallel { RunMode::Parallel { max_concurrency: st.max.max(1) } } else { RunMode::Sequential },
                                stop_on_error: st.stop_on_error,
                                ..RunPlan::default()
                            };
                            st.run = Some(Run { snippet: s.clone(), plan, values: st.values.clone(), started: now(), results: None, total: 0, done: Default::default() });
                            st.confirm = false;
                        }
                        if let Some(r) = &st.run {
                            ui.spinner();
                            let n = r.results.as_ref().map_or(0, |x| x.lock().len());
                            ui.label(if r.results.is_none() { "connecting…".to_string() } else { format!("{n} / {} done", r.total) });
                        }
                    });
                    ui.separator();
                    // Results.
                    if let Some(rec) = &st.last {
                        let (ok, fail) = rec.summary();
                        ui.label(egui::RichText::new(format!("Last run: {} — {ok} succeeded, {fail} failed", rec.snippet_name)).strong());
                        egui::ScrollArea::vertical().id_salt("results").max_height(200.0).show(ui, |ui| {
                            let groups = compare_outputs(&rec.results);
                            if groups.len() > 1 {
                                ui.label(egui::RichText::new(format!("{} different outputs:", groups.len())).color(t.warning));
                            }
                            for g in &groups {
                                ui.collapsing(format!("{} session(s): {}", g.targets.len(), g.targets.join(", ")), |ui| {
                                    ui.label(egui::RichText::new(&g.output).monospace().size(11.0));
                                });
                            }
                            for r in rec.results.iter().filter(|r| !r.success()) {
                                ui.colored_label(t.danger, format!("{}: {}", r.target.name, r.error.clone().unwrap_or_else(|| format!("exit {:?}", r.exit))));
                            }
                        });
                    }
                    ui.label(egui::RichText::new(format!("{} run(s) in the history (outputs redacted).", st.history.runs.len())).size(11.0).color(t.text_dim));
                });
            });
        });
}
