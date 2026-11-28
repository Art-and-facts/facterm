//! Telnet protocol (RFC 854/855) as a pure state machine: bytes in from the
//! network become terminal data plus negotiation replies.

use facterm_core::profile::Newline;

pub const IAC: u8 = 255;
pub const DONT: u8 = 254;
pub const DO: u8 = 253;
pub const WONT: u8 = 252;
pub const WILL: u8 = 251;
pub const SB: u8 = 250;
pub const SE: u8 = 240;
pub const NOP: u8 = 241;
pub const BRK: u8 = 243;

pub const BINARY: u8 = 0;
pub const ECHO: u8 = 1;
pub const SGA: u8 = 3;
pub const TTYPE: u8 = 24;
pub const NAWS: u8 = 31;

const TTYPE_IS: u8 = 0;
const TTYPE_SEND: u8 = 1;
pub const TERMINAL_TYPE: &str = "XTERM-256COLOR";
/// Longest sub-negotiation kept; longer ones are cut (never grow unbounded).
const MAX_SB: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum St {
    Data,
    Iac,
    Cmd(u8),
    Sb,
    SbIac,
}

pub struct Telnet {
    st: St,
    sb: Vec<u8>,
    newline: Newline,
    /// Options the server has enabled on its side (WILL accepted).
    remote: [bool; 256],
    /// Options we have enabled on our side (DO accepted).
    local: [bool; 256],
    /// Options already refused once (no repeated replies).
    refused_remote: [bool; 256],
    refused_local: [bool; 256],
    size: Option<(u16, u16)>,
    /// The previous data byte was CR (a following NUL is dropped).
    after_cr: bool,
}

fn escape(out: &mut Vec<u8>, bytes: &[u8]) {
    for &b in bytes {
        out.push(b);
        if b == IAC {
            out.push(IAC);
        }
    }
}

impl Telnet {
    pub fn new(newline: Newline) -> Telnet {
        Telnet {
            st: St::Data,
            sb: Vec::new(),
            newline,
            remote: [false; 256],
            local: [false; 256],
            refused_remote: [false; 256],
            refused_local: [false; 256],
            size: None,
            after_cr: false,
        }
    }

    /// Whether the server echoes what we type.
    pub fn remote_echo(&self) -> bool {
        self.remote[ECHO as usize]
    }

    /// Split network bytes into terminal data and replies to send back.
    pub fn feed(&mut self, bytes: &[u8]) -> (Vec<u8>, Vec<u8>) {
        let mut data = Vec::with_capacity(bytes.len());
        let mut replies = Vec::new();
        for &b in bytes {
            match self.st {
                St::Data => {
                    if b == IAC {
                        self.st = St::Iac;
                    } else {
                        self.data_byte(b, &mut data);
                    }
                }
                St::Iac => match b {
                    IAC => {
                        self.data_byte(IAC, &mut data);
                        self.st = St::Data;
                    }
                    WILL | WONT | DO | DONT => self.st = St::Cmd(b),
                    SB => {
                        self.sb.clear();
                        self.st = St::Sb;
                    }
                    // NOP, GA, DM, AYT…: nothing to do.
                    _ => self.st = St::Data,
                },
                St::Cmd(cmd) => {
                    self.negotiate(cmd, b, &mut replies);
                    self.st = St::Data;
                }
                St::Sb => {
                    if b == IAC {
                        self.st = St::SbIac;
                    } else if self.sb.len() < MAX_SB {
                        self.sb.push(b);
                    }
                }
                St::SbIac => match b {
                    SE => {
                        self.subnegotiation(&mut replies);
                        self.st = St::Data;
                    }
                    IAC => {
                        if self.sb.len() < MAX_SB {
                            self.sb.push(IAC);
                        }
                        self.st = St::Sb;
                    }
                    _ => self.st = St::Sb,
                },
            }
        }
        (data, replies)
    }

    fn data_byte(&mut self, b: u8, data: &mut Vec<u8>) {
        // NVT: CR NUL means a bare CR (not in binary mode).
        if self.after_cr && b == 0 && !self.remote[BINARY as usize] {
            self.after_cr = false;
            return;
        }
        self.after_cr = b == b'\r';
        data.push(b);
    }

