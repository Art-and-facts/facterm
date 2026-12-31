//! Command palette (baseline §9.8): go to a tab, connect to a host, run a
//! command. The ranked rows are kept between frames and only rebuilt when the
//! query or the category changes: the list can hold thousands of hosts.

use crate::shortcuts::{AppCommand, Tool};
use crate::theme::{RADIUS_L, Tokens};
use crate::ui::{icons, kit};
use egui::text::{LayoutJob, TextFormat};
use egui::{Align2, Color32, FontId, Key, Pos2, Rect, Response, Sense, Stroke, Ui, pos2, vec2};
use facterm_core::library::{QuickTarget, parse_quick_connect};
use facterm_core::palette::{item_positions, rank};

const WIDTH: f32 = 640.0;
const SEARCH_H: f32 = 52.0;
const FOOTER_H: f32 = 40.0;
const ROW_H: f32 = 36.0;
const SECTION_H: f32 = 28.0;
const NOTHING_H: f32 = 72.0;
/// Space around the rows, inside the sheet.
const LIST_PAD: f32 = 8.0;
/// What stays visible past the selected row, clear of the list's edge fade.
const LIST_EDGE: f32 = 20.0;
/// Rows PageUp and PageDown move by.
const PAGE: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Tab {
        ws: usize,
        tab: usize,
    },
    Session(String),
    Local,
    Workspace(usize),
    Command(AppCommand),
    /// An address typed in the palette that is not in the library.
    Quick(QuickTarget),
}

#[derive(Debug, Clone)]
pub struct Item {
    pub label: String,
    pub detail: String,
    /// The shortcut, or empty.
    pub hint: String,
    pub target: Target,
    /// Overrides the icon chosen from the target (e.g. a session's type).
    pub icon: Option<char>,
    /// Place in the recent list (0 = last opened).
    pub recent: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Category {
    All,
    Tabs,
    Hosts,
    Commands,
    Tools,
    Workspaces,
}

/// The categories in chip and section order, after All.
const CATEGORIES: [(Category, &str); 5] = [
    (Category::Tabs, "Tabs"),
    (Category::Hosts, "Hosts"),
    (Category::Commands, "Commands"),
    (Category::Tools, "Tools"),
    (Category::Workspaces, "Workspaces"),
];

impl Target {
    fn category(&self) -> Category {
        use AppCommand::{OpenSettings, OpenTool, ToggleTftp};
        match self {
            Target::Tab { .. } => Category::Tabs,
            Target::Session(_) | Target::Local | Target::Quick(_) => Category::Hosts,
            Target::Command(OpenTool(_) | ToggleTftp | OpenSettings) => Category::Tools,
            Target::Command(_) => Category::Commands,
            Target::Workspace(_) => Category::Workspaces,
        }
    }

