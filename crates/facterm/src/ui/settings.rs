//! Settings: a sheet with a search field and the list of sections on the
//! left, the chosen section's groups of settings on the right.

use crate::settings::{FONT_MAX, FONT_MIN, Settings, ThemePref};
use crate::shortcuts::{self, AppCommand, Os};
use crate::theme::{Accent, RADIUS_L, RADIUS_M, RADIUS_S, Tint, Tokens};
use crate::ui::{dialogs, icons, kit, tool_parts as parts};
use egui::{Align2, FontId, Rect, Role, Sense, Stroke, StrokeKind, WidgetInfo, pos2, vec2};
use facterm_core::known_hosts::HostEntry;
use facterm_core::secrets::StoreKind;
use facterm_term::palette::Palette;

pub enum Action {
    RemoveHost(String, u16),
    Import,
    ImportMobaxterm,
    Agent(crate::ui::agent::SettingsAction),
    OpenLogFolder,
    AiSettings,
    ExportBackup,
    RestoreBackup,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Section {
    #[default]
    General,
    Appearance,
    Terminal,
    Keyboard,
    Ssh,
    Logging,
    Ai,
    Agent,
    Import,
}

pub const SECTIONS: &[(Section, char, &str)] = &[
    (Section::General, icons::GEAR, "General"),
    (Section::Appearance, icons::PALETTE, "Appearance"),
    (Section::Terminal, icons::TERMINAL, "Terminal"),
    (Section::Keyboard, icons::KEYBOARD, "Keyboard"),
    (Section::Ssh, icons::KEY, "SSH and known hosts"),
    (Section::Logging, icons::LIST, "Logging"),
    (Section::Ai, icons::SPARKLE, "AI assistant"),
    (Section::Agent, icons::ROBOT, "Agent connector"),
    (Section::Import, icons::DOWNLOAD, "Import and backup"),
];

/// One setting: where it is shown and the words that name and explain it.
/// The search reads these too.
pub struct Field {
    pub id: &'static str,
    pub section: Section,
    pub label: &'static str,
    pub help: &'static str,
}

const fn field(
    id: &'static str,
    section: Section,
    label: &'static str,
    help: &'static str,
) -> Field {
    Field {
        id,
        section,
        label,
        help,
    }
}

/// Every setting, in the order the sections show them.
pub const SECTION_FIELDS: &[Field] = &[
    field(
        "store",
        Section::General,
        "Where passwords are kept",
        "In the system keychain, or in an encrypted file when there is none.",
    ),
    field(
        "theme",
        Section::Appearance,
        "Theme",
        "System follows your computer.",
    ),
    field(
        "tint",
        Section::Appearance,
        "Neutral tint",
        "Graphite is pure grey, Stone is warmer, Carbon has more contrast.",
    ),
    field(
        "accent",
        Section::Appearance,
        "Accent colour",
        "Marks the focus and the main button.",
    ),
    field(
        "ui_scale",
        Section::Appearance,
        "Interface size",
        "Text and controls of the whole window.",
    ),
    field(
        "reduce_motion",
        Section::Appearance,
        "Reduce motion",
        "Show changes at once, without fades and slides.",
    ),
    field(
        "font_size",
        Section::Appearance,
        "Terminal font size",
        "For every terminal.",
    ),
    field(
        "dim_inactive",
        Section::Appearance,
        "Dim the other panes",
        "Fade the text of split panes that do not have the keyboard.",
    ),
    field(
        "scheme",
        Section::Appearance,
        "Terminal colours",
        "One colour scheme for the dark interface, one for the light.",
    ),
    field(
        "cursor",
        Section::Terminal,
        "Cursor",
        "Until a program chooses its own.",
    ),
    field(
        "copy_on_select",
        Section::Terminal,
        "Copy on select",
        "Text goes to the clipboard as soon as you select it.",
    ),
    field(
        "paste_guard",
        Section::Terminal,
        "Ask before pasting several lines",
        "Only where each line would run at once.",
    ),
    field(
        "osc52_clipboard",
        Section::Terminal,
        "Let programs set the clipboard (OSC 52)",
        "Off by default: a remote host could otherwise replace what you paste next.",
    ),
    field(
        "highlight",
        Section::Terminal,
        "Colour keywords in output",
        "Addresses, states and errors stand out as they arrive.",
    ),
    field(
        "highlight_scheme",
        Section::Terminal,
        "Keywords",
        "Network devices adds interface and routing states.",
    ),
    field(
        "highlight_rules",
        Section::Terminal,
        "Your rules",
        "Regular expressions, applied last: they win over the built-in ones.",
    ),
    field(
        "shortcuts",
        Section::Keyboard,
        "Keyboard shortcuts",
        "Every command that has a key.",
    ),
    field(
        "host_key_policy",
        Section::Ssh,
        "Unknown host keys",
        "Ask shows the fingerprint before any password or key is sent. Strict refuses every host not listed below. A changed key is always refused.",
    ),
    field(
        "known_hosts",
        Section::Ssh,
        "Known hosts",
        "Forget a key and the next connection asks about that host again.",
    ),
    field(
        "log.enabled",
        Section::Logging,
        "Log every session to a file",
        "Each session can say Always or Never in its own settings.",
    ),
    field(
        "log.folder",
        Section::Logging,
        "Folder",
        "Where the log files go.",
    ),
    field(
        "log.template",
        Section::Logging,
        "File name",
        "{session}, {host}, {date} and {time} are replaced.",
    ),
    field(
        "log.timestamps",
        Section::Logging,
        "Start each line with the time",
        "In UTC.",
    ),
    field(
        "ai_provider",
        Section::Ai,
        "Provider and key",
        "Your own Anthropic, OpenAI or Gemini key, or a local OpenAI-compatible server. Terminal text is redacted before it leaves your computer.",
    ),
    field(
        "agent.enabled",
        Section::Agent,
        "Let AI agents connect",
        "Runs an MCP server on this computer only (127.0.0.1) for Claude Code, Cursor and others. Agents see only the workspaces you share from the workspace menu, under Agent access.",
    ),
    field(
        "agent.token",
        Section::Agent,
        "Token",
        "Agents prove who they are with it. After a new one, set them up again.",
    ),
    field(
        "agent.approval_timeout_secs",
        Section::Agent,
        "Approval timeout",
        "A request you do not answer in time is refused.",
    ),
    field(
        "agent.setup",
        Section::Agent,
        "Set up your agent",
        "Commands and configuration to copy.",
    ),
    field(
        "import.clients",
        Section::Import,
        "Other clients",
        "MobaXterm, Remmina, Royal TS and OpenSSH. You see a preview before anything is saved.",
    ),
    field(
        "import.electron",
        Section::Import,
        "The previous facterm",
        "Sessions, passwords, known hosts and AI settings of the Electron app.",
    ),
    field(
        "backup.export",
        Section::Import,
        "Export a backup",
        "Your sessions, and their passwords if you choose, encrypted with a passphrase.",
    ),
    field(
        "backup.restore",
        Section::Import,
        "Restore a backup",
        "Open an exported file here or on another computer.",
    ),
];

/// Shortcuts that are not commands of the palette.
const KEYS_ONLY: &[(AppCommand, &str)] = &[
    (AppCommand::OpenPalette, "Command palette"),
    (AppCommand::GotoTab(0), "Go to tab 1 to 9"),
    (
        AppCommand::Focus(shortcuts::Direction::Left),
        "Move to another pane",
    ),
    (AppCommand::GotoWorkspace(0), "Go to workspace 1 to 9"),
    (AppCommand::Copy, "Copy"),
    (AppCommand::Paste, "Paste"),
];

const KEY_GROUPS: [&str; 4] = ["Tabs and panes", "Sessions", "Terminal", "View"];

/// The entry of [`KEY_GROUPS`] a command is listed under.
fn key_group(cmd: AppCommand) -> &'static str {
    use AppCommand::*;
    match cmd {
        NewLocalTab | CloseTab | ReopenTab | NextTab | PrevTab | GotoTab(_) | MoveTabLeft
        | MoveTabRight | SplitRight | SplitDown | ClosePane | ToggleZoom | Focus(_)
        | GotoWorkspace(_) => KEY_GROUPS[0],
        NewSession | QuickConnect | Reconnect | ToggleMultiExec => KEY_GROUPS[1],
        Copy | Paste | Find | Clear | PrevPrompt | NextPrompt | FontBigger | FontSmaller
        | FontReset => KEY_GROUPS[2],
        _ => KEY_GROUPS[3],
    }
}

