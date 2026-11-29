use facterm_core::logging::{LogWriter, file_name};
use std::io::Write;
use std::sync::{Arc, Mutex};

#[derive(Clone, Default)]
struct Buf(Arc<Mutex<Vec<u8>>>);
impl Write for Buf {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn text(feeds: &[&[u8]], ts: bool) -> String {
    let b = Buf::default();
    let mut w = LogWriter::with_clock(Box::new(b.clone()), ts, || 1_798_761_599); // 2026-12-31 23:59:59
    for f in feeds {
        w.feed(f).unwrap();
    }
    w.flush().unwrap();
    String::from_utf8(b.0.lock().unwrap().clone()).unwrap()
}

const NL: &str = if cfg!(windows) { "\r\n" } else { "\n" };

#[test]
fn strips_ansi_and_osc() {
    let t = text(
        &[b"\x1b[1;31mred\x1b[0m \x1b]0;title\x07ok\x1b(B\r\n"],
        false,
    );
    assert_eq!(t, format!("red ok{NL}"));
}

#[test]
fn crlf_and_bare_cr() {
    let t = text(&[b"a\r\nb\rc\nd\x08\x07\te\r\n"], false);
    assert_eq!(t, format!("a{NL}b{NL}c{NL}d\te{NL}"));
}

#[test]
fn timestamps_at_line_starts_only() {
    let t = text(&[b"one\r\n", b"tw", b"o\r\n"], true);
    assert_eq!(
        t,
        format!("[2026-12-31 23:59:59] one{NL}[2026-12-31 23:59:59] two{NL}")
    );
}

#[test]
fn split_escape_across_feeds() {
    let t = text(&[b"x\x1b[3", b"1my\x1b]0;ti", b"tle\x1b\\z\r\n"], false);
    assert_eq!(t, format!("xyz{NL}"));
}

#[test]
fn utf8_passes_through() {
    assert_eq!(
        text(&["café ✓\r\n".as_bytes()], false),
        format!("café ✓{NL}")
    );
}

#[test]
fn template_sanitises() {
    let n = file_name(
        "{session}_{host}_{date}_{time}.log",
        "core/rtr:1",
        "10.0.0.1",
        1_798_761_599,
    );
    assert_eq!(n, "core_rtr_1_10.0.0.1_2026-12-31_23-59-59.log");
    assert_eq!(file_name("", "s", "h", 0), "s_1970-01-01_00-00-00.log");
    assert!(!file_name("{session}", "a<b>|c?*\"", "", 0).contains(['<', '>', '|', '?', '*', '"']));
}

struct Failing;
impl Write for Failing {
    fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
        Err(std::io::Error::other("disk full"))
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Err(std::io::Error::other("disk full"))
    }
}

#[test]
fn failing_writer_reports_error() {
    let mut w = LogWriter::new(Box::new(Failing), false);
    let big = vec![b'x'; 100_000];
    let r = w.feed(&big).and_then(|_| w.flush());
    assert!(r.is_err());
}
