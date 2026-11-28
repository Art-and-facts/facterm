//! Readline-style line editor for the simulators (baseline §4.1). Pure: it
//! turns key bytes into terminal output and events; the interpreter runs
//! the lines.

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditorEvent {
    Output(Vec<u8>),
    /// A non-empty line was submitted; the editor is now busy until
    /// [`Editor::ready`]. Keys typed meanwhile are queued: call
    /// `feed(&[])` after `ready` to process them.
    Line(String),
    /// Ctrl+C. The editor has already printed `^C` and a fresh prompt.
    Interrupt,
    /// Ctrl+D on an empty line.
    Eof,
    /// Tab: the text up to the cursor. Answer with [`Editor::complete`],
    /// then call `feed(&[])` to process keys that came after the Tab.
    Complete(String),
}

/// Characters kept while a command runs.
const MAX_TYPE_AHEAD: usize = 64 * 1024;

pub struct Editor {
    prompt: String,
    buf: Vec<char>,
    pos: usize,
    busy: bool,
    history: Vec<String>,
    hist_idx: usize,
    /// `Some` while inside an escape sequence (bytes after ESC).
    esc: Option<String>,
    /// Incomplete UTF-8 sequence carried to the next feed.
    utf8: Vec<u8>,
    /// Keys received after a Tab, processed on the next `feed`.
    queued: std::collections::VecDeque<char>,
    paused: bool,
    out: Vec<u8>,
    events: Vec<EditorEvent>,
}