/// Every command with a shortcut: its name and its keys.
fn keys(os: Os) -> impl Iterator<Item = (AppCommand, &'static str, String)> {
    KEYS_ONLY
        .iter()
        .chain(shortcuts::COMMANDS)
        .map(move |(cmd, name)| (*cmd, name.trim_end_matches('…'), shortcuts::label(*cmd, os)))
        .filter(|(_, _, keys)| !keys.is_empty())
}

/// A search result.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Hit {
    section: Section,
    /// The setting to scroll to.
    id: &'static str,
    label: &'static str,
    help: &'static str,
    /// The shortcut, for a key.
    keys: String,
}

/// Settings and shortcuts that contain every word of `query`.
fn search(query: &str, os: Os) -> Vec<Hit> {
    let query = query.to_lowercase();
    let words: Vec<&str> = query.split_whitespace().collect();
    let matches = |texts: [&str; 3]| {
        let text = texts.join("\n").to_lowercase();
        words.iter().all(|w| text.contains(w))
    };
    let mut hits = Vec::new();
    for (section, _, title) in SECTIONS {
        hits.extend(
            SECTION_FIELDS
                .iter()
                .filter(|f| f.section == *section && matches([title, f.label, f.help]))
                .map(|f| Hit {
                    section: *section,
                    id: f.id,
                    label: f.label,
                    help: f.help,
                    keys: String::new(),
                }),
        );
        if *section == Section::Keyboard {
            hits.extend(
                keys(os)
                    .filter(|(_, name, keys)| matches([title, name, keys]))
                    .map(|(_, label, keys)| Hit {
                        section: *section,
                        id: "shortcuts",
                        label,
                        help: "",
                        keys,
                    }),
            );
        }
    }
    hits
}

/// The section above or below `now` among those `shown`.
fn step(shown: &[Section], now: Section, down: bool) -> Option<Section> {
    let at = match shown.iter().position(|s| *s == now) {
        Some(i) if down => (i + 1).min(shown.len() - 1),
        Some(i) => i.saturating_sub(1),
        None => 0,
    };
    shown.get(at).copied()
}

/// What the sheet remembers between frames, gone when it closes.
#[derive(Clone, Default)]
struct Sheet {
    /// The frame it was last drawn in.
    seen: u64,
    query: String,
    /// The search field had the keyboard.
    typing: bool,
    /// The setting to bring into view.
    goto: Option<&'static str>,
}

/// One line of text, cut with an ellipsis at `width`.
pub fn elided(
    ui: &egui::Ui,
    text: &str,
    font: FontId,
    color: egui::Color32,
    width: f32,
) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_string(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(0.0));
    ui.painter().layout_job(job)
}

/// Draws the groups and rows of a section.
pub struct Page<'a> {
    pub t: &'a Tokens,
    goto: Option<&'static str>,
    /// The next row is the first of its card.
    first: bool,
}

