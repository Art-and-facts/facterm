//! Simulated Cisco IOS CLI (baseline §4.4). State lives in memory only.
//!
//! Every mode has a keyword table; the same tables drive abbreviation
//! matching, `% Ambiguous command`, the `^` marker, `?` help and Tab
//! completion.

use super::clock::{DAY_MS, civil, now_ms};
use super::{Interpreter, Job, Run, Tick, hash, sgr};
use std::time::Duration;

type Kw = (&'static str, &'static str);

const USER_EXEC: &[Kw] = &[
    ("enable", "Turn on privileged commands"),
    ("exit", "Exit from the EXEC"),
    ("login", "Log in as a particular user"),
    ("logout", "Exit from the EXEC"),
    ("ping", "Send echo messages"),
    ("show", "Show running system information"),
    ("terminal", "Set terminal line parameters"),
    ("traceroute", "Trace route to destination"),
];

const PRIV_EXEC: &[Kw] = &[
    ("clear", "Reset functions"),
    ("configure", "Enter configuration mode"),
    ("copy", "Copy from one file to another"),
    ("disable", "Turn off privileged commands"),
    ("enable", "Turn on privileged commands"),
    ("exit", "Exit from the EXEC"),
    ("login", "Log in as a particular user"),
    ("logout", "Exit from the EXEC"),
    ("ping", "Send echo messages"),
    ("show", "Show running system information"),
    ("terminal", "Set terminal line parameters"),
    ("traceroute", "Trace route to destination"),
    ("write", "Write running configuration to memory"),
];

const CONFIG: &[Kw] = &[
    ("do", "To run exec commands in config mode"),
    ("enable", "Modify enable password parameters"),
    ("end", "Exit from configure mode"),
    ("exit", "Exit from configure mode"),
    ("hostname", "Set system's network name"),
    ("interface", "Select an interface to configure"),
    ("ip", "Global IP configuration subcommands"),
    ("no", "Negate a command or set its defaults"),
    ("username", "Establish User Name Authentication"),
];

const CONFIG_IF: &[Kw] = &[
    ("description", "Interface specific description"),
    ("do", "To run exec commands in config mode"),
    ("duplex", "Configure duplex operation"),
    ("end", "Exit from configure mode"),
    ("exit", "Exit from interface configuration mode"),
    ("ip", "Interface Internet Protocol config commands"),
    ("no", "Negate a command or set its defaults"),
    ("shutdown", "Shutdown the selected interface"),
    ("speed", "Configure speed operation"),
    ("switchport", "Set switching mode characteristics"),
];

const NO_IF: &[Kw] = &[
    ("description", "Interface specific description"),
    ("duplex", "Configure duplex operation"),
    ("ip", "Interface Internet Protocol config commands"),
    ("shutdown", "Shutdown the selected interface"),
    ("speed", "Configure speed operation"),
    ("switchport", "Set switching mode characteristics"),
];

const SHOW_USER: &[Kw] = &[
    ("cdp", "CDP information"),
    ("clock", "Display the system clock"),
    ("interfaces", "Interface status and configuration"),
    ("ip", "IP information"),
    ("version", "System hardware and software status"),
    ("vlan", "VTP VLAN status"),
];

const SHOW_PRIV: &[Kw] = &[
    ("cdp", "CDP information"),
    ("clock", "Display the system clock"),
    ("interfaces", "Interface status and configuration"),
    ("ip", "IP information"),
    ("running-config", "Current operating configuration"),
    ("version", "System hardware and software status"),
    ("vlan", "VTP VLAN status"),
];

const SHOW_IP: &[Kw] = &[
    ("interface", "IP interface status and configuration"),
    ("route", "IP routing table"),
];
const BRIEF: &[Kw] = &[("brief", "Brief summary of IP status and configuration")];
const NEIGHBORS: &[Kw] = &[("neighbors", "CDP neighbor entries")];
const CLEAR_KW: &[Kw] = &[
    ("counters", "Clear counters on one or all interfaces"),
    ("screen", "Clear the terminal screen"),
];
const TERMINAL_KW: &[Kw] = &[("terminal", "Configure from the terminal")];
const WRITE_KW: &[Kw] = &[("memory", "Write to NV memory")];
const COPY_SRC: &[Kw] = &[("running-config", "Copy from current system configuration")];
const COPY_DST: &[Kw] = &[("startup-config", "Copy to startup configuration")];
const IP_IF: &[Kw] = &[("address", "Set the IP address of an interface")];
const HOST_ARG: &[Kw] = &[("WORD", "Destination address or hostname")];

/// Lab hosts the sims know by name (baseline §1.5).
const LAB_HOSTS: &[(&str, &str)] = &[
    ("web-01", "10.20.0.11"),
    ("db-01", "10.20.0.21"),
    ("core-sw-01", "10.20.0.2"),
    ("edge-rtr-01", "10.20.0.1"),
];

const CLEAR_SCREEN: &str = "\x1b[2J\x1b[3J\x1b[H";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    User,
    Priv,
    Config,
    ConfigIf,
}

#[derive(Debug, Clone)]
struct Iface {
    name: String,
    ip: Option<String>,
    mask: String,
    shut: bool,
    /// Something is plugged in; a no-shutdown port without a cable is down/down.
    cable: bool,
    desc: String,
}

#[derive(Debug, PartialEq)]
enum Fail {
    /// Char offset (in the line) of the first word that did not match.
    Invalid(usize),
    Ambiguous,
    Incomplete,
}

type Word = (usize, String);

fn split_words(line: &str) -> Vec<Word> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut start = 0;
    for (i, c) in line.chars().enumerate() {
        if c.is_whitespace() {
            if !cur.is_empty() {
                out.push((start, std::mem::take(&mut cur)));
            }
        } else {
            if cur.is_empty() {
                start = i;
            }
            cur.push(c);
        }
    }
    if !cur.is_empty() {
        out.push((start, cur));
    }
    out
}

/// Match `w` against `opts` by unique prefix (an exact match always wins).
fn pick(w: Option<&Word>, opts: &[Kw]) -> Result<&'static str, Fail> {
    let (off, word) = w.ok_or(Fail::Incomplete)?;
    let lw = word.to_lowercase();
    if let Some((k, _)) = opts.iter().find(|(k, _)| *k == lw) {
        return Ok(k);
    }
    let hits: Vec<&'static str> = opts
        .iter()
        .filter(|(k, _)| k.starts_with(&lw))
        .map(|(k, _)| *k)
        .collect();
    match hits.len() {
        0 => Err(Fail::Invalid(*off)),
        1 => Ok(hits[0]),
        _ => Err(Fail::Ambiguous),
    }
}

