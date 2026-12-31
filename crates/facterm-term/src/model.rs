//! Terminal state: an `alacritty_terminal::Term` plus the VT parser that feeds it.

use crate::keys::TermModeFlags;
use crate::palette::{self, Palette};
use alacritty_terminal::event::{Event as TermEvent, EventListener, WindowSize};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::vte::ansi::{
    CursorShape, CursorStyle as AnsiCursorStyle, NamedColor, Processor, Rgb, StdSyncHandler,
};
use facterm_core::transport::TermSize;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

pub const SCROLLBACK: usize = 10_000;

/// Longest run of soft-wrapped rows followed on each side of the pointer.
const MAX_LINK_ROWS: i32 = 32;

/// The cursor's shape while the program has not chosen one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CursorStyle {
    #[default]
    Block,
    Bar,
    Underline,
}

/// The terminal's default shape: no escape sequence can select it, so seeing
/// it means the program has not asked for a shape. (`CSI ? 12 l`, sent by
/// ordinary `cnorm`, copies the default into the program's own style, so a
/// real shape here would get stuck there.)
const UNSET_SHAPE: CursorShape = CursorShape::HollowBlock;

/// Collects terminal events raised while parsing.
#[derive(Clone, Default)]
pub struct Listener {
    inner: Arc<Mutex<Pending>>,
}

enum Reply {
    Bytes(Vec<u8>),
    /// A colour query. Answered once the parser is done with the terminal,
    /// which holds the program's own colours; kept in line with the other
    /// replies because programs wait for them in order.
    Color(usize, Arc<dyn Fn(Rgb) -> String + Sync + Send>),
}

#[derive(Default)]
struct Pending {
    replies: Vec<Reply>,
    title: Option<Option<String>>,
    bell: bool,
    clipboard: Option<String>,
    size: TermSize,
}

impl EventListener for Listener {
    fn send_event(&self, event: TermEvent) {
        let mut p = self.inner.lock();
        match event {
            TermEvent::PtyWrite(s) => p.replies.push(Reply::Bytes(s.into_bytes())),
            TermEvent::Title(t) => p.title = Some(Some(t)),
            TermEvent::ResetTitle => p.title = Some(None),
            TermEvent::Bell => p.bell = true,
            TermEvent::ClipboardStore(_, s) => p.clipboard = Some(s),
            TermEvent::TextAreaSizeRequest(f) => {
                let s = p.size;
                let ws = WindowSize {
                    num_lines: s.rows,
                    num_cols: s.cols,
                    cell_width: s.px_w.checked_div(s.cols).unwrap_or(0),
                    cell_height: s.px_h.checked_div(s.rows).unwrap_or(0),
                };
                p.replies.push(Reply::Bytes(f(ws).into_bytes()));
            }
            TermEvent::ColorRequest(i, f) => p.replies.push(Reply::Color(i, f)),
            _ => {}
        }
    }
}

struct Dims {
    cols: usize,
    rows: usize,
}

impl Dimensions for Dims {
    fn total_lines(&self) -> usize {
        self.rows
    }
    fn screen_lines(&self) -> usize {
        self.rows
    }
    fn columns(&self) -> usize {
        self.cols
    }
}

/// A match from [`TermModel::find`]. `line` is in grid coordinates (negative = scrollback).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Match {
    pub line: i32,
    pub col_start: usize,
    /// Exclusive.
    pub col_end: usize,
}

pub struct TermModel {
    term: Term<Listener>,
    parser: Processor<StdSyncHandler>,
    listener: Listener,
    size: TermSize,
    title: Option<String>,
    bell: bool,
    palette: Palette,
    cursor_style: CursorStyle,
    /// Lines printed since the view left the bottom.
    unseen: usize,
}

impl TermModel {
    pub fn new(size: TermSize) -> TermModel {
        let size = size.clamped();
        let listener = Listener::default();
        listener.inner.lock().size = size;
        let config = Config {
            scrolling_history: SCROLLBACK,
            default_cursor_style: AnsiCursorStyle {
                shape: UNSET_SHAPE,
                blinking: false,
            },
            ..Config::default()
        };
        let dims = Dims {
            cols: size.cols as usize,
            rows: size.rows as usize,
        };
        TermModel {
            term: Term::new(config, &dims, listener.clone()),
            parser: Processor::new(),
            listener,
            size,
            title: None,
            bell: false,
            palette: palette::DARK,
            cursor_style: CursorStyle::default(),
            unseen: 0,
        }
    }

    /// The colours the terminal is shown with, also reported to programs.
    pub fn set_palette(&mut self, p: Palette) {
        self.palette = p;
    }

    /// Lines printed since the view left the bottom.
    pub(crate) fn unseen_lines(&mut self) -> usize {
        if self.display_offset() == 0 {
            self.unseen = 0;
        }
        self.unseen
    }

    pub fn palette(&self) -> Palette {
        self.palette
    }

    /// The cursor's shape while the program has not chosen one.
    pub fn set_cursor_style(&mut self, style: CursorStyle) {
        self.cursor_style = style;
    }

    /// The shape to draw: the program's (DECSCUSR), else the user's.
    pub(crate) fn cursor_shape(&self) -> CursorShape {
        match (self.term.cursor_style().shape, self.cursor_style) {
            (UNSET_SHAPE, CursorStyle::Block) => CursorShape::Block,
            (UNSET_SHAPE, CursorStyle::Bar) => CursorShape::Beam,
            (UNSET_SHAPE, CursorStyle::Underline) => CursorShape::Underline,
            (shape, _) => shape,
        }
    }