impl Page<'_> {
    /// A title over a card of rows.
    pub fn group(
        &mut self,
        ui: &mut egui::Ui,
        title: &str,
        add: impl FnOnce(&mut Self, &mut egui::Ui),
    ) {
        group_title(ui, title);
        self.first = true;
        let t = self.t;
        kit::card(ui, t, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            add(self, ui);
        });
        ui.add_space(20.0);
    }

    /// The hairline above every row but the first.
    pub fn line(&mut self, ui: &mut egui::Ui) {
        if !std::mem::take(&mut self.first) {
            kit::card_line(ui, self.t);
        }
    }

    /// The row of a setting of [`SECTION_FIELDS`], its control at the right.
    pub fn row(&mut self, ui: &mut egui::Ui, id: &'static str, add: impl FnOnce(&mut egui::Ui)) {
        let f = SECTION_FIELDS
            .iter()
            .find(|f| f.id == id)
            .expect("a setting listed in SECTION_FIELDS");
        self.text_row(ui, id, f.label, f.help, self.t.text_dim, add);
    }

    pub fn toggle(&mut self, ui: &mut egui::Ui, id: &'static str, on: &mut bool) {
        let t = self.t;
        let label = SECTION_FIELDS.iter().find(|f| f.id == id).map(|f| f.label);
        self.row(ui, id, |ui| {
            let r = kit::toggle(ui, on, t);
            r.widget_info(|| {
                WidgetInfo::selected(Role::Switch, true, *on, label.unwrap_or_default())
            });
        });
    }

    /// A row with its own words. Controls are as wide as they ask to be; the
    /// text wraps in what is left, and a control too wide for that goes below.
    pub fn text_row(
        &mut self,
        ui: &mut egui::Ui,
        key: &str,
        label: &str,
        help: &str,
        help_color: egui::Color32,
        add: impl FnOnce(&mut egui::Ui),
    ) {
        const PAD: f32 = 10.0;
        const GAP: f32 = 20.0;
        self.line(ui);
        let id = ui.scope_id().with(("row", key));
        let known = ui.data(|d| d.get_temp::<egui::Vec2>(id));
        let ctl = known.unwrap_or(vec2(120.0, 28.0));
        let full = ui.available_width();
        let below = full - ctl.x - GAP < 190.0;
        let text_w = if below { full } else { full - ctl.x - GAP };
        let title = ui.painter().layout(
            label.to_string(),
            kit::medium(kit::BODY),
            self.t.text,
            text_w,
        );
        let note = (!help.is_empty()).then(|| {
            ui.painter().layout(
                help.to_string(),
                FontId::proportional(kit::META),
                help_color,
                text_w,
            )
        });
        let text_h = title.size().y + note.as_ref().map_or(0.0, |n| n.size().y + 2.0);
        let inner_h = if below {
            text_h + 8.0 + ctl.y
        } else {
            text_h.max(ctl.y)
        };
        let (rect, resp) = ui.allocate_exact_size(vec2(full, inner_h + 2.0 * PAD), Sense::hover());
        resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, label));
        let inner = rect.shrink2(vec2(0.0, PAD));
        let mut at = if below {
            inner.min
        } else {
            pos2(inner.left(), inner.center().y - text_h / 2.0)
        };
        let title_h = title.size().y;
        ui.painter().galley(at, title, self.t.text);
        at.y += title_h + 2.0;
        if let Some(n) = note {
            ui.painter().galley(at, n, help_color);
        }
        let area = if below {
            Rect::from_min_max(pos2(inner.left(), inner.bottom() - ctl.y), inner.max)
        } else {
            Rect::from_min_max(pos2(inner.right() - ctl.x, inner.top()), inner.max)
        };
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .id_salt(("control", key))
                .max_rect(area)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        dialogs::field_style(&mut child, self.t);
        add(&mut child);
        let used = child.min_rect().size();
        let size = vec2(used.x, used.y.clamp(20.0, 400.0));
        let grew = known.is_none_or(|k| (k.x - size.x).abs() > 0.5);
        if grew {
            ui.data_mut(|d| d.insert_temp(id, size));
            ui.ctx().request_discard("a settings row was measured");
        }
        if self.goto == Some(key) {
            ui.scroll_to_rect(rect, Some(egui::Align::Center));
        }
    }
}

fn group_title(ui: &mut egui::Ui, title: &str) {
    ui.horizontal(|ui| {
        ui.add_space(14.0);
        ui.label(egui::RichText::new(title).font(kit::semibold(kit::BODY)));
    });
    ui.add_space(2.0);
}

#[allow(clippy::too_many_arguments)]
pub fn show(
    ctx: &egui::Context,
    open: &mut bool,
    section: &mut Section,
    s: &mut Settings,
    store: StoreKind,
    hosts: &[HostEntry],
    agent: &crate::ui::agent::SettingsView,
    show_token: &mut bool,
    t: &Tokens,
) -> Vec<Action> {
    let t = &dialogs::on_card(t);
    let mut out = Vec::new();
    let mut close = false;
    let state = egui::Id::unique("settings-sheet");
    let field_id = egui::Id::unique("settings-search");
    let now = ctx.cumulative_frame_nr();
    let mut sheet = ctx
        .data_mut(|d| d.remove_temp::<Sheet>(state))
        .filter(|x| x.seen + 1 >= now);
    let opened = sheet.is_none();
    let mut sheet = sheet.take().unwrap_or_default();

    // The search field keeps the keyboard; these keys act on the list.
    let mut refocus = opened;
    let mut go = None;
    let mut enter = false;
    if sheet.typing {
        let none = egui::Modifiers::NONE;
        ctx.input_mut(|i| {
            if i.consume_key(none, egui::Key::ArrowDown) {
                go = Some(true);
            }
            if i.consume_key(none, egui::Key::ArrowUp) {
                go = Some(false);
            }
            if !sheet.query.is_empty() {
                enter = i.consume_key(none, egui::Key::Enter);
                if i.consume_key(none, egui::Key::Escape) {
                    sheet.query.clear();
                    refocus = true;
                }
            }
        });
    }

    // The frame's own hairline is part of the sheet.
    let room = ctx.content_rect().size() - vec2(34.0, 34.0);
    let size = vec2(room.x.min(938.0), room.y.min(638.0));
    let modal = dialogs::sheet("settings-modal", 0, t).show(ctx, |ui| {
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        let list_w = if size.x < 720.0 { 176.0 } else { 224.0 };
        let (list, body) = rect.split_left_right_at_x(rect.left() + list_w);
        let round = RADIUS_L - 1;
        ui.painter().rect_filled(
            list,
            egui::CornerRadius {
                nw: round,
                sw: round,
                ne: 0,
                se: 0,
            },
            t.window,
        );
        ui.painter()
            .vline(list.right(), list.y_range(), Stroke::new(1.0, t.border));

        let mut left = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("list")
                .max_rect(list.shrink2(vec2(12.0, 16.0))),
        );
        left.horizontal(|ui| {
            ui.add_space(8.0);
            ui.label(egui::RichText::new("Settings").font(kit::semibold(15.0)));
        });
        left.add_space(6.0);
        let search_box =
            kit::search_field(&mut left, &mut sheet.query, "Search settings", field_id, t);
        if refocus {
            search_box.request_focus();
        }
        sheet.typing = search_box.has_focus();
        left.add_space(8.0);

        let searching = !sheet.query.trim().is_empty();
        let hits = if searching {
            search(&sheet.query, Os::current())
        } else {
            Vec::new()
        };
        let shown: Vec<Section> = SECTIONS
            .iter()
            .map(|(s, _, _)| *s)
            .filter(|s| !searching || hits.iter().any(|h| h.section == *s))
            .collect();
        if let Some(to) = go.and_then(|down| step(&shown, *section, down)) {
            *section = to;
        } else if searching
            && !shown.contains(section)
            && let Some(first) = shown.first()
        {
            *section = *first;
        }

        let mut chosen = None;
        egui::ScrollArea::vertical()
            .id_salt("settings-sections")
            .auto_shrink([false, false])
            .show(&mut left, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                for (sec, icon, label) in SECTIONS.iter().filter(|x| shown.contains(&x.0)) {
                    if section_entry(ui, *icon, label, section == sec, go.is_some(), t) {
                        chosen = Some((*sec, None));
                    }
                }
            });

        let pad = if size.x < 720.0 { 16.0 } else { 28.0 };
        let mut right = ui.new_child(egui::UiBuilder::new().id_salt("body").max_rect(
            Rect::from_min_max(
                pos2(body.left() + pad, body.top() + 16.0),
                pos2(body.right() - 4.0, body.bottom() - 1.0),
            ),
        ));
        let width = body.width() - 2.0 * pad;
        right.horizontal(|ui| {
            let title = if searching {
                "Search results"
            } else {
                SECTIONS
                    .iter()
                    .find(|(x, _, _)| x == section)
                    .map_or("", |x| x.2)
            };
            kit::title(ui, title);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_space(8.0);
                close = kit::icon_button(ui, icons::X, "Close", false, t).clicked();
            });
        });
        right.add_space(8.0);
        egui::ScrollArea::vertical()
            .id_salt(("settings-body", searching, *section as u8))
            .auto_shrink([false, false])
            .show(&mut right, |ui| {
                ui.set_width(width);
                if searching {
                    if hits.is_empty() {
                        ui.label(
                            egui::RichText::new(format!(
                                "No setting matches “{}”.",
                                sheet.query.trim()
                            ))
                            .color(t.text_dim),
                        );
                    }
                    let to = results(ui, &hits, go.is_some().then_some(*section), t);
                    chosen = chosen.or(to.map(|h| (h.section, Some(h.id))));
                    return;
                }
                let mut page = Page {
                    t,
                    goto: sheet.goto,
                    first: true,
                };
                section_body(
                    ui, &mut page, *section, s, store, hosts, agent, show_token, &mut out,
                );
                // The first pass after a jump may still be measuring its rows.
                if !ui.ctx().will_discard() {
                    sheet.goto = None;
                }
            });

        if enter {
            chosen = hits
                .iter()
                .find(|h| h.section == *section)
                .map(|h| (h.section, Some(h.id)));
        }
        if let Some((to, id)) = chosen {
            *section = to;
            sheet.goto = id;
            sheet.query.clear();
        }
    });
    if close || modal.should_close() {
        *open = false;
    } else {
        sheet.seen = now;
        ctx.data_mut(|d| d.insert_temp(state, sheet));
    }
    out
}