    fn negotiate(&mut self, cmd: u8, opt: u8, out: &mut Vec<u8>) {
        let o = opt as usize;
        match cmd {
            WILL => {
                if matches!(opt, ECHO | SGA | BINARY) {
                    if !self.remote[o] {
                        self.remote[o] = true;
                        out.extend_from_slice(&[IAC, DO, opt]);
                    }
                } else if !self.refused_remote[o] {
                    self.refused_remote[o] = true;
                    out.extend_from_slice(&[IAC, DONT, opt]);
                }
            }
            WONT if self.remote[o] => {
                self.remote[o] = false;
                out.extend_from_slice(&[IAC, DONT, opt]);
            }
            DO => {
                if matches!(opt, NAWS | TTYPE | BINARY | SGA) {
                    if !self.local[o] {
                        self.local[o] = true;
                        out.extend_from_slice(&[IAC, WILL, opt]);
                        if opt == NAWS
                            && let Some((c, r)) = self.size
                        {
                            out.extend(naws_bytes(c, r));
                        }
                    }
                } else if !self.refused_local[o] {
                    self.refused_local[o] = true;
                    out.extend_from_slice(&[IAC, WONT, opt]);
                }
            }
            DONT if self.local[o] => {
                self.local[o] = false;
                out.extend_from_slice(&[IAC, WONT, opt]);
            }
            _ => {}
        }
    }

    fn subnegotiation(&mut self, out: &mut Vec<u8>) {
        if self.sb.first() == Some(&TTYPE)
            && self.sb.get(1) == Some(&TTYPE_SEND)
            && self.local[TTYPE as usize]
        {
            out.extend_from_slice(&[IAC, SB, TTYPE, TTYPE_IS]);
            out.extend_from_slice(TERMINAL_TYPE.as_bytes());
            out.extend_from_slice(&[IAC, SE]);
        }
    }

    /// Record the window size; returns the NAWS update to send, if agreed.
    pub fn resize(&mut self, cols: u16, rows: u16) -> Vec<u8> {
        self.size = Some((cols, rows));
        if self.local[NAWS as usize] {
            naws_bytes(cols, rows)
        } else {
            Vec::new()
        }
    }

    /// What to show for typed bytes when the server does not echo them.
    pub fn local_echo(&self, bytes: &[u8]) -> Vec<u8> {
        if self.remote_echo() {
            return Vec::new();
        }
        let mut out = Vec::with_capacity(bytes.len());
        let mut i = 0;
        while i < bytes.len() {
            let b = bytes[i];
            i += 1;
            if b == 0x1b {
                // Skip a whole escape sequence (arrow keys etc.).
                match bytes.get(i) {
                    Some(b'[') => {
                        i += 1;
                        while i < bytes.len() && !(0x40..=0x7e).contains(&bytes[i]) {
                            i += 1;
                        }
                        i += 1;
                    }
                    Some(b'O') => i += 2,
                    Some(_) => i += 1,
                    None => {}
                }
                continue;
            }
            match b {
                b'\r' => out.extend_from_slice(b"\r\n"),
                0x7f | 0x08 => out.extend_from_slice(b"\x08 \x08"),
                b if b >= 0x20 || b == b'\t' => out.push(b),
                _ => {}
            }
        }
        out
    }

    /// Keyboard bytes for the wire: 0xFF doubled, Enter per the newline mode.
    pub fn encode_input(&self, bytes: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(bytes.len() + 2);
        for &b in bytes {
            match b {
                b'\r' => match self.newline {
                    Newline::CrLf => out.extend_from_slice(b"\r\n"),
                    Newline::CrNul => out.extend_from_slice(b"\r\0"),
                },
                IAC => out.extend_from_slice(&[IAC, IAC]),
                b => out.push(b),
            }
        }
        out
    }
}