    /// Colour `i` of the terminal's table as shown now.
    fn shown_color(&self, i: usize) -> Rgb {
        if let Some(c) = self.term.colors()[i] {
            return c;
        }
        let c = match i {
            0..=255 => self.palette.indexed(i as u8),
            _ if i == NamedColor::Foreground as usize => self.palette.fg,
            _ if i == NamedColor::Background as usize => self.palette.bg,
            _ => self.palette.cursor,
        };
        Rgb {
            r: c.r(),
            g: c.g(),
            b: c.b(),
        }
    }

    /// Parse `bytes`. Returns replies the terminal must send back to the remote
    /// (device attributes, cursor reports, ...). Parser state persists between
    /// calls, so a UTF-8 sequence split across reads decodes correctly.
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<Vec<u8>> {
        let before = self.display_offset();
        self.parser.advance(&mut self.term, bytes);
        // A view scrolled back stays on its text: it moves up by each new line,
        // also when the history is full and drops its oldest ones.
        if before > 0 {
            self.unseen += self.display_offset().saturating_sub(before);
        }
        let mut p = self.listener.inner.lock();
        if let Some(t) = p.title.take() {
            self.title = t.map(|t| clean_title(&t));
        }
        if std::mem::take(&mut p.bell) {
            self.bell = true;
        }
        let replies = std::mem::take(&mut p.replies);
        drop(p);
        replies
            .into_iter()
            .map(|r| match r {
                Reply::Bytes(b) => b,
                Reply::Color(i, format) => format(self.shown_color(i)).into_bytes(),
            })
            .collect()
    }

    pub fn resize(&mut self, size: TermSize) {
        let size = size.clamped();
        if size == self.size {
            return;
        }
        self.size = size;
        self.listener.inner.lock().size = size;
        self.term.resize(Dims {
            cols: size.cols as usize,
            rows: size.rows as usize,
        });
    }

    pub fn size(&self) -> TermSize {
        self.size
    }

    pub fn title(&self) -> Option<String> {
        self.title.clone()
    }

    /// True once per bell received.
    pub fn take_bell(&mut self) -> bool {
        std::mem::take(&mut self.bell)
    }

    /// Text an application asked to copy (OSC 52), once.
    pub fn take_clipboard(&mut self) -> Option<String> {
        self.listener.inner.lock().clipboard.take()
    }

    pub fn mode(&self) -> TermModeFlags {
        let m = self.term.mode();
        TermModeFlags {
            app_cursor: m.contains(TermMode::APP_CURSOR),
            bracketed_paste: m.contains(TermMode::BRACKETED_PASTE),
            mouse_reporting: m.intersects(TermMode::MOUSE_MODE),
            alt_screen: m.contains(TermMode::ALT_SCREEN),
        }
    }

    pub fn scroll(&mut self, delta_lines: i32) {
        self.term.scroll_display(Scroll::Delta(delta_lines));
    }

    pub fn scroll_to_bottom(&mut self) {
        self.term.scroll_display(Scroll::Bottom);
    }

    pub fn display_offset(&self) -> usize {
        self.term.grid().display_offset()
    }

    /// Whether `line` continues on the next one (soft wrap).
    fn wraps(&self, line: i32) -> bool {
        let g = self.term.grid();
        g[Line(line)][g.last_column()]
            .flags
            .contains(Flags::WRAPLINE)
    }

    /// Scroll so that the previous (`older`) or next line holding a prompt is
    /// at the top of the view, or as close as the end of the buffer allows.
    /// False when there is none.
    pub fn jump_prompt(&mut self, older: bool) -> bool {
        if self.mode().alt_screen {
            return false;
        }
        let g = self.term.grid();
        let (first, last) = (g.topmost_line().0, g.bottommost_line().0);
        let offset = g.display_offset() as i32;
        let cursor = g.cursor.point;
        let mut line = cursor.line.0;
        while line > first && self.wraps(line - 1) {
            line -= 1;
        }
        let mut current = self.line_text(line);
        if line == cursor.line.0 {
            current = current.chars().take(cursor.column.0).collect();
        }

        let find = |accept: &dyn Fn(&str) -> bool| {
            let hit = |l: &i32| !(*l > first && self.wraps(l - 1)) && accept(&self.line_text(*l));
            if older {
                (first..-offset).rev().find(hit)
            } else {
                (-offset + 1..=last).find(hit)
            }
        };
        let target = PromptShape::of(&current)
            .and_then(|shape| find(&|t| shape.matches(t)))
            .or_else(|| find(&|t| split_prompt(t).is_some()));
        let Some(target) = target else {
            return false;
        };
        let delta = (-target).max(0) - offset;
        self.scroll(delta);
        delta != 0
    }

    pub fn term(&self) -> &Term<Listener> {
        &self.term
    }

    pub fn term_mut(&mut self) -> &mut Term<Listener> {
        &mut self.term
    }

    /// Text of one grid line, wide-char spacers removed, trailing spaces kept.
    pub fn line_text(&self, line: i32) -> String {
        let grid = self.term.grid();
        let row = &grid[Line(line)];
        let mut s = String::with_capacity(grid.columns());
        for col in 0..grid.columns() {
            let cell = &row[Column(col)];
            if cell
                .flags
                .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
            {
                continue;
            }
            s.push(cell.c);
            if let Some(zw) = cell.zerowidth() {
                s.extend(zw);
            }
        }
        s
    }