/// An entry of the section list. True when clicked.
fn section_entry(
    ui: &mut egui::Ui,
    icon: char,
    label: &str,
    on: bool,
    follow: bool,
    t: &Tokens,
) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::click());
    resp.widget_info(|| WidgetInfo::selected(Role::Button, true, on, label));
    if on {
        ui.painter().rect_filled(r, RADIUS_S, t.selected());
        if follow {
            ui.scroll_to_rect(r, None);
        }
    } else if resp.hovered() {
        ui.painter()
            .rect_filled(r, RADIUS_S, t.selected().gamma_multiply(0.5));
    }
    if resp.has_focus() {
        ui.painter()
            .rect_stroke(r, RADIUS_S, Stroke::new(1.0, t.ring()), StrokeKind::Inside);
    }
    icons::paint(
        ui.painter(),
        pos2(r.left() + 18.0, r.center().y),
        icon,
        kit::ICON,
        if on { t.accent } else { t.text_dim },
    );
    let text = elided(
        ui,
        label,
        if on {
            kit::medium(kit::BODY)
        } else {
            FontId::proportional(kit::BODY)
        },
        if on { t.text } else { t.text_dim },
        r.width() - 44.0,
    );
    ui.painter().galley(
        pos2(r.left() + 36.0, r.center().y - text.size().y / 2.0),
        text,
        t.text,
    );
    resp.clicked()
}

/// The matching settings under their section's name. Returns the one clicked.
fn results<'a>(
    ui: &mut egui::Ui,
    hits: &'a [Hit],
    follow: Option<Section>,
    t: &Tokens,
) -> Option<&'a Hit> {
    let mut clicked = None;
    for group in hits.chunk_by(|a, b| a.section == b.section) {
        let section = group[0].section;
        let title = SECTIONS
            .iter()
            .find(|(s, _, _)| *s == section)
            .map_or("", |x| x.2);
        let top = ui.cursor().min;
        group_title(ui, title);
        if follow == Some(section) {
            ui.scroll_to_rect(
                Rect::from_min_size(top, vec2(1.0, 24.0)),
                Some(egui::Align::Min),
            );
        }
        kit::card(ui, t, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for (i, h) in group.iter().enumerate() {
                if i > 0 {
                    kit::card_line(ui, t);
                }
                let height = if h.help.is_empty() { 34.0 } else { 48.0 };
                let (r, resp) =
                    ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
                resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, h.label));
                if resp.hovered() || resp.has_focus() {
                    ui.painter().rect_filled(
                        r.expand2(vec2(8.0, -2.0)),
                        RADIUS_S,
                        t.selected().gamma_multiply(0.6),
                    );
                }
                let label = elided(
                    ui,
                    h.label,
                    kit::medium(kit::BODY),
                    t.text,
                    r.width() - 100.0,
                );
                let help = (!h.help.is_empty()).then(|| {
                    let font = FontId::proportional(kit::META);
                    elided(ui, h.help, font, t.text_dim, r.width())
                });
                let label_h = label.size().y;
                let text_h = label_h + help.as_ref().map_or(0.0, |g| g.size().y + 2.0);
                let mut at = pos2(r.left(), r.center().y - text_h / 2.0);
                ui.painter().galley(at, label, t.text);
                at.y += label_h + 2.0;
                if let Some(g) = help {
                    ui.painter().galley(at, g, t.text_dim);
                }
                if !h.keys.is_empty() {
                    kit::keycap(ui.painter(), r.right_center(), &h.keys, t);
                }
                if resp.clicked() {
                    clicked = Some(h);
                }
            }
        });
        ui.add_space(20.0);
    }
    clicked
}