/// Visible width of `s` without SGR colour sequences.
pub fn visible(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' && chars.peek() == Some(&'[') {
            chars.next();
            for c in chars.by_ref() {
                if c.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// `\n` → `\r\n` (a `\r\n` already there is kept).
pub fn to_tty(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len() + 16);
    let mut prev = 0u8;
    for &b in s.as_bytes() {
        if b == b'\n' && prev != b'\r' {
            out.push(b'\r');
        }
        out.push(b);
        prev = b;
    }
    out
}

fn common_prefix(items: &[String]) -> String {
    let mut prefix: Vec<char> = items[0].chars().collect();
    for it in &items[1..] {
        let n = prefix
            .iter()
            .zip(it.chars())
            .take_while(|(a, b)| **a == *b)
            .count();
        prefix.truncate(n);
    }
    prefix.into_iter().collect()
}

impl Editor {
    pub fn new(prompt: impl Into<String>) -> Editor {
        Editor {
            prompt: prompt.into(),
            buf: Vec::new(),
            pos: 0,
            busy: false,
            history: Vec::new(),
            hist_idx: 0,
            esc: None,
            utf8: Vec::new(),
            queued: Default::default(),
            paused: false,
            out: Vec::new(),
            events: Vec::new(),
        }
    }

    pub fn set_prompt(&mut self, prompt: impl Into<String>) {
        self.prompt = prompt.into();
    }

    pub fn busy(&self) -> bool {
        self.busy
    }

    pub fn history(&self) -> &[String] {
        &self.history
    }

    /// The command finished: clear the line and return the prompt to print.
    pub fn ready(&mut self) -> Vec<u8> {
        self.busy = false;
        self.buf.clear();
        self.pos = 0;
        self.prompt.as_bytes().to_vec()
    }

    pub fn feed(&mut self, bytes: &[u8]) -> Vec<EditorEvent> {
        let mut data = std::mem::take(&mut self.utf8);
        data.extend_from_slice(bytes);
        let (text, rest) = match std::str::from_utf8(&data) {
            Ok(s) => (s.to_string(), Vec::new()),
            Err(e) if e.error_len().is_none() => {
                let n = e.valid_up_to();
                (
                    String::from_utf8_lossy(&data[..n]).into_owned(),
                    data[n..].to_vec(),
                )
            }
            Err(_) => (String::from_utf8_lossy(&data).into_owned(), Vec::new()),
        };
        self.utf8 = rest;
        if self.busy {
            // A running command: keep type-ahead (bounded) for later; only
            // Ctrl+C acts now, and it also drops what was typed ahead.
            if text.contains('\x03') {
                self.queued.clear();
                self.esc = None;
                self.key('\x03');
            } else if self.queued.len() + text.len() <= MAX_TYPE_AHEAD {
                self.queued.extend(text.chars());
            }
            self.flush();
            return std::mem::take(&mut self.events);
        }
        self.queued.extend(text.chars());
        while let Some(ch) = self.queued.pop_front() {
            if let Some(esc) = &mut self.esc {
                esc.push(ch);
                let len = esc.chars().count();
                if len == 1 && ch != '[' && ch != 'O' {
                    self.esc = None; // Alt+key: ignored
                } else if len >= 2 && ('@'..='~').contains(&ch) {
                    let seq = esc.clone();
                    self.esc = None;
                    let seq = seq
                        .strip_prefix('O')
                        .map(|s| format!("[{s}"))
                        .unwrap_or(seq);
                    if !self.busy {
                        self.escape(&seq);
                    }
                } else if len > 16 {
                    self.esc = None; // runaway sequence
                }
            } else if ch == '\x1b' {
                self.esc = Some(String::new());
            } else {
                self.key(ch);
                // After Tab or Enter the rest waits: for `complete`, or for
                // `ready`; either way the caller then calls `feed(&[])`.
                if std::mem::take(&mut self.paused) || self.busy {
                    break;
                }
            }
        }
        self.flush();
        std::mem::take(&mut self.events)
    }

    fn flush(&mut self) {
        if !self.out.is_empty() {
            self.events
                .push(EditorEvent::Output(std::mem::take(&mut self.out)));
        }
    }

    fn emit(&mut self, e: EditorEvent) {
        self.flush();
        self.events.push(e);
    }

    fn line(&self) -> String {
        self.buf.iter().collect()
    }

    fn redraw(&mut self) {
        self.out.extend_from_slice(b"\r\x1b[2K");
        self.out.extend_from_slice(self.prompt.as_bytes());
        self.out.extend_from_slice(self.line().as_bytes());
        let back = self.buf.len() - self.pos;
        if back > 0 {
            self.out
                .extend_from_slice(format!("\x1b[{back}D").as_bytes());
        }
    }

    fn new_prompt(&mut self) {
        self.buf.clear();
        self.pos = 0;
        self.out.extend_from_slice(self.prompt.as_bytes());
    }

    fn submit(&mut self) {
        let line = self.line();
        self.out.extend_from_slice(b"\r\n");
        if !line.trim().is_empty() && self.history.last() != Some(&line) {
            self.history.push(line.clone());
        }
        self.hist_idx = self.history.len();
        if line.trim().is_empty() {
            self.new_prompt();
            return;
        }
        self.busy = true;
        self.emit(EditorEvent::Line(line));
    }

    fn key(&mut self, ch: char) {
        match ch {
            '\r' | '\n' => self.submit(),
            '\x7f' | '\x08' => {
                if self.pos > 0 {
                    self.pos -= 1;
                    self.buf.remove(self.pos);
                    self.redraw();
                }
            }
            '\x03' => {
                self.out.extend_from_slice(b"^C\r\n");
                self.busy = false;
                self.emit(EditorEvent::Interrupt);
                self.new_prompt();
            }
            '\x04' => {
                if self.buf.is_empty() {
                    self.emit(EditorEvent::Eof);
                }
            }
            '\x0c' => {
                self.out.extend_from_slice(b"\x1b[2J\x1b[3J\x1b[H");
                self.redraw();
            }
            '\x15' => {
                self.buf.drain(..self.pos);
                self.pos = 0;
                self.redraw();
            }
            '\x01' => {
                self.pos = 0;
                self.redraw();
            }
            '\x05' => {
                self.pos = self.buf.len();
                self.redraw();
            }
            '\x0b' => {
                self.buf.truncate(self.pos);
                self.redraw();
            }
            '\x17' => {
                let mut cut = self.pos;
                while cut > 0 && self.buf[cut - 1].is_whitespace() {
                    cut -= 1;
                }
                while cut > 0 && self.buf[cut - 1] != ' ' {
                    cut -= 1;
                }
                self.buf.drain(cut..self.pos);
                self.pos = cut;
                self.redraw();
            }
            '\t' => {
                let upto: String = self.buf[..self.pos].iter().collect();
                self.emit(EditorEvent::Complete(upto));
                self.paused = true;
            }
            c if c >= ' ' => {
                self.buf.insert(self.pos, c);
                self.pos += 1;
                if self.pos == self.buf.len() {
                    let mut b = [0u8; 4];
                    self.out.extend_from_slice(c.encode_utf8(&mut b).as_bytes());
                } else {
                    self.redraw();
                }
            }
            _ => {}
        }
    }

    fn escape(&mut self, seq: &str) {
        match seq {
            "[A" => self.hist(-1),
            "[B" => self.hist(1),
            "[C" if self.pos < self.buf.len() => {
                self.pos += 1;
                self.out.extend_from_slice(b"\x1b[C");
            }
            "[D" if self.pos > 0 => {
                self.pos -= 1;
                self.out.extend_from_slice(b"\x1b[D");
            }
            "[H" | "[1~" => {
                self.pos = 0;
                self.redraw();
            }
            "[F" | "[4~" => {
                self.pos = self.buf.len();
                self.redraw();
            }
            "[3~" if self.pos < self.buf.len() => {
                self.buf.remove(self.pos);
                self.redraw();
            }
            _ => {}
        }
    }

    fn hist(&mut self, dir: i32) {
        if self.history.is_empty() {
            return;
        }
        let i =
            (self.hist_idx as i64 + i64::from(dir)).clamp(0, self.history.len() as i64) as usize;
        self.hist_idx = i;
        self.buf = self
            .history
            .get(i)
            .map(|s| s.chars().collect())
            .unwrap_or_default();
        self.pos = self.buf.len();
        self.redraw();
    }

    /// Apply completion candidates for the word starting at char `start`
    /// (of the text sent in [`EditorEvent::Complete`]). Returns the output.
    pub fn complete(&mut self, start: usize, options: &[String]) -> Vec<u8> {
        let start = start.min(self.pos);
        if options.is_empty() {
            return Vec::new();
        }
        let replace = |ed: &mut Editor, add: &str| {
            let add: Vec<char> = add.chars().collect();
            ed.buf.splice(start..ed.pos, add.iter().copied());
            ed.pos = start + add.len();
            ed.redraw();
        };
        if options.len() == 1 {
            let mut add = options[0].clone();
            if !add.ends_with('/') {
                add.push(' ');
            }
            replace(self, &add);
        } else {
            let prefix = common_prefix(options);
            if prefix.chars().count() > self.pos - start {
                replace(self, &prefix);
            } else {
                self.out.extend_from_slice(b"\r\n");
                self.out.extend_from_slice(options.join("  ").as_bytes());
                self.out.extend_from_slice(b"\r\n");
                self.redraw();
            }
        }
        std::mem::take(&mut self.out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use EditorEvent::*;

    fn out(ev: &[EditorEvent]) -> String {
        ev.iter()
            .filter_map(|e| match e {
                Output(b) => Some(String::from_utf8_lossy(b).into_owned()),
                _ => None,
            })
            .collect()
    }

    fn lines(ev: &[EditorEvent]) -> Vec<String> {
        ev.iter()
            .filter_map(|e| match e {
                Line(l) => Some(l.clone()),
                _ => None,
            })
            .collect()
    }

    fn run(ed: &mut Editor, s: &str) -> Vec<String> {
        let l = lines(&ed.feed(s.as_bytes()));
        if ed.busy() {
            ed.ready();
        }
        l
    }

    #[test]
    fn typing_and_enter() {
        let mut ed = Editor::new("$ ");
        let ev = ed.feed(b"ls -l\r");
        assert_eq!(out(&ev), "ls -l\r\n");
        assert_eq!(lines(&ev), ["ls -l"]);
        assert!(ed.busy());
        assert_eq!(
            ed.feed(b"later"),
            vec![],
            "typing while busy is not echoed yet"
        );
        assert_eq!(ed.ready(), b"$ ");
        assert_eq!(out(&ed.feed(&[])), "later", "then it appears");
        ed.feed(b"\x15");
        let ev = ed.feed(b"   \r");
        assert!(lines(&ev).is_empty(), "blank line runs nothing");
        assert_eq!(out(&ev), "   \r\n$ ");
        assert_eq!(lines(&ed.feed("é\r".as_bytes())), ["é"]);
    }

    #[test]
    fn history_up_down_skips_duplicates() {
        let mut ed = Editor::new("$ ");
        run(&mut ed, "a\r");
        run(&mut ed, "b\r");
        run(&mut ed, "b\r");
        assert_eq!(ed.history(), ["a", "b"]);
        assert_eq!(run(&mut ed, "\x1b[A\r"), ["b"]);
        assert_eq!(
            run(&mut ed, "\x1b[A\x1b[A\x1b[A\r"),
            ["a"],
            "clamps at oldest"
        );
        assert_eq!(
            ed.history(),
            ["a", "b", "a"],
            "only consecutive duplicates are skipped"
        );
        assert_eq!(run(&mut ed, "\x1b[A\x1b[A\x1b[B\r"), ["a"]);
        let ev = ed.feed(b"\x1b[A\x1b[B");
        assert!(
            out(&ev).ends_with("\r\x1b[2K$ "),
            "past newest is an empty line"
        );
    }

    #[test]
    fn ctrl_keys() {
        let mut ed = Editor::new("$ ");
        assert_eq!(
            run(&mut ed, "hello world\x15x\r"),
            ["x"],
            "^U kills to start"
        );
        assert_eq!(run(&mut ed, "abc\x01X\r"), ["Xabc"], "^A home");
        assert_eq!(run(&mut ed, "abc\x01\x05X\r"), ["abcX"], "^E end");
        assert_eq!(
            run(&mut ed, "abcdef\x01\x1b[C\x1b[C\x0b\r"),
            ["ab"],
            "^K kills to end"
        );
        assert_eq!(run(&mut ed, "one two  \x17\r"), ["one "], "^W kills a word");
        assert_eq!(run(&mut ed, "ab\x7f\x08c\r"), ["c"], "backspace");
        let ev = ed.feed(b"ab\x0c");
        assert!(out(&ev).contains("\x1b[2J\x1b[3J\x1b[H\r\x1b[2K$ ab"));
        let ev = ed.feed(b"\x03");
        assert_eq!(
            ev,
            vec![
                Output(b"^C\r\n".to_vec()),
                Interrupt,
                Output(b"$ ".to_vec())
            ]
        );
        assert_eq!(
            ed.feed(b"x\x04"),
            vec![Output(b"x".to_vec())],
            "^D ignored on a non-empty line"
        );
        assert_eq!(ed.feed(b"\x15\x04").last(), Some(&Eof));
        // ^C works while busy.
        ed.feed(b"\x15sleep\r");
        assert!(ed.busy());
        assert!(ed.feed(b"\x03").contains(&Interrupt));
        assert!(!ed.busy());
    }

    #[test]
    fn arrows_home_end_delete() {
        let mut ed = Editor::new("$ ");
        let ev = ed.feed(b"abc\x1b[D\x1b[D");
        assert!(out(&ev).ends_with("\x1b[D\x1b[D"));
        assert_eq!(run(&mut ed, "X\r"), ["aXbc"]);
        assert_eq!(
            run(&mut ed, "abc\x1b[H\x1b[3~\r"),
            ["bc"],
            "Home then Delete"
        );
        assert_eq!(run(&mut ed, "abc\x1b[1~X\x1b[4~Y\r"), ["XabcY"]);
        assert_eq!(run(&mut ed, "abc\x1bOH\x1bOFZ\r"), ["abcZ"], "SS3 forms");
        assert_eq!(
            run(&mut ed, "ab\x1b[C\x1b[C\x1b[3~\r"),
            ["ab"],
            "no-ops at the end"
        );
        assert_eq!(run(&mut ed, "a\x1bxb\r"), ["ab"], "Alt+key dropped");
    }

    #[test]
    fn split_escape_sequences() {
        let mut ed = Editor::new("$ ");
        ed.feed(b"abc\x1b");
        ed.feed(b"[");
        ed.feed(b"D");
        assert_eq!(run(&mut ed, "X\r"), ["abXc"]);
        let e = "é".as_bytes();
        ed.feed(&e[..1]);
        assert_eq!(
            lines(&ed.feed(&[&e[1..], b"\r"].concat())),
            ["é"],
            "UTF-8 split across feeds"
        );
    }

    #[test]
    fn long_paste() {
        let mut ed = Editor::new("$ ");
        let mut paste = String::new();
        for i in 0..200 {
            paste.push_str(&format!("echo line {i} with some text\r"));
        }
        // Type-ahead is queued, like a real terminal: each line runs once
        // the previous one is done (`ready`, then `feed(&[])`).
        let mut got = lines(&ed.feed(paste.as_bytes()));
        while ed.busy() {
            ed.ready();
            got.extend(lines(&ed.feed(&[])));
        }
        assert_eq!(got.len(), 200);
        assert_eq!(got[199], "echo line 199 with some text");
        let big = "x".repeat(20_000);
        assert_eq!(lines(&ed.feed(format!("{big}\r").as_bytes())), [big]);
    }

    #[test]
    fn ctrl_c_while_busy_drops_type_ahead() {
        let mut ed = Editor::new("$ ");
        ed.feed(b"sleep\r");
        assert!(ed.busy());
        assert!(ed.feed(b"queued\r").is_empty(), "nothing echoed while busy");
        assert!(ed.feed(b"\x03").contains(&Interrupt));
        assert!(!ed.busy());
        assert!(lines(&ed.feed(&[])).is_empty(), "type-ahead flushed by ^C");
    }

    #[test]
    fn completion_single_multi_common_prefix() {
        let mut ed = Editor::new("$ ");
        let ev = ed.feed(b"cat /etc/ho\t");
        assert_eq!(ev.last(), Some(&Complete("cat /etc/ho".into())));
        // Single option: appended with a space (no space after a dir).
        let o = ed.complete(4, &["/etc/hosts".into()]);
        assert!(String::from_utf8_lossy(&o).ends_with("$ cat /etc/hosts "));
        assert_eq!(run(&mut ed, "\r"), ["cat /etc/hosts "]);
        ed.feed(b"cd /v\t");
        ed.complete(3, &["/var/".into()]);
        assert_eq!(run(&mut ed, "\r"), ["cd /var/"]);
        // Several with a longer common prefix: extend.
        ed.feed(b"sh\t");
        ed.complete(0, &["show".into(), "shutdown".into()]);
        assert_eq!(
            run(&mut ed, "\r"),
            ["sh"],
            "common prefix 'sh' adds nothing"
        );
        ed.feed(b"s\t");
        let o = ed.complete(0, &["show".into(), "shutdown".into()]);
        assert!(String::from_utf8_lossy(&o).ends_with("$ sh"));
        // Nothing to extend: list them.
        ed.feed(b"\t");
        let o = String::from_utf8_lossy(&ed.complete(0, &["show".into(), "shutdown".into()]))
            .into_owned();
        assert!(o.starts_with("\r\nshow  shutdown\r\n"), "{o:?}");
        assert!(ed.complete(0, &[]).is_empty());
    }

    #[test]
    fn tab_pauses_until_completed() {
        let mut ed = Editor::new("$ ");
        let ev = ed.feed(b"cat /etc/hostn\t\r");
        assert_eq!(ev.last(), Some(&Complete("cat /etc/hostn".into())));
        assert!(lines(&ev).is_empty(), "Enter waits for the completion");
        ed.complete(4, &["/etc/hostname".into()]);
        assert_eq!(lines(&ed.feed(&[])), ["cat /etc/hostname "]);
    }

    #[test]
    fn helpers() {
        assert_eq!(visible("\x1b[1;32muser\x1b[0m$ "), "user$ ");
        assert_eq!(to_tty("a\nb\r\nc"), b"a\r\nb\r\nc");
    }
}
