//! Terminal state: an `alacritty_terminal::Term` plus the VT parser that feeds it.

use crate::keys::TermModeFlags;
use crate::palette;
use alacritty_terminal::event::{Event as TermEvent, EventListener, WindowSize};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::vte::ansi::{Processor, StdSyncHandler};
use facterm_core::transport::TermSize;
use parking_lot::Mutex;
use std::sync::Arc;

pub const SCROLLBACK: usize = 10_000;

/// Collects terminal events raised while parsing.
#[derive(Clone, Default)]
pub struct Listener {
    inner: Arc<Mutex<Pending>>,
}

#[derive(Default)]
struct Pending {
    replies: Vec<Vec<u8>>,
    title: Option<Option<String>>,
    bell: bool,
    clipboard: Option<String>,
    size: TermSize,
}

impl EventListener for Listener {
    fn send_event(&self, event: TermEvent) {
        let mut p = self.inner.lock();
        match event {
            TermEvent::PtyWrite(s) => p.replies.push(s.into_bytes()),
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
                p.replies.push(f(ws).into_bytes());
            }
            TermEvent::ColorRequest(i, f) => {
                let c = match i {
                    0..=255 => palette::indexed(i as u8),
                    256 => palette::FG,
                    257 => palette::BG,
                    _ => palette::CURSOR,
                };
                let rgb = alacritty_terminal::vte::ansi::Rgb {
                    r: c.r(),
                    g: c.g(),
                    b: c.b(),
                };
                p.replies.push(f(rgb).into_bytes());
            }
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
}

impl TermModel {
    pub fn new(size: TermSize) -> TermModel {
        let size = size.clamped();
        let listener = Listener::default();
        listener.inner.lock().size = size;
        let config = Config {
            scrolling_history: SCROLLBACK,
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
        }
    }

    /// Parse `bytes`. Returns replies the terminal must send back to the remote
    /// (device attributes, cursor reports, ...). Parser state persists between
    /// calls, so a UTF-8 sequence split across reads decodes correctly.
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<Vec<u8>> {
        self.parser.advance(&mut self.term, bytes);
        let mut p = self.listener.inner.lock();
        if let Some(t) = p.title.take() {
            self.title = t;
        }
        if std::mem::take(&mut p.bell) {
            self.bell = true;
        }
        std::mem::take(&mut p.replies)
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