    fn joined(&self, from: i32, to: i32) -> String {
        let mut out: Vec<String> = (from..=to)
            .map(|l| self.line_text(l).trim_end().to_string())
            .collect();
        while out.last().is_some_and(|l| l.is_empty()) {
            out.pop();
        }
        let mut s = out.join("\n");
        s.push('\n');
        s
    }

    /// Visible screen (ignores scroll position), trailing whitespace trimmed.
    pub fn screen_text(&self) -> String {
        self.joined(0, self.term.grid().screen_lines() as i32 - 1)
    }

    /// Whole buffer (scrollback + screen), each line right-trimmed, joined with
    /// `\n`, ending with exactly one newline (baseline `getBuffer`).
    pub fn lines_text(&self) -> String {
        let g = self.term.grid();
        self.joined(g.topmost_line().0, g.bottommost_line().0)
    }

    /// The last `n` lines of [`TermModel::lines_text`], without copying
    /// the whole buffer.
    pub fn last_lines(&self, n: usize) -> String {
        let g = self.term.grid();
        let top = g.topmost_line().0;
        let mut last = g.bottommost_line().0;
        while last > top && self.line_text(last).trim_end().is_empty() {
            last -= 1;
        }
        let from = (last - n.max(1) as i32 + 1).max(top);
        self.joined(from, last)
    }

    /// All occurrences of `needle` in the buffer, oldest first.
    pub fn find(&self, needle: &str, case_sensitive: bool) -> Vec<Match> {
        if needle.is_empty() {
            return Vec::new();
        }
        let fold = |s: &str| {
            if case_sensitive {
                s.to_string()
            } else {
                s.to_lowercase()
            }
        };
        let needle = fold(needle);
        let g = self.term.grid();
        let mut out = Vec::new();
        for line in g.topmost_line().0..=g.bottommost_line().0 {
            let chars: Vec<char> = fold(&self.line_text(line)).chars().collect();
            let hay: String = chars.iter().collect();
            let mut start = 0;
            while let Some(pos) = hay[start..].find(&needle) {
                let byte = start + pos;
                let col_start = hay[..byte].chars().count();
                let col_end = col_start + needle.chars().count();
                out.push(Match {
                    line,
                    col_start,
                    col_end,
                });
                start = byte + needle.len().max(1);
            }
        }
        out
    }
}

/// A window title as the remote host sent it, made safe to lay out in a tab:
/// no controls or text-direction marks, and a length a person would read.
fn clean_title(t: &str) -> String {
    const LONGEST: usize = 256;
    t.chars()
        .filter(|c| {
            !c.is_control()
                && !matches!(c, '\u{61c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}')
        })
        .take(LONGEST)
        .collect()
}

/// A link found by [`link_at`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    pub url: String,
    /// The cells it covers, one span per row, in grid coordinates.
    pub spans: Vec<Match>,
    /// The program named the target (OSC 8), so the text on screen says
    /// nothing about where it goes.
    pub declared: bool,
}

/// The only schemes ever opened: a program must not be able to make the app
/// open local files or custom handlers.
const LINK_SCHEMES: [&str; 7] = [
    "http://",
    "https://",
    "ftp://",
    "ssh://",
    "sftp://",
    "telnet://",
    "mailto:",
];

fn link_scheme(s: &str) -> Option<&'static str> {
    LINK_SCHEMES.into_iter().find(|p| {
        s.get(..p.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(p))
    })
}

/// Longest link followed or opened, in bytes.
const MAX_URL: usize = 2048;