const FILTERS: &[Kw] = &[
    ("begin", "Begin with the line that matches"),
    ("exclude", "Exclude lines that match"),
    ("include", "Include lines that match"),
    ("section", "Filter a section of output"),
];

struct OutFilter {
    kind: &'static str,
    re: regex::Regex,
}

/// The filter after the `|` at byte `bar` of `line`.
fn parse_filter(line: &str, bar: usize) -> Result<OutFilter, Fail> {
    let base = line[..=bar].chars().count();
    let rest = &line[bar + 1..];
    let fw: Vec<Word> = split_words(rest)
        .into_iter()
        .map(|(o, w)| (o + base, w))
        .collect();
    let kind = pick(fw.first(), FILTERS)?;
    // The pattern is everything after the keyword, as typed.
    let kw_end = rest
        .trim_start()
        .find(char::is_whitespace)
        .map(|i| rest.len() - rest.trim_start().len() + i);
    let pattern = kw_end.map(|i| rest[i..].trim()).unwrap_or("");
    if pattern.is_empty() {
        return Err(Fail::Incomplete);
    }
    let re = regex::Regex::new(pattern)
        .unwrap_or_else(|_| regex::Regex::new(&regex::escape(pattern)).expect("escaped"));
    Ok(OutFilter { kind, re })
}

impl OutFilter {
    fn apply(&self, out: &str) -> String {
        let mut kept: Vec<&str> = Vec::new();
        let mut begun = false;
        let mut in_section = false;
        for l in out.lines() {
            let hit = self.re.is_match(l);
            let keep = match self.kind {
                "include" => hit,
                "exclude" => !hit,
                "begin" => {
                    begun |= hit;
                    begun
                }
                _ => {
                    // section: a matching line and the indented lines under it.
                    if !l.starts_with(' ') {
                        in_section = hit;
                    }
                    in_section || hit
                }
            };
            if keep {
                kept.push(l);
            }
        }
        let mut s = kept.join("\n");
        if !s.is_empty() {
            s.push('\n');
        }
        s
    }
}

/// Nothing may follow at `i`.
fn end(w: &[Word], i: usize) -> Result<(), Fail> {
    match w.get(i) {
        Some((off, _)) => Err(Fail::Invalid(*off)),
        None => Ok(()),
    }
}

fn is_ipv4(s: &str) -> bool {
    let parts: Vec<&str> = s.split('.').collect();
    parts.len() == 4 && parts.iter().all(|p| p.parse::<u8>().is_ok())
}

fn prefix_len(mask: &str) -> u32 {
    mask.split('.')
        .filter_map(|p| p.parse::<u8>().ok())
        .map(u8::count_ones)
        .sum()
}

fn text(s: impl Into<String>) -> Result<Run, Fail> {
    let mut output = s.into();
    if !output.is_empty() && !output.ends_with('\n') {
        output.push('\n');
    }
    Ok(Run {
        output,
        job: None,
        exit: false,
    })
}

pub struct CiscoCli {
    mode: Mode,
    host: String,
    is_switch: bool,
    mgmt_ip: String,
    ifaces: Vec<Iface>,
    current: Option<usize>,
    boot_ms: i64,
    cleared_ms: Option<i64>,
    clock: fn() -> i64,
}

impl CiscoCli {
    pub fn new(name: &str, address: &str) -> CiscoCli {
        Self::with_clock(name, address, now_ms)
    }

    pub fn with_clock(name: &str, address: &str, clock: fn() -> i64) -> CiscoCli {
        let host = if name.trim().is_empty() {
            "Router".to_string()
        } else {
            name.split_whitespace().collect::<Vec<_>>().join("-")
        };
        let is_switch = host.to_lowercase().contains("sw");
        let ip = if is_ipv4(address) {
            address.to_string()
        } else {
            "10.20.0.2".to_string()
        };
        let i =
            |name: &str, addr: Option<&str>, desc: &str, cable: bool, shut: bool, mask: &str| {
                Iface {
                    name: name.into(),
                    ip: addr.map(String::from),
                    mask: mask.into(),
                    shut,
                    cable,
                    desc: desc.into(),
                }
            };
        let m24 = "255.255.255.0";
        let ifaces = if is_switch {
            vec![
                i("GigabitEthernet1/0/1", None, "to web-01", true, false, m24),
                i("GigabitEthernet1/0/2", None, "to db-01", true, false, m24),
                i("GigabitEthernet1/0/3", None, "", false, false, m24),
                i("GigabitEthernet1/0/4", None, "spare", true, true, m24),
                i(
                    "GigabitEthernet1/0/24",
                    None,
                    "uplink to edge-rtr-01",
                    true,
                    false,
                    m24,
                ),
                i("Vlan1", Some(&ip), "", true, false, m24),
            ]
        } else {
            vec![
                i("GigabitEthernet0/0", Some(&ip), "LAN", true, false, m24),
                i(
                    "GigabitEthernet0/1",
                    Some("203.0.113.2"),
                    "WAN uplink",
                    true,
                    false,
                    "255.255.255.252",
                ),
                i("GigabitEthernet0/2", None, "", false, true, m24),
                i(
                    "Loopback0",
                    Some("10.255.0.1"),
                    "router-id",
                    true,
                    false,
                    "255.255.255.255",
                ),
            ]
        };
        let h = i64::from(hash(&host));
        CiscoCli {
            mode: Mode::User,
            boot_ms: clock() - (3 + h % 40) * DAY_MS - (h % 50_000) * 1000,
            host,
            is_switch,
            mgmt_ip: ip,
            ifaces,
            current: None,
            cleared_ms: None,
            clock,
        }
    }

    fn privileged(&self) -> bool {
        self.mode != Mode::User
    }