/// `IAC SB NAWS w h IAC SE`, with any 0xFF size byte doubled.
pub fn naws_bytes(cols: u16, rows: u16) -> Vec<u8> {
    let mut v = vec![IAC, SB, NAWS];
    escape(&mut v, &cols.to_be_bytes());
    escape(&mut v, &rows.to_be_bytes());
    v.extend_from_slice(&[IAC, SE]);
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t() -> Telnet {
        Telnet::new(Newline::CrLf)
    }

    #[test]
    fn plain_data_passes() {
        assert_eq!(t().feed(b"hello\r\n"), (b"hello\r\n".to_vec(), vec![]));
    }

    #[test]
    fn iac_iac_is_ff() {
        assert_eq!(t().feed(&[1, IAC, IAC, 2]).0, vec![1, 0xFF, 2]);
    }

    #[test]
    fn cr_nul_becomes_cr() {
        assert_eq!(t().feed(b"a\r\0b").0, b"a\rb".to_vec());
    }

    #[test]
    fn split_sequences_byte_by_byte() {
        let stream = [
            b'x', IAC, WILL, ECHO, b'y', IAC, IAC, IAC, SB, TTYPE, TTYPE_SEND, IAC, SE, b'z',
        ];
        let mut a = t();
        a.feed(&[IAC, DO, TTYPE]);
        let mut whole = t();
        whole.feed(&[IAC, DO, TTYPE]);
        let (wd, wr) = whole.feed(&stream);
        let (mut d, mut r) = (Vec::new(), Vec::new());
        for b in stream {
            let (x, y) = a.feed(&[b]);
            d.extend(x);
            r.extend(y);
        }
        assert_eq!((d.clone(), r), (wd, wr));
        assert_eq!(d, vec![b'x', b'y', 0xFF, b'z']);
    }

    #[test]
    fn negotiation_replies() {
        let mut a = t();
        assert_eq!(a.feed(&[IAC, WILL, ECHO]).1, vec![IAC, DO, ECHO]);
        assert!(a.remote_echo());
        assert_eq!(a.feed(&[IAC, WILL, SGA]).1, vec![IAC, DO, SGA]);
        assert_eq!(a.feed(&[IAC, WILL, 99]).1, vec![IAC, DONT, 99]);
        assert_eq!(a.feed(&[IAC, DO, NAWS]).1, vec![IAC, WILL, NAWS]);
        assert_eq!(a.feed(&[IAC, DO, 42]).1, vec![IAC, WONT, 42]);
        assert_eq!(a.feed(&[IAC, DO, SGA]).1, vec![IAC, WILL, SGA]);
        assert_eq!(a.feed(&[IAC, WONT, ECHO]).1, vec![IAC, DONT, ECHO]);
        assert!(!a.remote_echo());
    }

    #[test]
    fn no_reply_loops() {
        let mut a = t();
        a.feed(&[IAC, WILL, ECHO]);
        assert!(a.feed(&[IAC, WILL, ECHO]).1.is_empty(), "already agreed");
        a.feed(&[IAC, DO, 42]);
        assert!(a.feed(&[IAC, DO, 42]).1.is_empty(), "refused once only");
        assert!(a.feed(&[IAC, WONT, SGA]).1.is_empty(), "never enabled");
        assert!(a.feed(&[IAC, DONT, NAWS]).1.is_empty(), "never enabled");
    }

    #[test]
    fn ttype_subneg() {
        let mut a = t();
        a.feed(&[IAC, DO, TTYPE]);
        let (_, r) = a.feed(&[IAC, SB, TTYPE, TTYPE_SEND, IAC, SE]);
        let mut want = vec![IAC, SB, TTYPE, TTYPE_IS];
        want.extend_from_slice(b"XTERM-256COLOR");
        want.extend_from_slice(&[IAC, SE]);
        assert_eq!(r, want);
    }

    #[test]
    fn naws_after_do_and_on_resize() {
        let mut a = t();
        assert!(a.resize(80, 24).is_empty(), "not agreed yet");
        let (_, r) = a.feed(&[IAC, DO, NAWS]);
        assert_eq!(r, [vec![IAC, WILL, NAWS], naws_bytes(80, 24)].concat());
        assert_eq!(a.resize(120, 40), naws_bytes(120, 40));
    }

    #[test]
    fn naws_bytes_escape_255() {
        assert_eq!(
            naws_bytes(255, 24),
            vec![IAC, SB, NAWS, 0, 255, 255, 0, 24, IAC, SE]
        );
    }

    #[test]
    fn input_ff_escaped_and_enter_crlf() {
        assert_eq!(
            t().encode_input(&[b'a', 0xFF, b'\r']),
            vec![b'a', 0xFF, 0xFF, b'\r', b'\n']
        );
    }

    #[test]
    fn local_echo_skips_escape_sequences() {
        let t = t();
        assert_eq!(t.local_echo(b"\x1b[Aab\x1bOBc\r"), b"abc\r\n".to_vec());
    }

    #[test]
    fn cr_nul_mode() {
        assert_eq!(
            Telnet::new(Newline::CrNul).encode_input(b"ls\r"),
            b"ls\r\0".to_vec()
        );
    }

    #[test]
    fn oversized_subnegotiation_is_bounded() {
        let mut a = t();
        let mut big = vec![IAC, SB, TTYPE];
        big.extend(std::iter::repeat_n(b'x', 100_000));
        big.extend_from_slice(&[IAC, SE, b'k']);
        assert_eq!(a.feed(&big).0, b"k".to_vec());
        assert!(a.sb.capacity() <= MAX_SB * 2);
    }
}