/// Whether `url` may be handed to the system. It comes from the remote host,
/// and ends up on a handler's command line: nothing that could end an
/// argument there (spaces, quotes, controls) or show as something else.
fn openable(url: &str) -> bool {
    let Some(scheme) = link_scheme(url) else {
        return false;
    };
    let rest = &url[scheme.len()..];
    if rest.is_empty() || url.len() > MAX_URL || !url.chars().all(is_url_char) {
        return false;
    }
    if !scheme.ends_with("//") {
        return true;
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = authority.rsplit('@').next().unwrap_or_default();
    // ssh and telnet clients read a leading dash as an option, and their
    // handlers may decode `%2D` first. A web host never needs either.
    !host.is_empty()
        && !host.contains('%')
        && !host.starts_with('-')
        && !authority.starts_with('-')
        && (scheme.starts_with("http") || !authority.contains('%'))
}

fn is_url_char(c: char) -> bool {
    if c.is_ascii() {
        c.is_ascii_alphanumeric() || "-._~:/?#[]@!$&()*+,;=%".contains(c)
    } else {
        c.is_alphanumeric()
    }
}

/// Drop the punctuation of the sentence around a URL.
fn trim_url(mut s: &str) -> &str {
    // Closing brackets that nothing opened.
    let extra = |open: char, close: char| {
        s.chars().fold(0i32, |n, c| {
            n + i32::from(c == close) - i32::from(c == open)
        })
    };
    let (mut round, mut square) = (extra('(', ')'), extra('[', ']'));
    while let Some(c) = s.chars().next_back() {
        match c {
            '.' | ',' | ';' | ':' | '!' | '?' | '*' => {}
            ')' if round > 0 => round -= 1,
            ']' if square > 0 => square -= 1,
            _ => break,
        }
        s = &s[..s.len() - c.len_utf8()];
    }
    s
}

/// The URL covering char `at` of `token`, as a char range and its text.
fn url_in(token: &str, at: usize) -> Option<(usize, usize, &str)> {
    // The host can fill the screen with one word; what is not a link anyway
    // must not cost a scan per frame.
    if token.len() > 2 * MAX_URL {
        return None;
    }
    let mut before = None;
    for (i, (byte, c)) in token.char_indices().enumerate() {
        if i > at {
            break;
        }
        let inside_word = before.is_some_and(|b: char| b.is_alphanumeric() || b == '+');
        before = Some(c);
        if inside_word || link_scheme(&token[byte..]).is_none() {
            continue;
        }
        let url = trim_url(&token[byte..]);
        let end = i + url.chars().count();
        if at < end && openable(url) {
            return Some((i, end, url));
        }
    }
    None
}

const SPACER: Flags = Flags::WIDE_CHAR_SPACER.union(Flags::LEADING_WIDE_CHAR_SPACER);

fn cell_width(flags: Flags) -> usize {
    1 + flags.contains(Flags::WIDE_CHAR) as usize
}

fn add_span(spans: &mut Vec<Match>, line: i32, col: usize, width: usize) {
    match spans.last_mut() {
        Some(s) if s.line == line && col <= s.col_end => s.col_end = s.col_end.max(col + width),
        _ => spans.push(Match {
            line,
            col_start: col,
            col_end: col + width,
        }),
    }
}

/// The link shown at column `col` of row `row` of the view.
pub fn link_at(model: &TermModel, col: usize, row: usize) -> Option<Link> {
    let g = model.term.grid();
    if col >= g.columns() || row >= g.screen_lines() {
        return None;
    }
    let line = row as i32 - g.display_offset() as i32;
    let cells = &g[Line(line)];
    let after_wide = cells[Column(col)].flags.contains(Flags::WIDE_CHAR_SPACER);
    let col = col - (after_wide && col > 0) as usize;
    match cells[Column(col)].hyperlink() {
        Some(h) => declared_link(model, &h),
        None => plain_link(model, line, col),
    }
}

/// An OSC 8 link: every visible cell carrying the same one.
fn declared_link(
    model: &TermModel,
    link: &alacritty_terminal::term::cell::Hyperlink,
) -> Option<Link> {
    if !openable(link.uri()) {
        return None;
    }
    let g = model.term.grid();
    let top = -(g.display_offset() as i32);
    let mut spans = Vec::new();
    for line in top..top + g.screen_lines() as i32 {
        let cells = &g[Line(line)];
        for col in 0..g.columns() {
            let cell = &cells[Column(col)];
            if cell.hyperlink().as_ref() != Some(link) {
                continue;
            }
            add_span(&mut spans, line, col, cell_width(cell.flags));
        }
    }
    Some(Link {
        url: link.uri().to_string(),
        spans,
        declared: true,
    })
}

/// A URL written as text, followed across soft-wrapped rows.
fn plain_link(model: &TermModel, line: i32, col: usize) -> Option<Link> {
    let g = model.term.grid();
    let (mut from, mut to) = (line, line);
    while from > g.topmost_line().0 && line - from < MAX_LINK_ROWS && model.wraps(from - 1) {
        from -= 1;
    }
    while to < g.bottommost_line().0 && to - line < MAX_LINK_ROWS && model.wraps(to) {
        to += 1;
    }

    // The unbroken text around the pointer, and the cell of each char.
    let mut token = String::new();
    let mut cells: Vec<(i32, usize, usize)> = Vec::new();
    let mut at = None;
    'rows: for l in from..=to {
        let row = &g[Line(l)];
        for c in 0..g.columns() {
            let cell = &row[Column(c)];
            if cell.flags.intersects(SPACER) {
                continue;
            }
            // A combining mark changes what is read, so it ends the URL.
            if is_url_char(cell.c) && cell.zerowidth().is_none() {
                if (l, c) == (line, col) {
                    at = Some(cells.len());
                }
                token.push(cell.c);
                cells.push((l, c, cell_width(cell.flags)));
            } else if at.is_some() {
                break 'rows;
            } else if (l, c) == (line, col) {
                return None;
            } else {
                token.clear();
                cells.clear();
            }
        }
    }
    let (start, end, url) = url_in(&token, at?)?;
    let mut spans = Vec::new();
    for &(l, c, width) in &cells[start..end] {
        add_span(&mut spans, l, c, width);
    }
    Some(Link {
        url: url.to_string(),
        spans,
        declared: false,
    })
}

/// A device or machine name: `core-sw-01`, `edge(config-if)`, `bash-5.2`.
fn is_host(s: &str) -> bool {
    let name = match s.strip_suffix(')').and_then(|s| s.split_once('(')) {
        Some((name, mode)) if !mode.is_empty() && !mode.contains([' ', '(', ')']) => name,
        Some(_) => return false,
        None => s,
    };
    // IOS XR puts the route processor first: `RP/0/RSP0/CPU0:edge`.
    let name = match name.strip_prefix("RP/").and_then(|s| s.split_once(':')) {
        Some((_, name)) => name,
        None => name,
    };
    let alnum = |c: char| c.is_ascii_alphanumeric();
    let digit = name.contains(|c: char| c.is_ascii_digit());
    // Two letters alone are more often a word (`C#`, `US$`) than a name.
    (name.len() >= 3 || (name.len() == 2 && digit))
        && name.len() <= 64
        && name.starts_with(alnum)
        && name.ends_with(alnum)
        && name.contains(|c: char| c.is_ascii_alphabetic())
        && name.chars().all(|c| alnum(c) || "._-".contains(c))
}