    fn exec_words(&self) -> &'static [Kw] {
        if self.privileged() {
            PRIV_EXEC
        } else {
            USER_EXEC
        }
    }

    fn mode_words(&self) -> &'static [Kw] {
        match self.mode {
            Mode::User | Mode::Priv => self.exec_words(),
            Mode::Config => CONFIG,
            Mode::ConfigIf => CONFIG_IF,
        }
    }

    fn show_words(&self) -> &'static [Kw] {
        if self.privileged() {
            SHOW_PRIV
        } else {
            SHOW_USER
        }
    }

    /// Keywords allowed after the already-resolved words `prev` (for help
    /// and completion). `Some(&[])` means the command is complete.
    fn options_after(&self, prev: &[&str]) -> Option<&'static [Kw]> {
        let exec = |p: &[&str]| -> Option<&'static [Kw]> {
            Some(match p {
                [] => self.exec_words(),
                ["show"] => self.show_words(),
                ["show", "ip"] => SHOW_IP,
                ["show", "ip", "interface"] => BRIEF,
                ["show", "cdp"] => NEIGHBORS,
                ["show", "vlan"] => BRIEF,
                ["clear"] => CLEAR_KW,
                ["configure"] => TERMINAL_KW,
                ["write"] => WRITE_KW,
                ["copy"] => COPY_SRC,
                ["copy", "running-config"] => COPY_DST,
                ["ping"] | ["traceroute"] => HOST_ARG,
                _ => &[],
            })
        };
        match self.mode {
            Mode::User | Mode::Priv => exec(prev),
            Mode::Config | Mode::ConfigIf => match prev {
                [] => Some(self.mode_words()),
                ["do"] => Some(PRIV_EXEC),
                ["do", rest @ ..] => exec(rest),
                ["no"] if self.mode == Mode::ConfigIf => Some(NO_IF),
                ["ip"] | ["no", "ip"] if self.mode == Mode::ConfigIf => Some(IP_IF),
                _ => Some(&[]),
            },
        }
    }

    /// Resolve the leading words for help/completion; `None` if one fails.
    fn resolve_prefix(&self, words: &[Word]) -> Option<Vec<&'static str>> {
        let mut out: Vec<&'static str> = Vec::new();
        for w in words {
            let opts = self.options_after(&out)?;
            if opts == HOST_ARG {
                out.push("WORD");
                continue;
            }
            out.push(pick(Some(w), opts).ok()?);
        }
        Some(out)
    }

    fn help(&self, line: &str) -> String {
        let body = line.trim_end().trim_end_matches('?');
        let mut words = split_words(body);
        let partial = if body.ends_with(char::is_whitespace) || body.is_empty() {
            String::new()
        } else {
            words
                .pop()
                .map(|(_, w)| w.to_lowercase())
                .unwrap_or_default()
        };
        let Some(prev) = self.resolve_prefix(&words) else {
            return "% Unrecognized command\n".into();
        };
        let opts = self.options_after(&prev).unwrap_or(&[]);
        if opts.is_empty() {
            return "  <cr>\n".into();
        }
        let hits: Vec<&Kw> = opts
            .iter()
            .filter(|(k, _)| partial.is_empty() || k.starts_with(&partial))
            .collect();
        if hits.is_empty() {
            return "% Unrecognized command\n".into();
        }
        let width = hits.iter().map(|(k, _)| k.len()).max().unwrap_or(0) + 2;
        hits.iter()
            .map(|(k, h)| format!("  {k:<width$}{h}\n"))
            .collect()
    }

    fn fail_text(&self, f: Fail, prompt_len: usize, line: &str) -> String {
        match f {
            Fail::Invalid(off) => format!(
                "{}^\n% Invalid input detected at '^' marker.\n",
                " ".repeat(prompt_len + off)
            ),
            Fail::Ambiguous => format!("% Ambiguous command:  \"{}\"\n", line.trim()),
            Fail::Incomplete => "% Incomplete command.\n".into(),
        }
    }

    fn exec(&mut self, w: &[Word], privileged: bool) -> Result<Run, Fail> {
        let words = if privileged { PRIV_EXEC } else { USER_EXEC };
        match pick(w.first(), words)? {
            "enable" => {
                if self.mode == Mode::User {
                    self.mode = Mode::Priv;
                }
                text("")
            }
            "disable" => {
                end(w, 1)?;
                self.mode = Mode::User;
                text("")
            }
            "exit" | "logout" => Ok(Run {
                output: String::new(),
                job: None,
                exit: true,
            }),
            "login" => text("% Login disabled on line 0, until 'password' is set"),
            "terminal" => text(""),
            "configure" => {
                if w.len() > 1 {
                    pick(w.get(1), TERMINAL_KW)?;
                    end(w, 2)?;
                }
                self.mode = Mode::Config;
                text("Enter configuration commands, one per line.  End with CNTL/Z.")
            }
            "write" => {
                if w.len() > 1 {
                    pick(w.get(1), WRITE_KW)?;
                    end(w, 2)?;
                }
                text("Building configuration...\n[OK]")
            }
            "copy" => {
                pick(w.get(1), COPY_SRC)?;
                pick(w.get(2), COPY_DST)?;
                end(w, 3)?;
                text("Destination filename [startup-config]? \nBuilding configuration...\n[OK]")
            }
            "clear" => match pick(w.get(1), CLEAR_KW)? {
                "counters" => {
                    self.cleared_ms = Some((self.clock)());
                    text("%CLEAR-5-COUNTERS: Clear counter on all interfaces by console")
                }
                _ => text(CLEAR_SCREEN),
            },
            "ping" => self.ping(w),
            "traceroute" => self.traceroute(w),
            "show" => self.show(&w[1..], privileged).and_then(text),
            _ => Err(Fail::Invalid(w[0].0)),
        }
    }

    fn config(&mut self, w: &[Word]) -> Result<Run, Fail> {
        match pick(w.first(), CONFIG)? {
            "end" => {
                self.mode = Mode::Priv;
                text("")
            }
            "exit" => {
                self.mode = Mode::Priv;
                text("")
            }
            "do" => self.exec(&w[1..], true),
            "hostname" => {
                let (_, name) = w.get(1).ok_or(Fail::Incomplete)?;
                end(w, 2)?;
                self.host = name.clone();
                text("")
            }
            "interface" => {
                let (off, _) = w.get(1).ok_or(Fail::Incomplete)?;
                let joined: String = w[1..].iter().map(|(_, s)| s.as_str()).collect();
                let i = self.find_iface(&joined).ok_or(Fail::Invalid(*off))?;
                self.current = Some(i);
                self.mode = Mode::ConfigIf;
                text("")
            }
            // Accepted and ignored.
            _ => text(""),
        }
    }

    fn config_if(&mut self, w: &[Word]) -> Result<Run, Fail> {
        let i = self.current.ok_or(Fail::Incomplete)?;
        let first = pick(w.first(), CONFIG_IF)?;
        let (no, cmd, args) = if first == "no" {
            (true, pick(w.get(1), NO_IF)?, &w[2..])
        } else {
            (false, first, &w[1..])
        };
        match cmd {
            "end" => {
                self.mode = Mode::Priv;
                self.current = None;
                text("")
            }
            "exit" => {
                self.mode = Mode::Config;
                self.current = None;
                text("")
            }
            "do" => self.exec(&w[1..], true),
            "shutdown" => {
                end(args, 0)?;
                self.ifaces[i].shut = !no;
                text("")
            }
            "description" => {
                self.ifaces[i].desc = if no {
                    String::new()
                } else {
                    args.iter()
                        .map(|(_, s)| s.as_str())
                        .collect::<Vec<_>>()
                        .join(" ")
                };
                text("")
            }
            "ip" => {
                pick(args.first(), IP_IF)?;
                if no {
                    self.ifaces[i].ip = None;
                    return text("");
                }
                let (aoff, addr) = args.get(1).ok_or(Fail::Incomplete)?;
                let (moff, mask) = args.get(2).ok_or(Fail::Incomplete)?;
                if !is_ipv4(addr) {
                    return Err(Fail::Invalid(*aoff));
                }
                if !is_ipv4(mask) {
                    return Err(Fail::Invalid(*moff));
                }
                end(args, 3)?;
                self.ifaces[i].ip = Some(addr.clone());
                self.ifaces[i].mask = mask.clone();
                text("")
            }
            // switchport, speed, duplex: accepted.
            _ => text(""),
        }
    }

    fn find_iface(&self, text: &str) -> Option<usize> {
        let t: String = text
            .to_lowercase()
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        let split = |s: &str| -> (String, String) {
            let n = s.chars().take_while(char::is_ascii_alphabetic).count();
            (s[..n].to_string(), s[n..].to_string())
        };
        let (kind, num) = split(&t);
        if kind.is_empty() {
            return None;
        }
        self.ifaces.iter().position(|f| {
            let (fk, fnum) = split(&f.name.to_lowercase());
            fnum == num && fk.starts_with(&kind)
        })
    }

    fn status(f: &Iface) -> (&'static str, &'static str) {
        if f.shut {
            ("administratively down", "down")
        } else if !f.cable {
            ("down", "down")
        } else {
            ("up", "up")
        }
    }

    fn show(&self, w: &[Word], privileged: bool) -> Result<String, Fail> {
        let words = if privileged { SHOW_PRIV } else { SHOW_USER };
        Ok(match pick(w.first(), words)? {
            "version" => {
                end(w, 1)?;
                self.version()
            }
            "clock" => {
                end(w, 1)?;
                let c = civil((self.clock)());
                let wd = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"][c.weekday as usize];
                format!(
                    "*{}.000 UTC {wd} {} {} {}",
                    c.time(),
                    c.month_name(),
                    c.day,
                    c.year
                )
            }
            "ip" => match pick(w.get(1), SHOW_IP)? {
                "interface" => {
                    pick(w.get(2), BRIEF)?;
                    end(w, 3)?;
                    self.ip_brief()
                }
                _ => {
                    end(w, 2)?;
                    self.route()
                }
            },
            "running-config" => {
                end(w, 1)?;
                self.running_config()
            }
            "vlan" => {
                if !self.is_switch {
                    return Err(Fail::Invalid(w[0].0));
                }
                if w.len() > 1 {
                    pick(w.get(1), BRIEF)?;
                    end(w, 2)?;
                }
                self.vlan()
            }
            "cdp" => {
                pick(w.get(1), NEIGHBORS)?;
                end(w, 2)?;
                self.cdp()
            }
            _ => {
                // interfaces [status | <name>]
                match w.get(1) {
                    None => self
                        .ifaces
                        .iter()
                        .map(|f| self.interface_block(f))
                        .collect::<Vec<_>>()
                        .join("\n"),
                    Some((_, word))
                        if self.is_switch && "status".starts_with(&word.to_lowercase()) =>
                    {
                        end(w, 2)?;
                        self.if_status()
                    }
                    Some((off, _)) => {
                        let joined: String = w[1..].iter().map(|(_, s)| s.as_str()).collect();
                        let i = self.find_iface(&joined).ok_or(Fail::Invalid(*off))?;
                        self.interface_block(&self.ifaces[i])
                    }
                }
            }
        })
    }

    fn ip_brief(&self) -> String {
        let mut out = vec![
            "Interface              IP-Address      OK? Method Status                Protocol"
                .to_string(),
        ];
        for f in &self.ifaces {
            let (status, proto) = Self::status(f);
            out.push(format!(
                "{:<23}{:<16}YES {:<7}{status:<22}{proto}",
                f.name,
                f.ip.as_deref().unwrap_or("unassigned"),
                if f.ip.is_some() { "manual" } else { "unset" }
            ));
        }
        out.join("\n")
    }

    fn version(&self) -> String {
        let up = ((self.clock)() - self.boot_ms) / 60_000;
        let (train, image, file, model) = if self.is_switch {
            (
                "C3750E",
                "C3750E-UNIVERSALK9-M",
                "c3750e-universalk9-mz.152-4.E8.bin",
                "WS-C3750X-24T-S",
            )
        } else {
            (
                "C2900",
                "C2900-UNIVERSALK9-M",
                "c2900-universalk9-mz.SPA.157-3.M4.bin",
                "CISCO2911/K9",
            )
        };
        [
            format!("Cisco IOS Software, {train} Software ({image}), Version 15.7(3)M4, RELEASE SOFTWARE (fc2)"),
            "Technical Support: http://www.cisco.com/techsupport".into(),
            "Copyright (c) 1986-2019 by Cisco Systems, Inc.".into(),
            String::new(),
            "ROM: System Bootstrap, Version 15.0(1r)M16, RELEASE SOFTWARE (fc1)".into(),
            String::new(),
            format!(
                "{} uptime is {} weeks, {} days, {} hours, {} minutes",
                self.host,
                up / 10_080,
                up % 10_080 / 1440,
                up % 1440 / 60,
                up % 60
            ),
            "System returned to ROM by power-on".into(),
            format!("System image file is \"flash:{file}\""),
            String::new(),
            format!("cisco {model} (revision 1.0) with 483328K/40960K bytes of memory."),
            format!("Processor board ID FTX{}ABCD", 1000 + hash(&self.host) % 8999),
            format!("{} Gigabit Ethernet interfaces", self.ifaces.iter().filter(|f| f.name.starts_with("Gig")).count()),
            "255K bytes of non-volatile configuration memory.".into(),
            String::new(),
            "Configuration register is 0x2102".into(),
        ]
        .join("\n")
    }

    fn route(&self) -> String {
        let lan = self
            .ifaces
            .iter()
            .find(|f| f.ip.is_some() && !f.shut && f.name != "Loopback0");
        let ip = lan.and_then(|f| f.ip.clone()).unwrap_or("10.20.0.1".into());
        let net = format!("{}.0", &ip[..ip.rfind('.').unwrap_or(ip.len())]);
        let name = lan.map(|f| f.name.as_str()).unwrap_or("Vlan1");
        [
            "Codes: L - local, C - connected, S - static, O - OSPF, B - BGP".to_string(),
            String::new(),
            "Gateway of last resort is 203.0.113.1 to network 0.0.0.0".into(),
            String::new(),
            "S*    0.0.0.0/0 [1/0] via 203.0.113.1".into(),
            format!("      {net}/24 is subnetted, 1 subnets"),
            format!("C        {net} is directly connected, {name}"),
            format!("L        {ip}/32 is directly connected, {name}"),
        ]
        .join("\n")
    }

    fn running_config(&self) -> String {
        let mut out: Vec<String> = [
            "Building configuration...",
            "",
            "Current configuration : 1534 bytes",
            "!",
            "version 15.7",
            "service timestamps debug datetime msec",
            "service password-encryption",
            "!",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        out.push(format!("hostname {}", self.host));
        out.push("!".into());
        for f in &self.ifaces {
            out.push(format!("interface {}", f.name));
            if !f.desc.is_empty() {
                out.push(format!(" description {}", f.desc));
            }
            out.push(match &f.ip {
                Some(ip) => format!(" ip address {ip} {}", f.mask),
                None => " no ip address".into(),
            });
            if f.shut {
                out.push(" shutdown".into());
            }
            out.push("!".into());
        }
        for l in [
            "ip route 0.0.0.0 0.0.0.0 203.0.113.1",
            "!",
            "line vty 0 4",
            " login local",
            " transport input ssh",
            "!",
            "end",
        ] {
            out.push(l.into());
        }
        out.join("\n")
    }

    fn vlan(&self) -> String {
        let ports: Vec<String> = self
            .ifaces
            .iter()
            .filter(|f| f.name.starts_with("Gig"))
            .map(|f| f.name.replace("GigabitEthernet", "Gi"))
            .collect();
        [
            "VLAN Name                             Status    Ports".to_string(),
            "---- -------------------------------- --------- -------------------------------"
                .into(),
            format!(
                "1    default                          active    {}",
                ports.join(", ")
            ),
            "10   servers                          active    ".into(),
            "99   mgmt                             active    ".into(),
        ]
        .join("\n")
    }

    fn cdp(&self) -> String {
        [
            "Capability Codes: R - Router, T - Trans Bridge, B - Source Route Bridge",
            "                  S - Switch, H - Host, I - IGMP, r - Repeater",
            "",
            "Device ID        Local Intrfce     Holdtme    Capability  Platform  Port ID",
            if self.is_switch {
                "edge-rtr-01      Gig 1/0/24        150              R   CISCO2911 Gig 0/0"
            } else {
                "core-sw-01       Gig 0/0           150            S I   WS-C3750X Gig 1/0/24"
            },
        ]
        .join("\n")
    }

    fn if_status(&self) -> String {
        let mut out = vec![
            "Port      Name               Status       Vlan       Duplex  Speed Type".to_string(),
        ];
        for f in self.ifaces.iter().filter(|f| f.name.starts_with("Gig")) {
            let st = if f.shut {
                "disabled"
            } else if f.cable {
                "connected"
            } else {
                "notconnect"
            };
            let live = f.cable && !f.shut;
            let desc: String = f.desc.chars().take(18).collect();
            out.push(format!(
                "{:<9} {desc:<18} {st:<12} 1          {}  {} 10/100/1000BaseTX",
                f.name.replace("GigabitEthernet", "Gi"),
                if live { "a-full" } else { "auto" },
                if live { "a-1000" } else { "auto" }
            ));
        }
        out.join("\n")
    }

    /// (input, output) packets since boot or the last `clear counters`.
    fn packets(&self, f: &Iface) -> (u64, u64) {
        if Self::status(f).1 != "up" {
            return (0, 0);
        }
        let since = self.cleared_ms.unwrap_or(self.boot_ms);
        let secs = (((self.clock)() - since) / 1000).max(0) as u64;
        let rate = u64::from(3 + hash(&f.name) % 20);
        (secs * rate, secs * rate * 2 / 3)
    }

    fn interface_block(&self, f: &Iface) -> String {
        let (status, proto) = Self::status(f);
        let h = format!(
            "{:06x}",
            hash(&format!("{}{}", self.host, f.name)) % 0xff_ffff
        );
        let mac = format!("5254.00{}.{}", &h[0..2], &h[2..6]);
        let hw = if f.name.starts_with("Vlan") {
            "EtherSVI"
        } else if f.name.starts_with("Loopback") {
            "Loopback"
        } else {
            "CN Gigabit Ethernet"
        };
        let mut out = vec![format!("{} is {status}, line protocol is {proto}", f.name)];
        if f.name.starts_with("Loopback") {
            out.push(format!("  Hardware is {hw}"));
        } else {
            out.push(format!("  Hardware is {hw}, address is {mac} (bia {mac})"));
        }
        if !f.desc.is_empty() {
            out.push(format!("  Description: {}", f.desc));
        }
        if let Some(ip) = &f.ip {
            out.push(format!(
                "  Internet address is {ip}/{}",
                prefix_len(&f.mask)
            ));
        }
        out.push("  MTU 1500 bytes, BW 1000000 Kbit/sec, DLY 10 usec,".into());
        if hw == "CN Gigabit Ethernet" {
            out.push(
                if proto == "up" {
                    "  Full Duplex, 1Gbps, media type is RJ45"
                } else {
                    "  Auto-duplex, Auto Speed, media type is RJ45"
                }
                .into(),
            );
        }
        let cleared = match self.cleared_ms {
            None => "never".to_string(),
            Some(t) => {
                let s = (((self.clock)() - t) / 1000).max(0);
                format!("{:02}:{:02}:{:02}", s / 3600, s % 3600 / 60, s % 60)
            }
        };
        out.push(format!(
            "  Last clearing of \"show interface\" counters {cleared}"
        ));
        let (pin, pout) = self.packets(f);
        let (rin, rout) = if proto == "up" {
            let r = u64::from(3 + hash(&f.name) % 20);
            (r, r * 2 / 3)
        } else {
            (0, 0)
        };
        out.push(format!(
            "  5 minute input rate {} bits/sec, {rin} packets/sec",
            rin * 4800
        ));
        out.push(format!(
            "  5 minute output rate {} bits/sec, {rout} packets/sec",
            rout * 4800
        ));
        out.push(format!(
            "     {pin} packets input, {} bytes, 0 no buffer",
            pin * 600
        ));
        out.push("     0 input errors, 0 CRC, 0 frame, 0 overrun, 0 ignored".into());
        out.push(format!(
            "     {pout} packets output, {} bytes, 0 underruns",
            pout * 600
        ));
        out.push("     0 output errors, 0 collisions, 0 interface resets".into());
        out.join("\n")
    }

    /// A lab hostname or an IPv4 address → address (§10.14).
    fn resolve(&self, target: &str) -> Option<String> {
        if is_ipv4(target) {
            return Some(target.into());
        }
        let t = target.to_lowercase();
        if t == self.host.to_lowercase() {
            return Some(self.mgmt_ip.clone());
        }
        LAB_HOSTS
            .iter()
            .find(|(n, _)| *n == t)
            .map(|(_, a)| a.to_string())
    }

    fn ping(&self, w: &[Word]) -> Result<Run, Fail> {
        let (_, target) = w.get(1).ok_or(Fail::Incomplete)?;
        end(w, 2)?;
        let Some(addr) = self.resolve(target) else {
            return text("% Unrecognized host or address, or protocol not running.");
        };
        let reachable = ["10.20.", "10.255.", "203.0.113."]
            .iter()
            .any(|p| addr.starts_with(p));
        let mut output = String::new();
        if addr != *target {
            output.push_str(&format!(
                "Translating \"{target}\"...domain server (10.20.0.1) [OK]\n"
            ));
        }
        output.push_str(&format!(
            "\nType escape sequence to abort.\nSending 5, 100-byte ICMP Echos to {addr}, timeout is 2 seconds:\n"
        ));
        Ok(Run {
            output,
            job: Some(Box::new(IosPing { reachable, sent: 0 })),
            exit: false,
        })
    }

    fn traceroute(&self, w: &[Word]) -> Result<Run, Fail> {
        let (_, target) = w.get(1).ok_or(Fail::Incomplete)?;
        end(w, 2)?;
        let Some(addr) = self.resolve(target) else {
            return text("% Unrecognized host or address, or protocol not running.");
        };
        let hops: Vec<String> = if addr.starts_with("10.20.") || addr.starts_with("10.255.") {
            vec![addr.clone()]
        } else if self.is_switch {
            vec!["10.20.0.1".into(), "203.0.113.1".into(), addr.clone()]
        } else {
            vec!["203.0.113.1".into(), "198.51.100.1".into(), addr.clone()]
        };
        let output = format!(
            "Type escape sequence to abort.\nTracing the route to {target} ({addr})\nVRF info: (vrf in name/id, vrf out name/id)\n"
        );
        Ok(Run {
            output,
            job: Some(Box::new(IosTrace { hops, n: 0 })),
            exit: false,
        })
    }
}