    fn icon(&self) -> char {
        match self {
            Target::Tab { .. } | Target::Local => icons::TERMINAL,
            Target::Session(_) => icons::HARD_DRIVE,
            Target::Workspace(_) => icons::STACK,
            Target::Command(c) => command_icon(*c),
            Target::Quick(_) => icons::LIGHTNING,
        }
    }
}

fn command_icon(c: AppCommand) -> char {
    use AppCommand::*;
    match c {
        ShowHome => icons::HOUSE,
        NewSession => icons::PLUS,
        NewLocalTab => icons::TERMINAL,
        Reconnect => icons::REFRESH,
        CloseTab | ClosePane => icons::X,
        ReopenTab => icons::UNDO,
        RenameTab => icons::PENCIL,
        ToggleOverview => icons::CARDS,
        ToggleInbox => icons::BELL,
        MoveTabLeft => icons::ARROW_LEFT,
        MoveTabRight => icons::ARROW_RIGHT,
        NextTab => icons::CARET_RIGHT,
        PrevTab => icons::CARET_LEFT,
        ExportOutput => icons::EXPORT,
        ToggleAi => icons::SPARKLE,
        QuickScan => icons::GAUGE,
        AnalyzeDevice => icons::ROBOT,
        SplitRight => icons::SPLIT_H,
        SplitDown => icons::SPLIT_V,
        ToggleZoom => icons::ARROWS_OUT,
        ToggleSidebar => icons::SIDEBAR,
        ToggleExplorer => icons::FOLDER,
        ToggleMultiExec => icons::BROADCAST,
        Find => icons::SEARCH,
        Clear => icons::ERASER,
        PrevPrompt => icons::CARET_UP,
        NextPrompt => icons::CARET_DOWN,
        FontBigger | FontSmaller | FontReset => icons::TEXT_AA,
        ToggleHighlight => icons::HIGHLIGHTER,
        ToggleTftp => icons::ARROWS_DOWN_UP,
        OpenSettings => icons::GEAR,
        // The rail's icons, so a tool looks the same in both places.
        OpenTool(Tool::Tunnels) => icons::ARROWS_LR,
        OpenTool(Tool::NetTools) => icons::NETWORK,
        OpenTool(Tool::Monitoring) => icons::CHART_LINE,
        OpenTool(Tool::Automation) => icons::CODE,
        OpenTool(Tool::Backups) => icons::GIT_DIFF,
        OpenTool(Tool::Import) => icons::IMPORT,
        OpenTool(Tool::Security) => icons::LOCK_KEY,
        _ => icons::LIGHTNING,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Row {
    Section(&'static str),
    /// The line saying that nothing matches.
    Nothing,
    /// An index into the items.
    Item(usize),
    /// The typed address (`Palette::quick`).
    Quick,
}

impl Row {
    fn height(self) -> f32 {
        match self {
            Row::Section(_) => SECTION_H,
            Row::Nothing => NOTHING_H,
            Row::Item(_) | Row::Quick => ROW_H,
        }
    }
}

pub struct Palette {
    items: Vec<Item>,
    query: String,
    category: Category,
    /// All, then the categories that have items.
    chips: Vec<(Category, &'static str)>,
    rows: Vec<Row>,
    /// The top of each row in the list, then the end of the last one.
    tops: Vec<f32>,
    /// The rows that can be selected.
    picks: Vec<usize>,
    /// An index into `picks`.
    selected: usize,
    quick: Option<Item>,
    /// Where to scroll the list on the next frame.
    scroll_to: Option<f32>,
    /// The list's scroll offset and height, as last drawn.
    offset: f32,
    view_h: f32,
}

impl Palette {
    pub fn new(items: Vec<Item>) -> Palette {
        let mut chips = vec![(Category::All, "All")];
        chips.extend(
            CATEGORIES
                .into_iter()
                .filter(|(c, _)| items.iter().any(|i| i.target.category() == *c)),
        );
        let mut p = Palette {
            items,
            query: String::new(),
            category: Category::All,
            chips,
            rows: Vec::new(),
            tops: Vec::new(),
            picks: Vec::new(),
            selected: 0,
            quick: None,
            scroll_to: None,
            offset: 0.0,
            view_h: f32::INFINITY,
        };
        p.refresh();
        p
    }

    /// Rebuilds the rows for the query and category, and selects the first.
    fn refresh(&mut self) {
        self.rows.clear();
        self.quick = None;
        let query = self.query.trim();
        let of = |c: Category| {
            let items = &self.items;
            (0..items.len()).filter(move |&i| items[i].target.category() == c)
        };
        let section = self
            .chips
            .iter()
            .find(|(c, _)| *c == self.category && *c != Category::All);
        if query.is_empty() {
            if let Some(&(c, name)) = section {
                self.rows.push(Row::Section(name));
                self.rows.extend(of(c).map(Row::Item));
            } else {
                let mut recent: Vec<usize> = (0..self.items.len())
                    .filter(|&i| self.items[i].recent.is_some())
                    .collect();
                recent.sort_by_key(|&i| self.items[i].recent);
                if !recent.is_empty() {
                    self.rows.push(Row::Section("Recent"));
                    self.rows.extend(recent.into_iter().map(Row::Item));
                }
                for (c, name) in CATEGORIES {
                    let mut rest = of(c).filter(|&i| self.items[i].recent.is_none()).peekable();
                    if rest.peek().is_some() {
                        self.rows.push(Row::Section(name));
                        self.rows.extend(rest.map(Row::Item));
                    }
                }
            }
        } else {
            let pool: Vec<usize> = match section {
                Some(&(c, _)) => of(c).collect(),
                None => (0..self.items.len()).collect(),
            };
            let found = rank(
                query,
                pool.iter()
                    .map(|&i| (self.items[i].label.as_str(), self.items[i].detail.as_str())),
            );
            let nothing = found.is_empty();
            // 10.0.0.5 also matches a saved 10.0.0.50: an address can always
            // be connected to, a word only when it names nothing else.
            let quick = (nothing || crate::ui::home::looks_like_address(query))
                .then(|| parse_quick_connect(query))
                .flatten()
                .filter(|_| matches!(self.category, Category::All | Category::Hosts));
            // Enter must not open that other host: the address comes first
            // unless the best match is the very one typed.
            let first = quick.as_ref().is_some_and(|q| {
                found
                    .first()
                    .is_some_and(|&i| !names_host(&self.items[pool[i]], &q.host))
            });
            if first {
                self.rows.push(Row::Quick);
            }
            if nothing {
                self.rows.push(Row::Nothing);
            } else {
                self.rows
                    .extend(section.map(|&(_, name)| Row::Section(name)));
                self.rows
                    .extend(found.into_iter().map(|i| Row::Item(pool[i])));
            }
            if let Some(target) = quick {
                self.quick = Some(Item {
                    label: format!("Connect to {query}"),
                    detail: "over SSH".into(),
                    hint: String::new(),
                    target: Target::Quick(target),
                    icon: None,
                    recent: None,
                });
                if !first {
                    self.rows.push(Row::Quick);
                }
            }
        }

        self.tops.clear();
        self.picks.clear();
        let mut y = LIST_PAD;
        for (r, row) in self.rows.iter().enumerate() {
            self.tops.push(y);
            y += row.height();
            if matches!(row, Row::Item(_) | Row::Quick) {
                self.picks.push(r);
            }
        }
        self.tops.push(y);
        self.selected = 0;
        self.scroll_to = Some(0.0);
    }

    fn item(&self, row: Row) -> Option<&Item> {
        match row {
            Row::Item(i) => Some(&self.items[i]),
            Row::Quick => self.quick.as_ref(),
            Row::Section(_) | Row::Nothing => None,
        }
    }

    fn selected_item(&self) -> Option<&Item> {
        self.picks
            .get(self.selected)
            .and_then(|&r| self.item(self.rows[r]))
    }

    fn list_height(&self) -> f32 {
        self.tops.last().copied().unwrap_or(LIST_PAD) + LIST_PAD
    }

    /// Selects by keyboard and scrolls just enough to show the row.
    fn select(&mut self, pick: usize) {
        let Some(&r) = self.picks.get(pick) else {
            return;
        };
        self.selected = pick;
        // The first row of a section brings its label along.
        let first = match r.checked_sub(1) {
            Some(above) if matches!(self.rows[above], Row::Section(_)) => above,
            _ => r,
        };
        let offset = self.scroll_to.unwrap_or(self.offset);
        let top = (self.tops[first] - LIST_EDGE).max(0.0);
        let bottom = (self.tops[r + 1] + LIST_EDGE).min(self.list_height()) - self.view_h;
        if top < offset {
            self.scroll_to = Some(top);
        } else if bottom > offset {
            self.scroll_to = Some(bottom);
        }
    }

    fn step_category(&mut self, back: bool) {
        let n = self.chips.len();
        let at = self
            .chips
            .iter()
            .position(|(c, _)| *c == self.category)
            .unwrap_or(0);
        self.category = self.chips[(at + if back { n - 1 } else { 1 }) % n].0;
        self.refresh();
    }

    /// Takes the list's keys before the text field sees them. True when Enter
    /// was pressed. Arrows wrap around; pages stop at the ends.
    fn keys(&mut self, ctx: &egui::Context) -> bool {
        let mut enter = false;
        ctx.input_mut(|i| {
            i.events.retain(|e| {
                let egui::Event::Key {
                    key,
                    pressed: true,
                    repeat,
                    modifiers: m,
                    ..
                } = e
                else {
                    return true;
                };
                if *key == Key::Enter {
                    // The Enter that opened the palette may still be held.
                    enter |= !repeat;
                    return false;
                }
                if m.ctrl || m.alt || m.command {
                    return true;
                }
                let last = self.picks.len().saturating_sub(1);
                let at = self.selected;
                match key {
                    Key::Tab => self.step_category(m.shift),
                    Key::ArrowDown => self.select(if at >= last { 0 } else { at + 1 }),
                    Key::ArrowUp => self.select(if at == 0 { last } else { at - 1 }),
                    Key::PageDown => self.select((at + PAGE).min(last)),
                    Key::PageUp => self.select(at.saturating_sub(PAGE)),
                    // With Shift they select text in the field.
                    Key::Home if !m.shift => self.select(0),
                    Key::End if !m.shift => self.select(last),
                    _ => return true,
                }
                false
            });
        });
        enter
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Close,
    /// Run the target; the flag = Shift held (open hosts in a split).
    Run(Target, bool),
}

pub fn show(ctx: &egui::Context, p: &mut Palette, t: &Tokens) -> Option<Outcome> {
    let enter = p.keys(ctx);
    let mut clicked = None;
    let screen = ctx.content_rect();
    let width = WIDTH.min(screen.width() - 48.0);
    let list_h = (screen.height() * 0.56).min(420.0);
    let id = egui::Id::unique("palette");
    let resp = egui::Modal::new(id)
        .frame(kit::sheet_frame(t))
        .backdrop_color(Color32::from_black_alpha(if t.dark { 128 } else { 48 }))
        .area(
            egui::Modal::default_area(id)
                .anchor(Align2::CENTER_TOP, [0.0, (screen.height() * 0.13).round()]),
        )
        .show(ctx, |ui| {
            ui.set_width(width);
            ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
            if search_row(ui, &mut p.query, t).changed() {
                p.refresh();
            }
            let chosen = egui::Frame::new()
                .inner_margin(egui::Margin {
                    left: 10,
                    right: 10,
                    top: 8,
                    bottom: 0,
                })
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| kit::chips(ui, &mut p.category, &p.chips, t))
                        .inner
                })
                .inner;
            if chosen {
                p.refresh();
            }
            clicked = list(ui, p, list_h, t);
            footer(ui, p.selected_item(), t);
        });
    let run = clicked.or_else(|| {
        enter
            .then(|| p.selected_item().map(|i| i.target.clone()))
            .flatten()
    });
    if let Some(target) = run {
        return Some(Outcome::Run(target, ctx.input(|i| i.modifiers.shift)));
    }
    resp.should_close().then_some(Outcome::Close)
}

fn line(ui: &Ui, rect: Rect, y: f32, t: &Tokens) {
    ui.painter().hline(
        rect.x_range(),
        y,
        Stroke::new(1.0, t.border.gamma_multiply(0.7)),
    );
}

/// Whether `item` is the host `host` itself, by its name or its address
/// ("admin@10.0.0.5:22 · Lab").
fn names_host(item: &Item, host: &str) -> bool {
    item.label.eq_ignore_ascii_case(host)
        || item.detail.split([' ', '@']).any(|w| {
            w.strip_prefix(host)
                .is_some_and(|port| port.is_empty() || port.starts_with(':'))
        })
}

fn search_row(ui: &mut Ui, query: &mut String, t: &Tokens) -> Response {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), SEARCH_H), Sense::hover());
    let y = rect.center().y;
    icons::paint(
        ui.painter(),
        pos2(rect.left() + 26.0, y),
        icons::SEARCH,
        18.0,
        t.text_dim,
    );
    line(ui, rect, rect.bottom() - 0.5, t);
    let field = Rect::from_min_max(
        pos2(rect.left() + 46.0, rect.top()),
        pos2(rect.right() - 16.0, rect.bottom() - 1.0),
    );
    let resp = ui.put(
        field,
        egui::TextEdit::singleline(query)
            .id(egui::Id::unique("palette-query"))
            .hint_text(
                egui::RichText::new("Go to a tab, connect to a host, run a command…").size(16.0),
            )
            .frame(egui::Frame::NONE)
            .margin(egui::Margin::ZERO)
            .align(Align2::LEFT_CENTER)
            .desired_width(field.width())
            // Tab moves between the chips, not out of the field.
            .lock_focus(true)
            .font(FontId::proportional(16.0)),
    );
    // Typing goes to the query whatever was clicked last.
    if !resp.has_focus() {
        resp.request_focus();
    }
    resp
}