/// The leading `user@host` of a prompt, after a `(venv)` and a `[`.
fn user_host(head: &str) -> Option<&str> {
    let head = match head.strip_prefix('(').and_then(|h| h.split_once(") ")) {
        Some((_, rest)) => rest,
        None => head,
    };
    let head = head.strip_prefix('[').unwrap_or(head);
    let token = head.split([' ', ':', ']']).next()?;
    let (user, host) = token.split_once('@')?;
    let word =
        |s: &str| !s.is_empty() && s.chars().all(|c| c.is_alphanumeric() || "._-".contains(c));
    (word(user) && word(host)).then_some(token)
}

/// `C:\Users\me` or `PS C:\Users\me`.
fn is_windows_path(head: &str) -> bool {
    let b = head.strip_prefix("PS ").unwrap_or(head).as_bytes();
    b.len() >= 3 && b[0].is_ascii_alphabetic() && &b[1..3] == b":\\"
}

/// Whether `head` followed by `term` is how a well-known prompt starts.
/// `spaced`: nothing, or a space, follows.
fn is_prompt(head: &str, term: char, spaced: bool) -> bool {
    // `Downloading 45%`
    if term == '%' && head.ends_with(|c: char| c.is_ascii_digit()) {
        return false;
    }
    // Devices echo the command right after the prompt: `core-sw-01#show run`.
    if matches!(term, '#' | '>') && is_host(head) {
        return true;
    }
    if term == '>' {
        // `<HUAWEI>display`, but not `<div>`.
        let huawei = head.strip_prefix('<').is_some_and(|h| {
            h.len() > 2
                && is_host(h)
                && h.contains(|c: char| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '-')
        });
        if huawei || is_windows_path(head) {
            return true;
        }
    }
    if !spaced {
        return false;
    }
    let path = head.trim_end();
    is_host(head)
        || user_host(head).is_some()
        || ((path == "~" || path.starts_with("~/") || path.starts_with('/'))
            && !path.contains(' ')
            && !(term == '>' && path != head))
}

/// Split a line at the end of its prompt: what precedes the terminator, and
/// the terminator. The same ends of prompt as the MCP server's
/// `run_command`, plus the glyphs of popular shell themes.
fn split_prompt(line: &str) -> Option<(&str, char)> {
    line.char_indices().take(120).find_map(|(i, c)| {
        let head = &line[..i];
        let spaced = ends_word(&line[i + c.len_utf8()..]);
        let hit = match c {
            '➜' | 'λ' => spaced && head.is_empty(),
            '❯' => spaced,
            '$' | '%' | '#' | '>' => is_prompt(head, c, spaced),
            _ => false,
        };
        hit.then_some((head, c))
    })
}

fn ends_word(after: &str) -> bool {
    after.is_empty() || after.starts_with(' ')
}

/// What the prompts of the current session have in common.
struct PromptShape {
    key: String,
    term: char,
}

impl PromptShape {
    /// From the cursor's line, up to the cursor.
    fn of(current: &str) -> Option<PromptShape> {
        if let Some((head, term)) = split_prompt(current) {
            return Some(PromptShape {
                key: Self::key(head),
                term,
            });
        }
        // Any other prompt is only recognised while nothing is typed on it...
        let text = current.trim_end();
        if let Some(term) = text.chars().next_back()
            && "$%#>➜λ".contains(term)
        {
            let head = &text[..text.len() - term.len_utf8()];
            let percentage = term == '%' && head.ends_with(|c: char| c.is_ascii_digit());
            return (!percentage).then(|| PromptShape {
                key: Self::key(head),
                term,
            });
        }
        // ... except a bare `$ `.
        let mut chars = current.chars();
        let term = chars.next().filter(|c| "$%#>".contains(*c))?;
        (chars.next() == Some(' ')).then(|| PromptShape {
            key: String::new(),
            term,
        })
    }

    /// The part of a prompt that stays: no digits, paths or modes in brackets.
    fn key(head: &str) -> String {
        if is_windows_path(head) {
            return "\\".into();
        }
        let mut key = String::new();
        let mut depth = 0u32;
        let mut in_path = false;
        let mut last = ' ';
        for c in user_host(head).unwrap_or(head).chars() {
            match c {
                '(' => depth += 1,
                ')' => depth = depth.saturating_sub(1),
                _ if depth > 0 => {}
                ' ' => in_path = false,
                _ if in_path => {}
                '~' | '/' if last == ' ' || last == '[' || last == ':' => {
                    in_path = true;
                    key.push('/');
                }
                _ if c.is_ascii_digit() => {
                    if !last.is_ascii_digit() {
                        key.push('0');
                    }
                }
                _ => key.push(c),
            }
            last = c;
        }
        key
    }