struct IosPing {
    reachable: bool,
    sent: u32,
}

impl Job for IosPing {
    fn interval(&self) -> Duration {
        Duration::from_millis(250)
    }

    fn tick(&mut self) -> Tick {
        self.sent += 1;
        let mark = if self.reachable { "!" } else { "." };
        if self.sent < 5 {
            return Tick::More(mark.into());
        }
        Tick::Done(format!(
            "{mark}\nSuccess rate is {}\n",
            if self.reachable {
                "100 percent (5/5), round-trip min/avg/max = 1/2/4 ms"
            } else {
                "0 percent (0/5)"
            }
        ))
    }

    fn interrupt(&mut self) -> String {
        let ok = if self.reachable { self.sent } else { 0 };
        format!(
            "\nSuccess rate is {} percent ({ok}/{})\n",
            (ok * 100).checked_div(self.sent).unwrap_or(0),
            self.sent
        )
    }
}

struct IosTrace {
    hops: Vec<String>,
    n: usize,
}

impl Job for IosTrace {
    fn interval(&self) -> Duration {
        Duration::from_millis(450)
    }

    fn tick(&mut self) -> Tick {
        self.n += 1;
        let ms = self.n * 2 - 1;
        let line = format!(
            "  {} {} {ms} msec {} msec {ms} msec\n",
            self.n,
            self.hops[self.n - 1],
            ms + 1
        );
        if self.n >= self.hops.len() {
            Tick::Done(line)
        } else {
            Tick::More(line)
        }
    }

