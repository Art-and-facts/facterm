//! Session logs: terminal output as plain text (escape sequences stripped),
//! optionally timestamped per line.

use std::io::{BufWriter, Write};

const NL: &[u8] = if cfg!(windows) { b"\r\n" } else { b"\n" };

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum St {
    Text,
    Esc,
    /// CSI parameters until a final byte 0x40–0x7E.
    Csi,
    /// OSC/DCS/APC/PM/SOS string until BEL or ESC \.
    Str,
    StrEsc,
    /// ESC + intermediate (e.g. `ESC ( B`): skip one more byte.
    EscInter,
    /// A CR not yet known to be part of CR LF.
    Cr,
}

pub struct LogWriter {
    out: BufWriter<Box<dyn Write + Send>>,
    timestamps: bool,
    clock: fn() -> i64,
    st: St,
    at_line_start: bool,
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// `YYYY-MM-DD`, `HH:MM:SS` (UTC) for unix seconds.
pub(crate) fn civil(secs: i64) -> (String, String) {
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    (
        format!("{y:04}-{m:02}-{d:02}"),
        format!("{:02}:{:02}:{:02}", rem / 3600, rem % 3600 / 60, rem % 60),
    )
}

impl LogWriter {
    pub fn new(w: Box<dyn Write + Send>, timestamps: bool) -> LogWriter {
        Self::with_clock(w, timestamps, now)
    }

    pub fn with_clock(w: Box<dyn Write + Send>, timestamps: bool, clock: fn() -> i64) -> LogWriter {
        LogWriter {
            out: BufWriter::with_capacity(64 * 1024, w),
            timestamps,
            clock,
            st: St::Text,
            at_line_start: true,
        }
    }

    fn text(&mut self, b: u8) -> std::io::Result<()> {
        if self.at_line_start && self.timestamps {
            let (d, t) = civil((self.clock)());
            write!(self.out, "[{d} {t}] ")?;
        }
        self.at_line_start = false;
        self.out.write_all(&[b])
    }

    fn newline(&mut self) -> std::io::Result<()> {
        if self.at_line_start && self.timestamps {
            let (d, t) = civil((self.clock)());
            write!(self.out, "[{d} {t}] ")?;
        }
        self.at_line_start = true;
        self.out.write_all(NL)
    }

    pub fn feed(&mut self, bytes: &[u8]) -> std::io::Result<()> {
        for &b in bytes {
            self.st = match self.st {
                St::Cr => {
                    self.newline()?;
                    if b == b'\n' {
                        St::Text
                    } else {
                        self.st = St::Text;
                        self.byte(b)?;
                        continue;
                    }
                }
                St::Text => {
                    self.byte(b)?;
                    continue;
                }
                St::Esc => match b {
                    b'[' => St::Csi,
                    b']' | b'P' | b'X' | b'^' | b'_' => St::Str,
                    0x20..=0x2F => St::EscInter,
                    _ => St::Text,
                },
                St::EscInter => St::Text,
                St::Csi => {
                    if (0x40..=0x7E).contains(&b) {
                        St::Text
                    } else {
                        St::Csi
                    }
                }
                St::Str => match b {
                    0x07 => St::Text,
                    0x1B => St::StrEsc,
                    _ => St::Str,
                },
                St::StrEsc => {
                    if b == b'\\' {
                        St::Text
                    } else {
                        St::Str
                    }
                }
            };
        }
        Ok(())
    }

    fn byte(&mut self, b: u8) -> std::io::Result<()> {
        match b {
            0x1B => self.st = St::Esc,
            b'\r' => self.st = St::Cr,
            b'\n' => self.newline()?,
            b'\t' => self.text(b)?,
            0x00..=0x1F | 0x7F => {}
            _ => self.text(b)?,
        }
        Ok(())
    }

    pub fn flush(&mut self) -> std::io::Result<()> {
        self.out.flush()
    }
}

/// A log file name from `template` (`{session}`, `{host}`, `{date}`, `{time}`),
/// with characters that are illegal in file names replaced by `_`.
pub fn file_name(template: &str, session: &str, host: &str, unix_secs: i64) -> String {
    let clean = |s: &str| -> String {
        s.chars()
            .map(|c| {
                if c.is_control()
                    || matches!(c, '/' | '\\' | ':' | '<' | '>' | '|' | '?' | '*' | '"')
                {
                    '_'
                } else {
                    c
                }
            })
            .collect()
    };
    let (d, t) = civil(unix_secs);
    let template = if template.trim().is_empty() {
        "{session}_{date}_{time}.log"
    } else {
        template
    };
    let name = template
        .replace("{session}", &clean(session))
        .replace("{host}", &clean(host))
        .replace("{date}", &d)
        .replace("{time}", &t.replace(':', "-"));
    clean(&name)
}