/// The rows; only those in view are laid out. Returns the clicked target.
fn list(ui: &mut Ui, p: &mut Palette, max_h: f32, t: &Tokens) -> Option<Target> {
    let mut clicked = None;
    let mut area = egui::ScrollArea::vertical()
        .id_salt("palette-list")
        .max_height(max_h)
        .auto_shrink([false, true]);
    if let Some(y) = p.scroll_to.take() {
        area = area.vertical_scroll_offset(y);
    }
    let out = area.show_viewport(ui, |ui, view| {
        let origin = ui.max_rect().min;
        let width = ui.available_width();
        ui.set_width(width);
        ui.set_height(p.list_height());
        let moved = ui.input(|i| i.pointer.delta() != egui::Vec2::ZERO);
        let first = p
            .tops
            .partition_point(|y| *y <= view.min.y)
            .saturating_sub(1);
        for r in first..p.rows.len() {
            if p.tops[r] >= view.max.y {
                break;
            }
            let row = p.rows[r];
            let rect = Rect::from_min_size(
                origin + vec2(LIST_PAD, p.tops[r]),
                vec2(width - 2.0 * LIST_PAD, row.height()),
            );
            match row {
                Row::Section(name) => {
                    ui.painter().text(
                        pos2(rect.left() + 10.0, rect.center().y + 2.0),
                        Align2::LEFT_CENTER,
                        name,
                        kit::semibold(kit::META),
                        t.text_dim,
                    );
                }
                Row::Nothing => {
                    let text = format!("Nothing matches “{}”", p.query.trim());
                    ui.put(
                        rect.shrink2(vec2(10.0, 0.0)),
                        egui::Label::new(
                            egui::RichText::new(text).size(kit::BODY).color(t.text_dim),
                        )
                        .truncate(),
                    );
                }
                Row::Item(_) | Row::Quick => {
                    let resp = ui.interact(rect, ui.scope_id().with(row), Sense::click());
                    if moved
                        && resp.hovered()
                        && let Ok(pick) = p.picks.binary_search(&r)
                    {
                        p.selected = pick;
                    }
                    let selected = p.picks.get(p.selected) == Some(&r);
                    let Some(item) = p.item(row) else { continue };
                    resp.widget_info(|| {
                        egui::WidgetInfo::selected(egui::Role::Button, true, selected, &item.label)
                    });
                    let query = if row == Row::Quick {
                        ""
                    } else {
                        p.query.trim()
                    };
                    paint_item(ui, rect, item, query, selected, t);
                    if resp.clicked() {
                        clicked = Some(item.target.clone());
                    }
                }
            }
        }
    });
    p.offset = out.state.clamped_offset().y;
    p.view_h = out.inner_rect.height();
    clicked
}