    fn interrupt(&mut self) -> String {
        String::new()
    }
}

impl Interpreter for CiscoCli {
    fn banner(&self) -> String {
        format!(
            "{}{}\n\nUser Access Verification\n\n",
            sgr("1;33", &format!("SIMULATED SESSION: {}", self.host)),
            sgr("2", " (no real device is contacted)")
        )
    }

    fn prompt(&self) -> String {
        let suffix = match self.mode {
            Mode::User => ">",
            Mode::Priv => "#",
            Mode::Config => "(config)#",
            Mode::ConfigIf => "(config-if)#",
        };
        format!("{}{suffix}", self.host)
    }

    fn run(&mut self, line: &str) -> Run {
        let words = split_words(line);
        if words.is_empty() {
            return Run::default();
        }
        if line.trim_end().ends_with('?') {
            return Run {
                output: self.help(line),
                ..Run::default()
            };
        }
        let prompt_len = self.prompt().chars().count();
        // `| include|exclude|begin|section <regex>` filters the output.
        let (words, filter) = match line.find('|') {
            None => (words, None),
            Some(bar) => match parse_filter(line, bar) {
                Ok(f) => (split_words(&line[..bar]), Some(f)),
                Err(f) => {
                    return Run {
                        output: self.fail_text(f, prompt_len, line),
                        ..Run::default()
                    };
                }
            },
        };
        if words.is_empty() {
            return Run {
                output: self.fail_text(Fail::Invalid(0), prompt_len, line),
                ..Run::default()
            };
        }
        let r = match self.mode {
            Mode::User | Mode::Priv => self.exec(&words, self.privileged()),
            Mode::Config => self.config(&words),
            Mode::ConfigIf => self.config_if(&words),
        };
        let r = r.map(|mut run| {
            if let Some(f) = &filter
                && run.job.is_none()
            {
                run.output = f.apply(&run.output);
            }
            run
        });
        r.unwrap_or_else(|f| Run {
            output: self.fail_text(f, prompt_len, line),
            ..Run::default()
        })
    }