/// A number to type or drag, wide enough that its row never moves.
pub fn number(
    ui: &mut egui::Ui,
    value: egui::DragValue,
    range: std::ops::RangeInclusive<f32>,
    name: &str,
) -> egui::Response {
    let r = ui.add_sized([64.0, 28.0], value.range(range));
    r.widget_info(|| WidgetInfo::labeled(Role::SpinButton, true, name));
    r
}

/// Tells screen readers which setting a text field is for.
pub fn name_field(r: &egui::Response, name: &str) {
    // Only the name: the field itself told what it is, and that a password
    // must not be read out.
    r.ctx.accesskit_node_builder(r.id, |n| n.set_label(name));
}

/// Edits a size with a number and a slider, and applies it once they are let
/// go. Both sizes here move the slider or resize every terminal, on the remote
/// side too: applied on the way, the slider would run from under the pointer.
fn size(
    ui: &mut egui::Ui,
    name: &str,
    value: &mut f32,
    number: impl FnOnce(&mut egui::Ui, &mut f32) -> egui::Response,
    slider: impl FnOnce(&mut egui::Ui, &mut f32) -> egui::Response,
) {
    let id = ui.scope_id().with(("held", name));
    let pass = ui.ctx().cumulative_pass_nr();
    // A value left behind by a sheet closed halfway is not taken up again.
    let mut v = ui
        .data(|d| d.get_temp::<(u64, f32)>(id))
        .filter(|(at, _)| at + 1 >= pass)
        .map_or(*value, |(_, v)| v);
    let n = number(ui, &mut v);
    let s = slider(ui, &mut v);
    let held = n.has_focus() || n.is_pointer_button_down_on() || s.is_pointer_button_down_on();
    if held {
        ui.data_mut(|d| d.insert_temp(id, (pass, v)));
    } else {
        ui.data_mut(|d| d.remove::<(u64, f32)>(id));
        *value = v;
    }
}

fn slider(
    ui: &mut egui::Ui,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    step: f64,
    name: &str,
    t: &Tokens,
) -> egui::Response {
    ui.spacing_mut().slider_width = 140.0;
    // The rail is drawn in the fill of a resting control, which a card hides.
    ui.visuals_mut().widgets.inactive.bg_fill = t.text_dim.gamma_multiply(0.45);
    let v = f64::from(*value);
    let slider = egui::Slider::new(value, range)
        .step_by(step)
        .show_value(false)
        .trailing_fill(true);
    let r = ui.add(slider);
    r.widget_info(|| WidgetInfo::slider(true, v, name));
    r
}

/// A dot per accent, in its real colour.
fn accents(ui: &mut egui::Ui, value: &mut Accent, tint: Tint, t: &Tokens) {
    ui.spacing_mut().item_spacing.x = 4.0;
    let base = crate::theme::palette(tint, t.dark);
    for a in Accent::ALL {
        let on = *value == a;
        let color = a.on(base).accent;
        let (r, resp) = ui.allocate_exact_size(egui::Vec2::splat(26.0), Sense::click());
        resp.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, on, a.label()));
        ui.painter().circle_filled(r.center(), 8.0, color);
        if on || resp.has_focus() {
            ui.painter()
                .circle_stroke(r.center(), 11.5, Stroke::new(1.5, color));
        } else if resp.hovered() {
            ui.painter()
                .circle_stroke(r.center(), 11.5, Stroke::new(1.0, t.border));
        }
        if resp.on_hover_text(a.label()).clicked() {
            *value = a;
        }
    }
}

/// The colour schemes as small terminals, for the theme shown now.
fn gallery(ui: &mut egui::Ui, value: &mut Option<String>, t: &Tokens) {
    use facterm_term::palette::{DARK, LIGHT, SCHEMES};
    const GAP: f32 = 8.0;
    let own = Palette {
        bg: t.surface,
        ..if t.dark { DARK } else { LIGHT }
    };
    let tiles: Vec<(Option<&str>, &str, &Palette)> =
        std::iter::once((None, "Match interface", &own))
            .chain(SCHEMES.iter().map(|s| (Some(s.id), s.name, &s.palette)))
            .collect();
    // A scheme that no longer exists draws as the interface's own colours.
    let current = value
        .as_deref()
        .filter(|v| SCHEMES.iter().any(|s| s.id == *v))
        .map(str::to_string);
    let full = ui.available_width();
    let columns = ((full + GAP) / (120.0 + GAP)).floor().clamp(2.0, 4.0);
    let w = (full - GAP * (columns - 1.0)) / columns;
    ui.spacing_mut().item_spacing = egui::Vec2::splat(GAP);
    for row in tiles.chunks(columns as usize) {
        ui.horizontal(|ui| {
            for (id, name, p) in row {
                let on = current.as_deref() == *id;
                if scheme_tile(ui, w, name, p, on, t).clicked() {
                    *value = id.map(str::to_string);
                }
            }
        });
    }
}

fn scheme_tile(
    ui: &mut egui::Ui,
    w: f32,
    name: &str,
    p: &Palette,
    on: bool,
    t: &Tokens,
) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(vec2(w, 88.0), Sense::click());
    resp.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, on, name));
    if !ui.is_rect_visible(r) {
        return resp;
    }
    let painter = ui.painter();
    if resp.hovered() {
        painter.rect_filled(r, RADIUS_M, t.selected().gamma_multiply(0.5));
    }
    let (width, color) = if on {
        (1.5, t.accent)
    } else if resp.has_focus() {
        (1.0, t.ring())
    } else {
        (1.0, t.border)
    };
    painter.rect_stroke(r, RADIUS_M, Stroke::new(width, color), StrokeKind::Inside);
    let screen = Rect::from_min_size(r.min + vec2(5.0, 5.0), vec2(w - 10.0, 54.0));
    painter.rect_filled(screen, 8, p.bg);
    kit::hairline(painter, screen, 8, t.text.gamma_multiply(0.08));
    painter.text(
        screen.min + vec2(10.0, 8.0),
        Align2::LEFT_TOP,
        "Aa",
        kit::semibold(kit::BODY),
        p.fg,
    );
    for (i, c) in p.ansi[1..7].iter().enumerate() {
        painter.circle_filled(
            pos2(
                screen.left() + 14.0 + i as f32 * 12.0,
                screen.bottom() - 13.0,
            ),
            4.0,
            *c,
        );
    }
    let font = FontId::proportional(kit::META);
    let label = elided(
        ui,
        name,
        font,
        if on { t.text } else { t.text_dim },
        w - 20.0,
    );
    ui.painter().galley(
        pos2(r.left() + 10.0, r.bottom() - 6.0 - label.size().y),
        label,
        t.text,
    );
    resp
}