fn paint_item(ui: &Ui, rect: Rect, item: &Item, query: &str, selected: bool, t: &Tokens) {
    const GAP: f32 = 10.0;
    let painter = ui.painter();
    let y = rect.center().y;
    if selected {
        // Concentric with the sheet's corners.
        painter.rect_filled(rect, f32::from(RADIUS_L) - LIST_PAD, t.selected());
    }
    icons::paint(
        painter,
        pos2(rect.left() + 18.0, y),
        item.icon.unwrap_or_else(|| item.target.icon()),
        kit::ICON,
        if selected { t.text } else { t.text_dim },
    );
    let left = rect.left() + 38.0;
    let mut right = rect.right() - 10.0;
    if !item.hint.is_empty() {
        right = kit::keycap(painter, pos2(right, y), &item.hint, t).left() - GAP;
    }

    let (in_label, in_detail) = item_positions(query, &item.label, &item.detail);
    let rest = if query.is_empty() || selected {
        t.text
    } else {
        t.text_dim
    };
    let width = right - left;
    let layout = |text: &str, hits: &[usize], size: f32, rest: Color32, max: f32| {
        painter.layout_job(marked(text, hits, size, rest, t.text, max))
    };
    let detail = |max: f32| layout(&item.detail, &in_detail, kit::META, t.text_dim, max);
    if item.detail.is_empty() {
        let label = layout(&item.label, &in_label, kit::BODY, rest, width);
        painter.galley(pos2(left, y - label.size().y / 2.0), label, rest);
        return;
    }
    // A long label leaves the detail up to 40 % of the row.
    let mut second = detail(width);
    let reserved = second.size().x.min(width * 0.4) + GAP;
    let label = layout(&item.label, &in_label, kit::BODY, rest, width - reserved);
    let x = left + label.size().x + GAP;
    if x + second.size().x > right {
        second = detail(right - x);
    }
    painter.galley(pos2(left, y - label.size().y / 2.0), label, rest);
    painter.galley(pos2(x, y - second.size().y / 2.0), second, t.text_dim);
}