    fn matches(&self, line: &str) -> bool {
        // Themes using this glyph show a path, a branch... before it.
        if self.term == '❯' {
            return split_prompt(line).is_some_and(|(_, term)| term == '❯');
        }
        let device = |c: char| matches!(c, '#' | '>');
        line.char_indices().take(120).any(|(i, c)| {
            (c == self.term || (device(c) && device(self.term)))
                && (ends_word(&line[i + c.len_utf8()..]) || (device(c) && !self.key.is_empty()))
                && Self::key(&line[..i]) == self.key
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model() -> TermModel {
        TermModel::new(TermSize::new(80, 24))
    }

    #[test]
    fn feed_plain_text() {
        let mut m = model();
        m.feed(b"hello\r\nworld");
        assert!(
            m.screen_text().starts_with("hello\nworld"),
            "{:?}",
            m.screen_text()
        );
    }

    #[test]
    fn utf8_split_across_feeds() {
        let mut m = model();
        m.feed(&[0xc3]);
        m.feed(&[0xa9]);
        let t = m.screen_text();
        assert!(t.contains('é'), "{t:?}");
        assert!(!t.contains('\u{fffd}'), "{t:?}");
    }

    #[test]
    fn scrollback_capped() {
        let mut m = model();
        let mut s = String::new();
        for i in 0..12_000 {
            s.push_str(&format!("line {i}\r\n"));
        }
        m.feed(s.as_bytes());
        let n = m.lines_text().lines().count();
        assert!(n <= 10_000 + 24, "{n} lines");
        assert!(m.lines_text().contains("line 11999"));
    }

    #[test]
    fn last_lines_matches_the_tail_of_lines_text() {
        let mut m = model();
        for i in 0..300 {
            m.feed(format!("row {i}\r\n").as_bytes());
        }
        m.feed(b"prompt$ ");
        let all = m.lines_text();
        let tail: Vec<&str> = all.lines().collect();
        let want = tail[tail.len() - 5..].join("\n");
        assert_eq!(m.last_lines(5).trim_end_matches('\n'), want);
        assert!(
            m.last_lines(100_000).contains("row 0"),
            "capped at the buffer"
        );
    }

    #[test]
    fn lines_text_trims_and_ends_with_one_newline() {
        let mut m = model();
        m.feed(b"a   \r\nb\r\n\r\n");
        assert_eq!(m.lines_text(), "a\nb\n");
    }

    #[test]
    fn da_reply() {
        let mut m = model();
        let replies = m.feed(b"\x1b[c");
        assert!(!replies.is_empty());
        assert!(replies[0].starts_with(b"\x1b[?"), "{:?}", replies[0]);
    }

    #[test]
    fn cursor_position_report() {
        let mut m = model();
        let replies = m.feed(b"ab\x1b[6n");
        assert_eq!(replies, vec![b"\x1b[1;3R".to_vec()]);
    }

    #[test]
    fn colour_queries_answer_with_the_colours_shown() {
        let mut m = model();
        let ask = |m: &mut TermModel, q: &str| {
            let r = m.feed(q.as_bytes()).concat();
            String::from_utf8(r).unwrap()
        };
        assert!(ask(&mut m, "\x1b]11;?\x07").contains("rgb:1313/1313/1616"));
        m.set_palette(palette::LIGHT);
        assert!(ask(&mut m, "\x1b]11;?\x07").contains("rgb:fbfb/fbfb/fafa"));
        assert!(ask(&mut m, "\x1b]10;?\x07").contains("rgb:2424/2626/2b2b"));
        assert!(ask(&mut m, "\x1b]12;?\x07").contains("rgb:2424/2626/2b2b"));
        assert!(ask(&mut m, "\x1b]4;1;?\x07").contains("rgb:c0c0/3535/2f2f"));
        // A colour the program set itself wins, and replies keep their order.
        let r = m.feed(b"\x1b]11;#102030\x07\x1b]11;?\x07\x1b[6n");
        assert_eq!(r.len(), 2);
        assert!(String::from_utf8_lossy(&r[0]).contains("rgb:1010/2020/3030"));
        assert_eq!(r[1], b"\x1b[1;1R");
    }

    #[test]
    fn cursor_shape_is_the_users_until_the_program_asks() {
        let mut m = model();
        assert_eq!(m.cursor_shape(), CursorShape::Block);
        // `cnorm` only touches blinking: the user's shape still applies.
        m.feed(b"\x1b[?12l\x1b[?25h");
        m.set_cursor_style(CursorStyle::Bar);
        assert_eq!(m.cursor_shape(), CursorShape::Beam);
        m.feed(b"\x1b[4 q");
        assert_eq!(m.cursor_shape(), CursorShape::Underline);
        m.set_cursor_style(CursorStyle::Underline);
        m.feed(b"\x1b[2 q");
        assert_eq!(m.cursor_shape(), CursorShape::Block);
        m.feed(b"\x1b[0 q");
        assert_eq!(m.cursor_shape(), CursorShape::Underline);
    }

    fn url(text: &str, col: usize) -> Option<String> {
        let mut m = model();
        m.feed(text.as_bytes());
        link_at(&m, col, 0).map(|l| l.url)
    }

    #[test]
    fn plain_links_lose_the_punctuation_around_them() {
        let is = |text: &str, col, want: &str| {
            assert_eq!(url(text, col).as_deref(), Some(want), "{text}");
        };
        is("see (https://a.io/x).,", 8, "https://a.io/x");
        is("https://a.io/b_(c)", 3, "https://a.io/b_(c)");
        is("(https://a.io/b_(c))", 3, "https://a.io/b_(c)");
        is("[HTTPS://A.io/x]: y", 3, "HTTPS://A.io/x");
        is("url=\"ssh://me@r1:22\"", 8, "ssh://me@r1:22");
        is("http://[::1]:80/", 3, "http://[::1]:80/");
        is("**https://a.io/x**", 5, "https://a.io/x");
        is("write to mailto:noc@a.io!", 12, "mailto:noc@a.io");
        assert_eq!(url("see (https://a.io/x).,", 19), None, "on the bracket");
        assert_eq!(url("see https://a.io", 1), None, "beside the link");
        assert_eq!(url("https:// nothing", 2), None);
    }

    #[test]
    fn only_known_schemes_are_links() {
        for text in [
            "file:///etc/passwd",
            "javascript:alert(1)",
            "xhttp://a.io",
            "git+ssh://a.io",
            "ssh://-oProxyCommand=x",
            "ssh://me@-oProxyCommand=x",
            "ssh://%2DoProxyCommand=x/",
            "ssh://%2Doa@h/",
        ] {
            assert_eq!(url(text, 0), None, "{text}");
            assert_eq!(url(text, 8), None, "{text}");
            let osc = format!("\x1b]8;;{text}\x1b\\https://a.io\x1b]8;;\x1b\\");
            assert_eq!(url(&osc, 3), None, "declared {text}");
        }
        assert!(!openable("https://a.io/\u{7}x"));
        assert!(!openable("https://a.io/\u{202e}x"));
        assert!(!openable("telnet://host -f file"));
        assert!(!openable("ssh://h/\" -oProxyCommand=x \""));
        assert!(openable("https://a.io/a%20b?c=%22"));
        assert!(openable("https://me%40x@a.io/"));
    }

    /// The host can fill the screen with one word made to be slow to read.
    #[test]
    fn hostile_text_is_read_once() {
        let mut m = TermModel::new(TermSize::new(200, 60));
        m.feed("http://".repeat(200).as_bytes());
        m.feed(")".repeat(8000).as_bytes());
        let start = std::time::Instant::now();
        for _ in 0..20 {
            link_at(&m, 5, 30);
        }
        assert!(start.elapsed().as_secs() < 2, "{:?}", start.elapsed());
        let long = format!("https://a.io/{}", "x".repeat(MAX_URL));
        assert!(!openable(&long));
        // As long as a link may be, with as many starts as it can hold.
        let word = format!("{}{}", "http://".repeat(300), ")".repeat(1900));
        assert!(url_in(&word, word.len() - 1).is_none());
    }

    #[test]
    fn titles_are_short_and_plain() {
        let mut m = model();
        m.feed(b"\x1b]0;web-01\xe2\x80\xae: ~\x07");
        assert_eq!(m.title().as_deref(), Some("web-01: ~"));
        m.feed(format!("\x1b]0;{}\x07", "x".repeat(100_000)).as_bytes());
        assert_eq!(m.title().map(|t| t.len()), Some(256));
    }

    #[test]
    fn links_follow_soft_wraps_only() {
        let mut m = TermModel::new(TermSize::new(20, 5));
        m.feed(b"go https://example.net/a/long/path/x end");
        for (col, row) in [(5, 0), (2, 1)] {
            let l = link_at(&m, col, row).unwrap();
            assert_eq!(l.url, "https://example.net/a/long/path/x");
            let spans: Vec<_> = l
                .spans
                .iter()
                .map(|s| (s.line, s.col_start, s.col_end))
                .collect();
            assert_eq!(spans, [(0, 3, 20), (1, 0, 16)]);
        }
        let mut m = TermModel::new(TermSize::new(20, 5));
        m.feed(b"https://a.io/x\r\nyz");
        assert_eq!(link_at(&m, 0, 0).unwrap().url, "https://a.io/x");
        assert_eq!(link_at(&m, 0, 1), None);
    }

    #[test]
    fn declared_links_say_so() {
        let mut m = model();
        m.feed(b"a \x1b]8;;https://a.io/doc\x1b\\the doc\x1b]8;;\x1b\\ b\r\n");
        m.feed(b"\x1b]8;;https://a.io\x1b\\https://a.io\x1b]8;;\x1b\\");
        let l = link_at(&m, 4, 0).unwrap();
        assert_eq!(l.url, "https://a.io/doc");
        assert_eq!((l.spans[0].col_start, l.spans[0].col_end), (2, 9));
        assert!(l.declared);
        assert_eq!(link_at(&m, 0, 0), None);
        // Even when the text is the target: other cells may be part of the link.
        assert!(link_at(&m, 4, 1).unwrap().declared);
        m.feed(b"\r\nhttps://a.io");
        assert!(!link_at(&m, 4, 2).unwrap().declared);
    }

    /// The first line of each view reached by jumping to older prompts.
    fn jumps(transcript: &str) -> Vec<String> {
        let mut m = TermModel::new(TermSize::new(60, 4));
        m.feed(transcript.replace('\n', "\r\n").as_bytes());
        let mut out = Vec::new();
        while m.jump_prompt(true) {
            let top = -(m.display_offset() as i32);
            out.push(m.line_text(top).trim_end().to_string());
        }
        out
    }

    #[test]
    fn prompt_jumps_in_shells() {
        assert_eq!(
            jumps(
                "wss@mac ~ % ls\na\nb\n100% done\nwss@mac facterm % git log\n\
                 # comment\nfoo > bar\nc\nd\ne\nwss@mac facterm % "
            ),
            ["wss@mac facterm % git log", "wss@mac ~ % ls"]
        );
        assert_eq!(
            jumps(
                "root@web1:~# cat x\n# a comment\nprice $ 5\nroot@web1:/etc# ls\n\
                 1\n2\n3\n4\nroot@web1:/etc# tail"
            ),
            ["root@web1:/etc# ls", "root@web1:~# cat x"]
        );
        assert_eq!(
            jumps("~/src main ❯ ls\n1\n2\n~ ❯ pwd\n1\n2\n3\n4\n~/src dev ❯ "),
            ["~ ❯ pwd", "~/src main ❯ ls"]
        );
    }

    #[test]
    fn prompt_jumps_on_devices() {
        let run = "core-sw-01#show run\nBuilding configuration...\n!\n\
                   interface Gi0/1\n description uplink > core\n!\n\
                   snmp-server community a#b RO\nbanner motd # hi #\nend\n\
                   core-sw-01#conf t\ncore-sw-01(config)#interface Gi0/2\n\
                   core-sw-01(config-if)#shutdown\n1\n2\n3\n4\n";
        let want = [
            "core-sw-01(config-if)#shutdown",
            "core-sw-01(config)#interface Gi0/2",
            "core-sw-01#conf t",
            "core-sw-01#show run",
        ];
        assert_eq!(jumps(&format!("{run}core-sw-01#")), want);
        assert_eq!(jumps(&format!("{run}core-sw-01#show ip")), want);
        // Nothing to learn from the cursor's line: the general rules.
        assert_eq!(jumps(&format!("{run}Loading")), want);
        assert_eq!(
            jumps(
                "noc@mx1> show version\nHostname: mx1\nModel: mx204\n\
                 noc@mx1> configure\n[edit]\nnoc@mx1# show\n1\n2\n3\n4\nnoc@mx1# "
            ),
            [
                "noc@mx1# show",
                "noc@mx1> configure",
                "noc@mx1> show version"
            ]
        );
    }

    #[test]
    fn prompt_jumps_come_back_down() {
        let mut m = TermModel::new(TermSize::new(40, 3));
        m.feed(b"R1#a\r\n1\r\n2\r\nR1#b\r\n1\r\n2\r\n3\r\nR1#");
        assert!(!m.jump_prompt(false), "already at the end");
        assert!(m.jump_prompt(true) && m.jump_prompt(true));
        assert!(!m.jump_prompt(true));
        assert_eq!(m.display_offset(), 5);
        assert!(m.jump_prompt(false));
        assert_eq!(m.display_offset(), 2);
        assert!(m.jump_prompt(false));
        assert_eq!(m.display_offset(), 0);
        assert!(!m.jump_prompt(false));
    }

    #[test]
    fn general_prompts() {
        for (line, head) in [
            ("core-sw-01#show run", "core-sw-01"),
            ("edge(config-if)#", "edge(config-if)"),
            ("user@mx> show", "user@mx"),
            ("<HUAWEI>display version", "<HUAWEI"),
            ("RP/0/RSP0/CPU0:edge#sh", "RP/0/RSP0/CPU0:edge"),
            ("[root@host ~]# ls", "[root@host ~]"),
            ("(venv) me@host:~/x$ ls", "(venv) me@host:~/x"),
            ("[admin@MikroTik] > /ip", "[admin@MikroTik] "),
            ("C:\\Users\\me>dir", "C:\\Users\\me"),
            ("PS C:\\Users\\me> dir", "PS C:\\Users\\me"),
            ("/ # ls", "/ "),
            ("➜  src git:(main) ls", ""),
        ] {
            assert_eq!(split_prompt(line).map(|p| p.0), Some(head), "{line}");
        }
        for line in [
            "!",
            "interface Gi0/1",
            " description uplink > core",
            "description uplink > core",
            "100% done",
            "Downloading 45%",
            "# a comment",
            "#include <stdio.h>",
            "<div>text</div>",
            "C# is a language",
            "https://a.io/x#frag",
            "foo->bar",
            "",
        ] {
            assert_eq!(split_prompt(line), None, "{line}");
        }
    }

    #[test]
    fn title_osc() {
        let mut m = model();
        m.feed(b"\x1b]0;router1\x07");
        assert_eq!(m.title(), Some("router1".to_string()));
    }

    #[test]
    fn resize_zero_is_safe() {
        let mut m = model();
        m.resize(TermSize::new(0, 0));
        assert!(m.size().cols >= 2 && m.size().rows >= 1);
        m.feed(b"still ok");
    }

    #[test]
    fn find_matches() {
        let mut m = model();
        m.feed(b"foo bar foo");
        assert_eq!(m.find("foo", true).len(), 2);
        assert_eq!(m.find("FOO", false).len(), 2);
        assert_eq!(m.find("FOO", true).len(), 0);
        assert!(m.find("", false).is_empty());
    }

    #[test]
    fn modes_follow_escape_sequences() {
        let mut m = model();
        assert!(!m.mode().app_cursor);
        m.feed(b"\x1b[?1h\x1b[?2004h\x1b[?1049h\x1b[?1000h");
        let md = m.mode();
        assert!(md.app_cursor && md.bracketed_paste && md.alt_screen && md.mouse_reporting);
    }

    #[test]
    fn bell_is_reported_once() {
        let mut m = model();
        m.feed(b"\x07");
        assert!(m.take_bell());
        assert!(!m.take_bell());
    }
}

#[cfg(test)]
mod bench {
    use super::*;

    /// `cargo test --release -p facterm-term -- --ignored --nocapture throughput`
    #[test]
    #[ignore]
    fn throughput() {
        let mut m = TermModel::new(TermSize::new(188, 53));
        let line = std::env::var("BENCH_LINE").unwrap_or_else(|_| "y".into());
        let chunk = format!("{line}\n").repeat(64 * 1024 / (line.len() + 1));
        let total = 50_000_000usize;
        let start = std::time::Instant::now();
        let mut fed = 0;
        while fed < total {
            m.feed(chunk.as_bytes());
            fed += chunk.len();
        }
        let secs = start.elapsed().as_secs_f64();
        eprintln!(
            "fed {} MB in {:.2}s = {:.1} MB/s",
            fed / 1_000_000,
            secs,
            fed as f64 / 1e6 / secs
        );
    }
}