#[allow(clippy::too_many_arguments)]
fn section_body(
    ui: &mut egui::Ui,
    page: &mut Page,
    section: Section,
    s: &mut Settings,
    store: StoreKind,
    hosts: &[HostEntry],
    agent: &crate::ui::agent::SettingsView,
    show_token: &mut bool,
    out: &mut Vec<Action>,
) {
    let t = page.t;
    match section {
        Section::General => page.group(ui, "Saved passwords", |page, ui| {
            let (place, help, color) = match store {
                StoreKind::Keychain => (
                    "System keychain",
                    "Protected by your system.",
                    t.text_dim,
                ),
                StoreKind::EncryptedFile => (
                    "Encrypted file",
                    "No system keychain was found, so passwords are in an encrypted file next to the settings. This is weaker: anyone who can read your files can decrypt them.",
                    t.warning,
                ),
                StoreKind::Memory => (
                    "Memory only",
                    "Passwords cannot be saved right now. They are forgotten when facterm quits.",
                    t.warning,
                ),
            };
            page.text_row(ui, "store", "Where passwords are kept", help, color, |ui| {
                ui.label(egui::RichText::new(place).color(t.text_dim));
            });
        }),
        Section::Appearance => {
            page.group(ui, "Interface", |page, ui| {
                page.row(ui, "theme", |ui| {
                    kit::segmented(
                        ui,
                        &mut s.theme,
                        &[
                            (ThemePref::System, None, "System"),
                            (ThemePref::Light, None, "Light"),
                            (ThemePref::Dark, None, "Dark"),
                        ],
                        t,
                    );
                });
                page.row(ui, "tint", |ui| {
                    kit::segmented(ui, &mut s.tint, &Tint::ALL.map(|x| (x, None, x.label())), t);
                });
                page.row(ui, "accent", |ui| accents(ui, &mut s.accent, s.tint, t));
                page.row(ui, "ui_scale", |ui| {
                    let name = "Interface size";
                    let percent = |ui: &mut egui::Ui, v: &mut f32| {
                        let edit = egui::DragValue::new(v)
                            .speed(0.01)
                            .custom_formatter(|v, _| format!("{:.0} %", v * 100.0))
                            .custom_parser(|v| {
                                let v: f64 = v.trim().trim_end_matches('%').trim().parse().ok()?;
                                Some(v / 100.0)
                            });
                        number(ui, edit, 0.8..=1.5, name)
                    };
                    size(ui, name, &mut s.ui_scale, percent, |ui, v| {
                        slider(ui, v, 0.8..=1.5, 0.05, name, t)
                    });
                });
                page.toggle(ui, "reduce_motion", &mut s.reduce_motion);
            });
            page.group(ui, "Terminals", |page, ui| {
                page.row(ui, "font_size", |ui| {
                    let name = "Terminal font size";
                    let px = |ui: &mut egui::Ui, v: &mut f32| {
                        let edit = egui::DragValue::new(v)
                            .speed(0.1)
                            .max_decimals(0)
                            .suffix(" px");
                        number(ui, edit, FONT_MIN..=FONT_MAX, name)
                    };
                    size(ui, name, &mut s.font_size, px, |ui, v| {
                        slider(ui, v, FONT_MIN..=FONT_MAX, 1.0, name, t)
                    });
                });
                page.toggle(ui, "dim_inactive", &mut s.dim_inactive);
                let (value, when) = if t.dark {
                    (&mut s.scheme_dark, "Used while the interface is dark.")
                } else {
                    (&mut s.scheme_light, "Used while the interface is light.")
                };
                page.text_row(ui, "scheme", "Terminal colours", when, t.text_dim, |_| {});
                gallery(ui, value, t);
                ui.add_space(8.0);
            });
        }
        Section::Terminal => {
            use facterm_term::view::CursorStyle;
            page.group(ui, "Typing", |page, ui| {
                page.row(ui, "cursor", |ui| {
                    kit::segmented(
                        ui,
                        &mut s.cursor,
                        &[
                            (CursorStyle::Block, None, "Block"),
                            (CursorStyle::Bar, None, "Bar"),
                            (CursorStyle::Underline, None, "Underline"),
                        ],
                        t,
                    );
                });
            });
            page.group(ui, "Copy and paste", |page, ui| {
                page.toggle(ui, "copy_on_select", &mut s.copy_on_select);
                page.toggle(ui, "paste_guard", &mut s.paste_guard);
                page.toggle(ui, "osc52_clipboard", &mut s.osc52_clipboard);
            });
            page.group(ui, "Highlighting", |page, ui| {
                use facterm_core::highlight::Scheme;
                page.toggle(ui, "highlight", &mut s.highlight);
                page.row(ui, "highlight_scheme", |ui| {
                    kit::segmented(
                        ui,
                        &mut s.highlight_scheme,
                        &[
                            (Scheme::Default, None, "General"),
                            (Scheme::Network, None, "Network devices"),
                        ],
                        t,
                    );
                });
                page.row(ui, "highlight_rules", |ui| {
                    if kit::secondary_button_icon(ui, icons::PLUS, "Add rule", t).clicked() {
                        s.highlight_rules.push(facterm_core::highlight::Rule {
                            name: String::new(),
                            pattern: String::new(),
                            color: [0xe0, 0x8a, 0x2e],
                            case_insensitive: true,
                        });
                    }
                });
                rules(ui, &mut s.highlight_rules, t);
            });
        }
        Section::Keyboard => {
            let all: Vec<_> = keys(Os::current()).collect();
            for title in KEY_GROUPS {
                page.group(ui, title, |page, ui| {
                    for (_, name, keys) in all.iter().filter(|(c, _, _)| key_group(*c) == title) {
                        page.line(ui);
                        let (r, resp) = ui
                            .allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
                        resp.widget_info(|| {
                            WidgetInfo::labeled(Role::Label, true, format!("{name}, {keys}"))
                        });
                        let cap = kit::keycap(ui.painter(), r.right_center(), keys, t);
                        let font = FontId::proportional(kit::BODY);
                        let text = elided(ui, name, font, t.text, cap.left() - r.left() - 12.0);
                        ui.painter().galley(
                            pos2(r.left(), r.center().y - text.size().y / 2.0),
                            text,
                            t.text,
                        );
                    }
                });
            }
        }
        Section::Ssh => {
            page.group(ui, "Host key checking", |page, ui| {
                use facterm_core::known_hosts::HostKeyPolicy as P;
                page.row(ui, "host_key_policy", |ui| {
                    kit::segmented(
                        ui,
                        &mut s.host_key_policy,
                        &[P::Ask, P::AcceptNew, P::Strict].map(|p| (p, None, p.label())),
                        t,
                    );
                });
            });
            page.group(ui, "Known hosts", |page, ui| {
                page.row(ui, "known_hosts", |ui| {
                    let n = match hosts.len() {
0 => "None yet".to_string(),
n => parts::plural(n, "host"),
};
                    ui.label(egui::RichText::new(n).color(t.text_dim));
                });
                for h in hosts {
                    let host = if h.host.contains(':') {
                        format!("[{}]:{}", h.host, h.port)
                    } else {
                        format!("{}:{}", h.host, h.port)
                    };
                    let help = format!(
                        "{} {}\nAdded {} UTC",
                        h.algorithm,
                        h.fingerprint,
                        h.added.replace('T', " ").trim_end_matches('Z')
                    );
                    page.text_row(ui, &host, &host, &help, t.text_dim, |ui| {
                        let tip = "Forget this key; the next connection asks the host again";
                        if kit::icon_button(ui, icons::TRASH, tip, false, t).clicked() {
                            out.push(Action::RemoveHost(h.host.clone(), h.port));
                        }
                    });
                }
            });
        }
        Section::Logging => {
            page.group(ui, "Session logs", |page, ui| {
                page.toggle(ui, "log.enabled", &mut s.log.enabled);
                page.row(ui, "log.folder", |ui| {
                    let mut folder = s.log.folder.clone().unwrap_or_default();
                    let hint = s.log.folder_path().to_string_lossy().into_owned();
                    let edit = egui::TextEdit::singleline(&mut folder).hint_text(hint);
                    let r = parts::field(ui, edit, 210.0, t);
name_field(&r, "Folder for session logs");
if r.changed() {
                        s.log.folder = Some(folder).filter(|f| !f.trim().is_empty());
                    }
                    if kit::icon_button(ui, icons::FOLDER_SIMPLE, "Browse…", false, t).clicked()
                        && let Some(d) = rfd::FileDialog::new()
                            .set_title("Folder for session logs")
                            .pick_folder()
                    {
                        s.log.folder = Some(d.to_string_lossy().into_owned());
                    }
                    if kit::secondary_button(ui, "Open", t).clicked() {
                        out.push(Action::OpenLogFolder);
                    }
                });
                page.row(ui, "log.template", |ui| {
                    let edit = egui::TextEdit::singleline(&mut s.log.template);
                    name_field(&parts::field(ui, edit, 260.0, t), "Log file name");
                });
                page.toggle(ui, "log.timestamps", &mut s.log.timestamps);
            });
        }
        Section::Ai => page.group(ui, "Bring your own key", |page, ui| {
            page.row(ui, "ai_provider", |ui| {
                if kit::primary_button(ui, "Provider settings…", t).clicked() {
                    out.push(Action::AiSettings);
                }
            });
        }),
        Section::Agent => {
            let acts =
                crate::ui::agent::settings_section(ui, page, &mut s.agent, agent, show_token);
            out.extend(acts.into_iter().map(Action::Agent));
        }
        Section::Import => {
            page.group(ui, "Import sessions", |page, ui| {
                page.row(ui, "import.clients", |ui| {
                    if kit::primary_button(ui, "Import sessions…", t).clicked() {
                        out.push(Action::ImportMobaxterm);
                    }
                });
                page.row(ui, "import.electron", |ui| {
                    if kit::secondary_button(ui, "Import from facterm…", t).clicked() {
                        out.push(Action::Import);
                    }
                });
            });
            page.group(ui, "Encrypted backup", |page, ui| {
                page.row(ui, "backup.export", |ui| {
                    if kit::secondary_button(ui, "Export…", t).clicked() {
                        out.push(Action::ExportBackup);
                    }
                });
                page.row(ui, "backup.restore", |ui| {
                    if kit::secondary_button(ui, "Restore…", t).clicked() {
                        out.push(Action::RestoreBackup);
                    }
                });
            });
        }
    }
}