/// One line of `text`, cut with an ellipsis at `max`, the chars at `hits`
/// (ascending) set in semibold `strong`.
fn marked(
    text: &str,
    hits: &[usize],
    size: f32,
    rest: Color32,
    strong: Color32,
    max: f32,
) -> LayoutJob {
    let mut job = LayoutJob {
        break_on_newline: false,
        wrap: egui::text::TextWrapping::truncate_at_width(max),
        ..Default::default()
    };
    let mut run = |s: &str, hit: bool| {
        let format = if hit {
            TextFormat::simple(kit::semibold(size), strong)
        } else {
            TextFormat::simple(FontId::proportional(size), rest)
        };
        job.append(s, 0.0, format);
    };
    let mut hits = hits.iter().peekable();
    let (mut start, mut hit) = (0, hits.peek() == Some(&&0));
    for (n, (at, _)) in text.char_indices().enumerate() {
        let now = hits.next_if(|h| **h == n).is_some();
        if now != hit {
            run(&text[start..at], hit);
            (start, hit) = (at, now);
        }
    }
    run(&text[start..], hit);
    job
}

/// [`kit::keycap`] by its left edge.
fn keycap_from(ui: &Ui, left_center: Pos2, text: &str, t: &Tokens) -> Rect {
    let mut measure = ui.painter().clone();
    measure.set_invisible();
    let width = kit::keycap(&measure, left_center, text, t).width();
    kit::keycap(ui.painter(), left_center + vec2(width, 0.0), text, t)
}