    fn complete(&self, line: &str) -> (usize, Vec<String>) {
        let mut words = split_words(line);
        let (start, partial) = if line.is_empty() || line.ends_with(char::is_whitespace) {
            (line.chars().count(), String::new())
        } else {
            words
                .pop()
                .map(|(o, w)| (o, w.to_lowercase()))
                .unwrap_or((0, String::new()))
        };
        let Some(prev) = self.resolve_prefix(&words) else {
            return (start, vec![]);
        };
        let opts = self.options_after(&prev).unwrap_or(&[]);
        if opts == HOST_ARG {
            return (start, vec![]);
        }
        (
            start,
            opts.iter()
                .filter(|(k, _)| k.starts_with(&partial))
                .map(|(k, _)| k.to_string())
                .collect(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clock() -> i64 {
        1_795_869_296_000
    }

    static NOW: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(1_795_869_296_000);
    fn moving_clock() -> i64 {
        NOW.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn sw() -> CiscoCli {
        CiscoCli::with_clock("core-sw-01", "10.20.0.2", clock)
    }

    fn rtr() -> CiscoCli {
        CiscoCli::with_clock("edge-rtr-01", "10.20.0.1", clock)
    }

    fn run(c: &mut CiscoCli, line: &str) -> String {
        let r = c.run(line);
        assert!(r.job.is_none(), "{line} started a job");
        r.output
    }

    fn drain(mut job: Box<dyn Job>) -> String {
        let mut out = String::new();
        loop {
            match job.tick() {
                Tick::More(s) => out.push_str(&s),
                Tick::Done(s) => return out + &s,
            }
        }
    }

    #[test]
    fn modes_and_prompts() {
        let mut c = sw();
        assert_eq!(c.prompt(), "core-sw-01>");
        assert!(c.banner().contains("SIMULATED SESSION: core-sw-01"));
        run(&mut c, "enable");
        assert_eq!(c.prompt(), "core-sw-01#");
        assert_eq!(
            run(&mut c, "conf t"),
            "Enter configuration commands, one per line.  End with CNTL/Z.\n"
        );
        assert_eq!(c.prompt(), "core-sw-01(config)#");
        run(&mut c, "int gi1/0/4");
        assert_eq!(c.prompt(), "core-sw-01(config-if)#");
        run(&mut c, "exit");
        assert_eq!(c.prompt(), "core-sw-01(config)#");
        run(&mut c, "interface GigabitEthernet 1/0/1");
        run(&mut c, "end");
        assert_eq!(c.prompt(), "core-sw-01#");
        run(&mut c, "disable");
        assert_eq!(c.prompt(), "core-sw-01>");
        assert!(c.run("exit").exit);
    }

    #[test]
    fn abbreviations_and_ambiguity() {
        let mut c = sw();
        assert_eq!(
            run(&mut c, "e"),
            "% Ambiguous command:  \"e\"\n",
            "§10.14: e is ambiguous"
        );
        assert_eq!(
            run(&mut c, "l"),
            "% Ambiguous command:  \"l\"\n",
            "§10.14: l is ambiguous"
        );
        assert!(!c.run("e").exit && !c.run("l").exit);
        run(&mut c, "en");
        assert_eq!(c.prompt(), "core-sw-01#");
        assert!(run(&mut c, "sh ip int br").contains("Vlan1                  10.20.0.2"));
        assert_eq!(
            run(&mut c, "sh i"),
            "% Ambiguous command:  \"sh i\"\n",
            "interfaces or ip"
        );
        assert_eq!(run(&mut c, "show"), "% Incomplete command.\n");
        assert!(run(&mut c, "sh run").contains("hostname core-sw-01"));
        run(&mut c, "conf t");
        assert_eq!(
            run(&mut c, "e"),
            "% Ambiguous command:  \"e\"\n",
            "enable, end, exit"
        );
        run(&mut c, "end");
        assert_eq!(c.prompt(), "core-sw-01#");
    }

    #[test]
    fn caret_marks_unknown_word() {
        let mut c = sw();
        run(&mut c, "enable");
        // "core-sw-01#" is 11 characters; "foo" starts at column 8.
        assert_eq!(
            run(&mut c, "show ip foo"),
            format!(
                "{}^\n% Invalid input detected at '^' marker.\n",
                " ".repeat(19)
            )
        );
        assert_eq!(
            run(&mut c, "bogus"),
            format!(
                "{}^\n% Invalid input detected at '^' marker.\n",
                " ".repeat(11)
            )
        );
        assert!(
            run(&mut c, "show version extra").starts_with(&format!("{}^", " ".repeat(11 + 13)))
        );
        run(&mut c, "disable");
        // running-config is not offered in user mode: the caret marks it.
        assert_eq!(
            run(&mut c, "show running-config"),
            format!(
                "{}^\n% Invalid input detected at '^' marker.\n",
                " ".repeat(11 + 5)
            )
        );
        assert!(
            run(&mut c, "configure").starts_with(&" ".repeat(11)),
            "configure needs enable"
        );
    }

    #[test]
    fn show_commands() {
        let mut c = sw();
        run(&mut c, "enable");
        let v = run(&mut c, "show version");
        assert!(v.contains("WS-C3750X-24T-S") && v.contains("core-sw-01 uptime is"));
        assert!(run(&mut c, "show clock").starts_with("*12:34:56.000 UTC Sat Nov 28 2026"));
        let brief = run(&mut c, "show ip interface brief");
        assert!(brief.contains(
            "GigabitEthernet1/0/3   unassigned      YES unset  down                  down"
        ));
        assert!(brief.contains(
            "GigabitEthernet1/0/4   unassigned      YES unset  administratively down down"
        ));
        assert!(
            run(&mut c, "show vlan brief")
                .contains("1    default                          active    Gi1/0/1, Gi1/0/2")
        );
        assert!(run(&mut c, "show cdp neighbors").contains("edge-rtr-01      Gig 1/0/24"));
        let st = run(&mut c, "show interfaces status");
        assert!(st.contains("Gi1/0/3") && st.contains("notconnect") && st.contains("disabled"));
        let one = run(&mut c, "show interfaces gi1/0/1");
        assert!(one.starts_with("GigabitEthernet1/0/1 is up, line protocol is up\n"));
        assert!(one.contains("Description: to web-01"));
        assert_eq!(
            run(&mut c, "show interfaces")
                .matches("line protocol")
                .count(),
            6
        );
        assert!(
            run(&mut c, "show ip route")
                .contains("C        10.20.0.0 is directly connected, Vlan1")
        );
        let mut r = rtr();
        r.run("enable");
        assert!(
            run(&mut r, "show vlan").contains("% Invalid input"),
            "routers have no vlans"
        );
        assert!(run(&mut r, "show interfaces lo0").contains("Internet address is 10.255.0.1/32"));
    }

    #[test]
    fn config_changes_show_in_running_config() {
        let mut c = sw();
        for l in [
            "enable",
            "configure terminal",
            "hostname lab-sw",
            "interface gi1/0/3",
            "description new server",
            "ip address 10.9.0.1 255.255.255.0",
            "no shutdown",
            "exit",
            "int gi1/0/1",
            "shutdown",
            "no description",
            "end",
        ] {
            let out = run(&mut c, l);
            assert!(!out.contains('%'), "{l}: {out}");
        }
        assert_eq!(c.prompt(), "lab-sw#");
        let cfg = run(&mut c, "show running-config");
        assert!(cfg.contains("hostname lab-sw"));
        assert!(cfg.contains("interface GigabitEthernet1/0/3\n description new server\n ip address 10.9.0.1 255.255.255.0\n!"));
        assert!(cfg.contains("interface GigabitEthernet1/0/1\n no ip address\n shutdown\n!"));
        assert!(run(&mut c, "show ip int br").contains(
            "GigabitEthernet1/0/1   unassigned      YES unset  administratively down down"
        ));
        run(&mut c, "conf t");
        run(&mut c, "int gi1/0/3");
        assert_eq!(
            run(&mut c, "ip address 10.9.0.1"),
            "% Incomplete command.\n"
        );
        assert!(run(&mut c, "ip address 10.9.0.999 255.255.255.0").contains("^\n% Invalid input"));
        assert!(run(&mut c, "do show ip int br").contains("10.9.0.1"));
        run(&mut c, "end");
        assert!(run(&mut c, "conf t").contains("Enter configuration"));
        assert!(run(&mut c, "interface gi9/9").contains("% Invalid input"));
        assert!(
            run(&mut c, "write memory").contains("% Invalid input"),
            "not a config command"
        );
        run(&mut c, "end");
        assert_eq!(
            run(&mut c, "write memory"),
            "Building configuration...\n[OK]\n"
        );
    }

    #[test]
    fn clear_counters() {
        NOW.store(1_795_869_296_000, std::sync::atomic::Ordering::SeqCst);
        let mut c = CiscoCli::with_clock("core-sw-01", "10.20.0.2", moving_clock);
        run(&mut c, "enable");
        let before = run(&mut c, "show interfaces gi1/0/1");
        assert!(before.contains("counters never"));
        assert!(!before.contains(" 0 packets input"));
        assert_eq!(
            run(&mut c, "clear counters"),
            "%CLEAR-5-COUNTERS: Clear counter on all interfaces by console\n"
        );
        let after = run(&mut c, "show interfaces gi1/0/1");
        assert!(
            after.contains("counters 00:00:00") && after.contains("     0 packets input"),
            "{after}"
        );
        NOW.fetch_add(65_000, std::sync::atomic::Ordering::SeqCst);
        assert!(run(&mut c, "show interfaces gi1/0/1").contains("counters 00:01:05"));
        assert_eq!(run(&mut c, "clear screen"), format!("{CLEAR_SCREEN}\n"));
        run(&mut c, "disable");
        assert!(
            run(&mut c, "clear counters").contains("% Invalid input"),
            "clear needs enable"
        );
    }

    #[test]
    fn ping_hostname() {
        let mut c = sw();
        let r = c.run("ping db-01");
        assert!(
            r.output
                .contains("Sending 5, 100-byte ICMP Echos to 10.20.0.21"),
            "{}",
            r.output
        );
        let mut job = r.job.unwrap();
        assert_eq!(job.interval(), Duration::from_millis(250));
        assert!(matches!(job.tick(), Tick::More(s) if s == "!"));
        assert!(drain(job).ends_with(
            "!!!!\nSuccess rate is 100 percent (5/5), round-trip min/avg/max = 1/2/4 ms\n"
        ));
        assert!(drain(c.run("ping 192.0.2.1").job.unwrap()).contains("....."));
        assert_eq!(
            run(&mut c, "ping nowhere"),
            "% Unrecognized host or address, or protocol not running.\n"
        );
        assert_eq!(run(&mut c, "ping"), "% Incomplete command.\n");
        let mut j = c.run("ping 10.20.0.1").job.unwrap();
        j.tick();
        assert_eq!(j.interrupt(), "\nSuccess rate is 100 percent (1/1)\n");
        let t = c.run("traceroute 8.8.8.8");
        assert!(t.output.contains("Tracing the route to 8.8.8.8 (8.8.8.8)"));
        assert_eq!(drain(t.job.unwrap()).lines().count(), 3);
    }

    #[test]
    fn output_filters() {
        let mut c = sw();
        run(&mut c, "enable");
        assert_eq!(
            run(&mut c, "show running-config | include hostname"),
            "hostname core-sw-01\n"
        );
        assert_eq!(run(&mut c, "sh run | i ^interface Gig").lines().count(), 5);
        assert_eq!(
            run(&mut c, "sh ip int br | e unassigned"),
            "Interface              IP-Address      OK? Method Status                Protocol\nVlan1                  10.20.0.2       YES manual up                    up\n"
        );
        assert!(run(&mut c, "sh run | b line vty").starts_with("line vty 0 4\n login local"));
        assert_eq!(
            run(&mut c, "sh run | sec interface Vlan1"),
            "interface Vlan1\n ip address 10.20.0.2 255.255.255.0\n"
        );
        assert_eq!(run(&mut c, "sh run | i nothing-matches"), "");
        // "core-sw-01#" (11) + offset of "foo" (11).
        assert_eq!(
            run(&mut c, "show run | foo x"),
            format!(
                "{}^\n% Invalid input detected at '^' marker.\n",
                " ".repeat(22)
            )
        );
        assert_eq!(run(&mut c, "show run |"), "% Incomplete command.\n");
    }

    #[test]
    fn help_and_completion() {
        let mut c = sw();
        let h = run(&mut c, "?");
        assert!(
            h.contains("  enable")
                && h.contains("Turn on privileged commands")
                && !h.contains("configure")
        );
        run(&mut c, "enable");
        assert!(run(&mut c, "?").contains("configure"));
        let h = run(&mut c, "show ?");
        assert!(h.contains("running-config") && h.contains("version"));
        assert_eq!(
            run(&mut c, "sh ip int ?"),
            "  brief  Brief summary of IP status and configuration\n"
        );
        assert_eq!(run(&mut c, "show version ?"), "  <cr>\n");
        assert_eq!(
            run(&mut c, "co?"),
            "  configure  Enter configuration mode\n  copy       Copy from one file to another\n"
        );
        assert_eq!(c.complete("conf"), (0, vec!["configure".into()]));
        assert_eq!(c.complete("show ip i"), (8, vec!["interface".into()]));
        assert_eq!(
            c.complete("show "),
            (5, SHOW_PRIV.iter().map(|(k, _)| k.to_string()).collect())
        );
        assert_eq!(c.complete("ping d"), (5, vec![]));
        assert_eq!(c.complete("bogus x"), (6, vec![]));
    }
}