/// The user's highlighting rules, one line each.
fn rules(ui: &mut egui::Ui, list: &mut Vec<facterm_core::highlight::Rule>, t: &Tokens) {
    dialogs::field_style(ui, t);
    let mut remove = None;
    for (i, r) in list.iter_mut().enumerate() {
        ui.push_id(("rule", i), |ui| {
            ui.horizontal(|ui| {
                let name = egui::TextEdit::singleline(&mut r.name).hint_text("name");
                name_field(&parts::field(ui, name, 110.0, t), "Rule name");
                let pattern = egui::TextEdit::singleline(&mut r.pattern)
                    .hint_text(r"for example \bBGP\b")
                    .font(egui::TextStyle::Monospace);
                let w = (ui.available_width() - 190.0).max(100.0);
                name_field(&parts::field(ui, pattern, w, t), "Rule pattern");
                let mut c = egui::Color32::from_rgb(r.color[0], r.color[1], r.color[2]);
                if ui.color_edit_button_srgba(&mut c).changed() {
                    r.color = [c.r(), c.g(), c.b()];
                }
                parts::check(ui, &mut r.case_insensitive, "Any case", t)
                    .on_hover_text("Match capitals and small letters alike");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if kit::icon_button(ui, icons::TRASH, "Remove rule", false, t).clicked() {
                        remove = Some(i);
                    }
                });
            });
            if let Err(e) = facterm_core::highlight::Highlighter::validate(r) {
                parts::error(ui, &e.to_string(), t);
            }
            ui.add_space(8.0);
        });
    }
    if let Some(i) = remove {
        list.remove(i);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable as _;

    /// Every setting this window edits.
    const EDITED: &[&str] = &[
        "theme",
        "tint",
        "accent",
        "ui_scale",
        "reduce_motion",
        "font_size",
        "dim_inactive",
        "scheme",
        "cursor",
        "copy_on_select",
        "paste_guard",
        "osc52_clipboard",
        "highlight",
        "highlight_scheme",
        "highlight_rules",
        "log.enabled",
        "log.folder",
        "log.template",
        "log.timestamps",
        "store",
        "known_hosts",
        "host_key_policy",
        "agent.enabled",
        "agent.token",
        "agent.approval_timeout_secs",
        "agent.setup",
        "ai_provider",
        "shortcuts",
        "import.clients",
        "import.electron",
        "backup.export",
        "backup.restore",
    ];

    #[test]
    fn every_setting_is_in_a_section() {
        for id in EDITED {
            let n = SECTION_FIELDS.iter().filter(|f| f.id == *id).count();
            assert_eq!(n, 1, "{id} must be in exactly one section");
        }
        assert_eq!(SECTION_FIELDS.len(), EDITED.len());
    }

    #[test]
    fn sections_have_icons() {
        assert_eq!(SECTIONS.len(), 9);
        for (s, icon, label) in SECTIONS {
            assert!(!label.is_empty());
            assert!(
                crate::ui::icons::ALL.iter().any(|(_, c)| c == icon),
                "{s:?}"
            );
            assert!(
                SECTION_FIELDS.iter().any(|f| f.section == *s),
                "{s:?} is empty"
            );
        }
    }

    #[test]
    fn the_keyboard_section_lists_every_shortcut_once() {
        for os in [Os::Mac, Os::Other] {
            let all: Vec<_> = keys(os).collect();
            for (cmd, name) in shortcuts::COMMANDS {
                let n = all.iter().filter(|(c, _, _)| c == cmd).count();
                let bound = !shortcuts::label(*cmd, os).is_empty();
                assert_eq!(n, usize::from(bound), "{name}");
            }
            for (cmd, name) in KEYS_ONLY {
                assert!(all.iter().any(|(c, _, _)| c == cmd), "{name}");
            }
            for g in KEY_GROUPS {
                assert!(all.iter().any(|(c, _, _)| key_group(*c) == g), "{g}");
            }
        }
    }

    #[test]
    fn search_matches_labels_help_and_shortcuts() {
        let ids = |q: &str| -> Vec<&str> { search(q, Os::Other).iter().map(|h| h.id).collect() };
        assert_eq!(
            ids("PASTING several"),
            ["paste_guard"],
            "every word, any case"
        );
        assert_eq!(
            ids("fingerprint"),
            ["host_key_policy"],
            "the help text counts"
        );
        assert!(ids("no such thing").is_empty());
        let split = search("split right", Os::Other);
        assert_eq!(split.len(), 1);
        assert_eq!(
            (split[0].section, split[0].keys.as_str()),
            (Section::Keyboard, "Ctrl+Shift+D")
        );
    }

    #[test]
    fn arrows_step_through_the_sections_shown() {
        use Section::*;
        let shown = [Appearance, Ssh, Import];
        assert_eq!(step(&shown, Appearance, true), Some(Ssh));
        assert_eq!(step(&shown, Import, true), Some(Import));
        assert_eq!(step(&shown, Appearance, false), Some(Appearance));
        assert_eq!(step(&shown, Terminal, true), Some(Appearance));
        assert_eq!(step(&[], Terminal, true), None);
    }

    struct Sheet {
        open: bool,
        section: Section,
        settings: Settings,
        token: bool,
    }

    fn sheet(section: Section) -> Harness<'static, Sheet> {
        let mut h = Harness::builder()
            .with_size(egui::vec2(900.0, 560.0))
            .build_ui_state(
                |ui, s: &mut Sheet| {
                    crate::fonts::install_fonts(ui.ctx());
                    if !s.open {
                        return;
                    }
                    let view = crate::ui::agent::SettingsView {
                        url: None,
                        token: "",
                        error: None,
                        shared: 0,
                        exe: "facterm".into(),
                    };
                    show(
                        ui.ctx(),
                        &mut s.open,
                        &mut s.section,
                        &mut s.settings,
                        StoreKind::Keychain,
                        &[],
                        &view,
                        &mut s.token,
                        &crate::theme::DARK,
                    );
                },
                Sheet {
                    open: true,
                    section,
                    settings: Settings::default(),
                    token: false,
                },
            );
        for _ in 0..3 {
            h.step();
        }
        h
    }

    fn keys_in(h: &mut Harness<'_, Sheet>, keys: &[egui::Key]) {
        for k in keys {
            h.key_press(*k);
            h.step();
            h.step();
        }
    }

    fn type_in(h: &mut Harness<'_, Sheet>, text: &str) {
        h.event(egui::Event::Text(text.into()));
        h.step();
        h.step();
    }

    #[test]
    fn typing_searches_and_a_result_opens_its_section() {
        let mut h = sheet(Section::General);
        type_in(&mut h, "copy on");
        h.get_by_label("Copy on select").click();
        h.step();
        h.step();
        assert_eq!(h.state().section, Section::Terminal);
        assert!(h.query_by_label("Search results").is_none());

        let mut h = sheet(Section::General);
        type_in(&mut h, "log");
        assert!(h.query_by_label("Appearance").is_none(), "no match there");
        keys_in(&mut h, &[egui::Key::Enter]);
        assert!(h.query_by_label("Search results").is_none());
        assert_eq!(h.state().section, Section::Logging);
    }

    #[test]
    fn arrows_change_section_and_escape_clears_the_search_first() {
        let mut h = sheet(Section::General);
        keys_in(&mut h, &[egui::Key::ArrowDown, egui::Key::ArrowDown]);
        assert_eq!(h.state().section, Section::Terminal);
        keys_in(&mut h, &[egui::Key::ArrowUp]);
        assert_eq!(h.state().section, Section::Appearance);
        type_in(&mut h, "accent");
        keys_in(&mut h, &[egui::Key::Escape]);
        assert!(h.state().open);
        assert!(h.query_by_label("Search results").is_none());
        keys_in(&mut h, &[egui::Key::Escape]);
        assert!(!h.state().open);
    }

    #[test]
    fn the_gallery_edits_the_theme_shown() {
        let mut h = sheet(Section::Appearance);
        h.get_by_label("Rose").click();
        h.step();
        h.step();
        assert_eq!(h.state().settings.accent, Accent::Rose);
        h.get_by_label("Nord").scroll_to_me();
        for _ in 0..30 {
            h.step();
        }
        h.get_by_label("Nord").click();
        h.step();
        h.step();
        let s = &h.state().settings;
        assert_eq!(s.scheme_dark.as_deref(), Some("nord"));
        assert_eq!(s.scheme_light, None);
    }

    #[test]
    fn every_section_draws() {
        for (section, _, title) in SECTIONS {
            let h = sheet(*section);
            assert!(h.query_all_by_label(title).count() >= 1, "{section:?}");
        }
    }
}