fn footer(ui: &mut Ui, selected: Option<&Item>, t: &Tokens) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), FOOTER_H), Sense::hover());
    line(ui, rect, rect.top() + 0.5, t);
    let y = rect.center().y;
    let text = |at: Pos2, align: Align2, s: &str| {
        ui.painter()
            .text(at, align, s, FontId::proportional(kit::META), t.text_dim)
    };
    let (enter, split) = if cfg!(target_os = "macos") {
        ("↩", "⇧↩")
    } else {
        ("Enter", "Shift+Enter")
    };
    let mut x = rect.left() + 16.0;
    let mut hint = |caps: &[&str], what: &str| {
        for cap in caps {
            x = keycap_from(ui, pos2(x, y), cap, t).right() + 4.0;
        }
        x = text(pos2(x + 2.0, y), Align2::LEFT_CENTER, what).right() + 16.0;
    };
    hint(&["↑", "↓"], "navigate");
    if let Some(item) = selected {
        hint(&[enter], "open");
        if matches!(item.target, Target::Session(_)) {
            hint(&[split], "open in a split");
        }
    }
    let close = text(pos2(rect.right() - 16.0, y), Align2::RIGHT_CENTER, "close");
    kit::keycap(ui.painter(), pos2(close.left() - 6.0, y), "esc", t);
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::Modifiers;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    fn item(label: &str, detail: &str, target: Target) -> Item {
        Item {
            label: label.into(),
            detail: detail.into(),
            hint: String::new(),
            target,
            icon: None,
            recent: None,
        }
    }

    fn host(name: &str, recent: Option<usize>) -> Item {
        Item {
            recent,
            ..item(name, "admin@10.0.0.1", Target::Session(name.into()))
        }
    }

    fn command(c: AppCommand, label: &str) -> Item {
        item(label, "", Target::Command(c))
    }

    fn sample() -> Vec<Item> {
        vec![
            item("web", "1 · Connected", Target::Tab { ws: 0, tab: 0 }),
            host("core-rtr", Some(1)),
            host("edge-sw", None),
            host("lab", Some(0)),
            command(AppCommand::SplitRight, "Split right"),
            command(AppCommand::OpenSettings, "Settings…"),
            command(AppCommand::OpenTool(Tool::Tunnels), "Tunnels…"),
        ]
    }

    /// The rows as text; sections start with "#".
    fn rows(p: &Palette) -> Vec<String> {
        p.rows
            .iter()
            .map(|r| match r {
                Row::Section(s) => format!("# {s}"),
                Row::Nothing => "nothing".into(),
                r => p.item(*r).unwrap().label.clone(),
            })
            .collect()
    }

    fn typed(p: &mut Palette, query: &str) {
        p.query = query.into();
        p.refresh();
    }

    type State = (Palette, Option<Outcome>);

    fn harness(items: Vec<Item>) -> Harness<'static, State> {
        let mut h = Harness::builder()
            .with_size(vec2(1000.0, 700.0))
            .with_context_setup(crate::fonts::install_fonts)
            .build_ui_state(
                |ui, s: &mut State| {
                    let t = crate::theme::DARK;
                    if let Some(o) = show(ui.ctx(), &mut s.0, &t) {
                        s.1 = Some(o);
                    }
                },
                (Palette::new(items), None),
            );
        h.run_steps(3);
        h
    }

    fn press(h: &mut Harness<'static, State>, m: Modifiers, key: Key) {
        h.key_press_modifiers(m, key);
        h.run_steps(2);
    }

    fn selected(h: &Harness<'static, State>) -> String {
        h.state().0.selected_item().unwrap().label.clone()
    }

    #[test]
    fn empty_query_groups_items_with_recents_first_and_once() {
        let p = Palette::new(sample());
        assert_eq!(
            rows(&p),
            [
                "# Recent",
                "lab",
                "core-rtr",
                "# Tabs",
                "web",
                "# Hosts",
                "edge-sw",
                "# Commands",
                "Split right",
                "# Tools",
                "Settings…",
                "Tunnels…",
            ]
        );
    }

    #[test]
    fn a_section_whose_items_are_all_recent_is_left_out() {
        let p = Palette::new(vec![host("a", Some(0))]);
        assert_eq!(rows(&p), ["# Recent", "a"]);
    }

    #[test]
    fn chips_only_for_categories_with_items() {
        let p = Palette::new(sample());
        let names: Vec<_> = p.chips.iter().map(|(_, n)| *n).collect();
        assert_eq!(names, ["All", "Tabs", "Hosts", "Commands", "Tools"]);
    }

    #[test]
    fn searching_all_is_one_ranked_list() {
        let mut p = Palette::new(sample());
        typed(&mut p, "sp");
        assert_eq!(rows(&p), ["Split right"]);
        typed(&mut p, "r");
        // "core-rtr" has it at 2, "Split right" at 6.
        assert_eq!(rows(&p)[..2], ["core-rtr", "Split right"]);
        assert!(!rows(&p).iter().any(|r| r.starts_with('#')));
    }

    #[test]
    fn a_chip_filters_with_and_without_a_query() {
        let mut p = Palette::new(sample());
        p.category = Category::Hosts;
        p.refresh();
        assert_eq!(rows(&p), ["# Hosts", "core-rtr", "edge-sw", "lab"]);
        typed(&mut p, "sw");
        assert_eq!(rows(&p), ["# Hosts", "edge-sw"]);
        typed(&mut p, "split");
        assert_eq!(rows(&p)[0], "nothing");
    }

    #[test]
    fn an_unknown_address_offers_to_connect() {
        let mut p = Palette::new(sample());
        typed(&mut p, " root@192.168.7.9:2222 ");
        assert_eq!(rows(&p), ["nothing", "Connect to root@192.168.7.9:2222"]);
        assert_eq!(
            p.selected_item().unwrap().target,
            Target::Quick(QuickTarget {
                user: Some("root".into()),
                host: "192.168.7.9".into(),
                port: 2222,
            })
        );
        typed(&mut p, "no such thing");
        assert_eq!(rows(&p), ["nothing"]);
        p.category = Category::Tools;
        typed(&mut p, "root@192.168.7.9");
        assert_eq!(rows(&p), ["nothing"], "only hosts can be connected to");
    }

    #[test]
    fn an_address_opens_that_address() {
        let saved = |name: &str, ip: &str| Item {
            detail: format!("admin@{ip}:22 · Lab"),
            ..item(name, "", Target::Session(name.into()))
        };
        let mut p = Palette::new(vec![saved("dist", "10.0.0.50"), saved("core", "10.0.0.51")]);
        typed(&mut p, "10.0.0.5");
        assert_eq!(p.selected_item().unwrap().label, "Connect to 10.0.0.5");
        assert_eq!(rows(&p).len(), 3, "the others stay in reach");
        typed(&mut p, "10.0.0.50");
        assert_eq!(p.selected_item().unwrap().label, "dist");
        typed(&mut p, "admin@10.0.0.51");
        assert_eq!(p.selected_item().unwrap().label, "core");
    }

    #[test]
    fn every_offered_command_has_its_own_kind_of_icon() {
        for (c, label) in crate::shortcuts::COMMANDS {
            assert!(
                *c == AppCommand::QuickConnect || command_icon(*c) != icons::LIGHTNING,
                "{label}"
            );
        }
    }

    #[test]
    fn marked_text_splits_on_chars_not_bytes() {
        let job = marked(
            "Été ok",
            &[1, 2, 5],
            13.0,
            Color32::GRAY,
            Color32::WHITE,
            99.0,
        );
        let runs: Vec<_> = job
            .sections
            .iter()
            .map(|s| {
                (
                    &job.text[s.byte_range.start.0..s.byte_range.end.0],
                    s.format.color,
                )
            })
            .collect();
        assert_eq!(
            runs,
            [
                ("É", Color32::GRAY),
                ("té", Color32::WHITE),
                (" o", Color32::GRAY),
                ("k", Color32::WHITE)
            ]
        );
    }

    #[test]
    fn arrows_wrap_and_pages_stop_at_the_ends() {
        let mut h = harness((0..30).map(|i| host(&format!("h{i:02}"), None)).collect());
        let none = Modifiers::NONE;
        for (key, want) in [
            (Key::ArrowUp, "h29"),
            (Key::ArrowDown, "h00"),
            (Key::ArrowDown, "h01"),
            (Key::PageDown, "h09"),
            (Key::End, "h29"),
            (Key::PageDown, "h29"),
            (Key::Home, "h00"),
            (Key::PageUp, "h00"),
        ] {
            press(&mut h, none, key);
            assert_eq!(selected(&h), want, "after {key:?}");
        }
    }

    #[test]
    fn long_lists_lay_out_the_view_only_and_follow_the_selection() {
        let mut h = harness((0..5000).map(|i| host(&format!("h{i:04}"), None)).collect());
        let drawn = |h: &Harness<'static, State>| {
            h.query_all_by(|n| {
                n.label()
                    .is_some_and(|l| l.starts_with('h') && l.len() == 5)
            })
            .count()
        };
        assert!((8..=14).contains(&drawn(&h)), "{}", drawn(&h));
        for key in [Key::End, Key::PageUp, Key::PageUp, Key::ArrowUp, Key::Home] {
            press(&mut h, Modifiers::NONE, key);
            let name = selected(&h);
            let row = h.get_by_label(&name).rect();
            let p = &h.state().0;
            let top = p.tops[p.picks[p.selected]] - p.offset;
            assert!(top >= 0.0 && top + ROW_H <= p.view_h, "{name}: {row:?}");
            assert!((8..=14).contains(&drawn(&h)));
        }
    }

    #[test]
    fn tab_moves_between_chips_while_typing() {
        let mut h = harness(sample());
        h.event(egui::Event::Text("s".into()));
        h.run_steps(2);
        press(&mut h, Modifiers::NONE, Key::Tab);
        press(&mut h, Modifiers::NONE, Key::Tab);
        assert_eq!(h.state().0.category, Category::Hosts);
        h.event(egui::Event::Text("w".into()));
        h.run_steps(2);
        assert_eq!(h.state().0.query, "sw");
        assert_eq!(rows(&h.state().0), ["# Hosts", "edge-sw"]);
        for _ in 0..3 {
            press(&mut h, Modifiers::SHIFT, Key::Tab);
        }
        assert_eq!(h.state().0.category, Category::Tools);
    }

    #[test]
    fn enter_runs_and_shift_enter_asks_for_a_split() {
        let lab = Target::Session("lab".into());
        let mut h = harness(sample());
        press(&mut h, Modifiers::NONE, Key::Enter);
        assert_eq!(h.state().1, Some(Outcome::Run(lab.clone(), false)));
        press(&mut h, Modifiers::SHIFT, Key::Enter);
        assert_eq!(h.state().1, Some(Outcome::Run(lab, true)));
    }

    #[test]
    fn enter_in_the_same_frame_as_the_text_runs_what_was_typed() {
        let mut h = harness(sample());
        h.event(egui::Event::Text("split".into()));
        h.key_press(Key::Enter);
        h.run_steps(2);
        assert_eq!(
            h.state().1,
            Some(Outcome::Run(Target::Command(AppCommand::SplitRight), false))
        );
    }

    #[test]
    fn enter_with_nothing_to_run_keeps_the_palette_open() {
        let mut h = harness(sample());
        h.event(egui::Event::Text("no such thing".into()));
        h.run_steps(2);
        press(&mut h, Modifiers::NONE, Key::Enter);
        assert_eq!(h.state().1, None);
        press(&mut h, Modifiers::NONE, Key::Escape);
        assert_eq!(h.state().1, Some(Outcome::Close));
    }

    #[test]
    fn a_click_runs_and_a_resting_pointer_does_not_select() {
        let mut h = harness(sample());
        let at = h.get_by_label("edge-sw").rect().center();
        h.hover_at(at - vec2(0.0, 2.0));
        h.step();
        h.hover_at(at);
        h.run_steps(2);
        assert_eq!(selected(&h), "edge-sw");
        press(&mut h, Modifiers::NONE, Key::Home);
        assert_eq!(selected(&h), "lab");
        h.get_by_label("Split right").click();
        h.run_steps(3);
        assert_eq!(
            h.state().1,
            Some(Outcome::Run(Target::Command(AppCommand::SplitRight), false))
        );
    }
}
