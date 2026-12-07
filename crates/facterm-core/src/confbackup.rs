//! Network configuration backup: vendor profiles (what to run, what is
//! volatile), the device inventory and a versioned on-disk store.
//!
//! ## Layout
//!
//! ```text
//! <root>/<safe device dir>/index.json
//! <root>/<safe device dir>/20240102T030405Z.cfg
//! ```
//!
//! A new `.cfg` is written only when the *normalised* configuration hash
//! changes; an unchanged check is still recorded in `index.json` (one
//! trailing "unchanged" entry per streak, with a check counter). Every write
//! is atomic (temp file in the same folder, fsync, rename). Device ids are
//! mapped to a folder name made of `[A-Za-z0-9._-]` only (with a hash suffix
//! when anything was replaced), so ids cannot escape the root; version names
//! are only accepted when listed in the device's index.
//!
//! ## Normalisation
//!
//! Raw output goes through a small line emulator (CR, backspace, ANSI cursor
//! left/right/column and erase-line, other escapes dropped), so pager
//! prompts erased by the device (`--More--` + backspaces, Huawei
//! `---- More ----` + `ESC[42D`) disappear; leftover pager markers are
//! removed, trailing spaces trimmed, the profile's prompt lines and volatile
//! lines (`strip` regexes) dropped, `mask` regexes replaced by `<masked>`,
//! and leading/trailing blank lines removed. Output always ends with `\n`.
//!
//! Diffs use [`crate::textdiff`] (own Myers implementation, no new crate).

use crate::logging::civil;
use crate::store::{Versioned, write_atomic};
use crate::textdiff;
use anyhow::{Context, anyhow, bail};
use regex::Regex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::{SystemTime, UNIX_EPOCH};

// ---------------------------------------------------------------- profiles

/// What to run on a device type and how to clean its output. User-defined
/// profiles use the same type and are stored in [`BackupConfig::profiles`].
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct VendorProfile {
    pub id: String,
    pub name: String,
    /// Run first (disable paging and the like). Output is discarded.
    pub pre_commands: Vec<String>,
    /// Whose output, concatenated, is the configuration.
    pub commands: Vec<String>,
    /// Regexes; a matching line is dropped (volatile timestamps etc.).
    pub strip: Vec<String>,
    /// Regexes; each match is replaced by `<masked>` (values that change on
    /// every read, like re-salted encrypted secrets).
    pub mask: Vec<String>,
    /// Regex matching a whole prompt line (with or without an echoed
    /// command) to drop, for devices that echo prompts on exec channels.
    pub prompt_hint: Option<String>,
    /// Pager prompt text the session engine may need to answer (a space).
    pub paging_hint: Option<String>,
    pub notes: String,
}

fn s(v: &[&str]) -> Vec<String> {
    v.iter().map(|x| x.to_string()).collect()
}

const CISCO_PROMPT: &str =
    r"^[A-Za-z0-9._/:\-]+(?:\([A-Za-z0-9\-]+\))?[#>]\s*(?:(?:show|sh|terminal|term|more)\b.*)?$";

impl VendorProfile {
    /// A user profile with no cleanup rules.
    pub fn custom(id: &str, name: &str, commands: &[&str]) -> VendorProfile {
        VendorProfile {
            id: id.to_string(),
            name: name.to_string(),
            commands: s(commands),
            ..VendorProfile::default()
        }
    }

    /// Starting point for a Linux "config" backup; edit as needed.
    pub fn linux_template() -> VendorProfile {
        VendorProfile {
            notes: "Example custom profile: adjust the files to your distribution.".into(),
            ..VendorProfile::custom(
                "linux-custom",
                "Linux (custom)",
                &[
                    "cat /etc/network/interfaces 2>/dev/null",
                    "cat /etc/netplan/*.yaml 2>/dev/null",
                    "ip -o addr show",
                    "ip route show",
                ],
            )
        }
    }

    /// Compile the regexes; reports the first invalid one.
    pub fn normalizer(&self) -> Result<Normalizer, String> {
        let compile = |p: &str| Regex::new(p).map_err(|e| format!("invalid regex {p:?}: {e}"));
        Ok(Normalizer {
            strip: self
                .strip
                .iter()
                .map(|p| compile(p))
                .collect::<Result<_, _>>()?,
            mask: self
                .mask
                .iter()
                .map(|p| compile(p))
                .collect::<Result<_, _>>()?,
            prompt: self.prompt_hint.as_deref().map(compile).transpose()?,
        })
    }

    /// Profile problems a settings form should show.
    pub fn validate(&self) -> Result<(), String> {
        if self.id.trim().is_empty() {
            return Err("profile id is empty".into());
        }
        if self.commands.iter().all(|c| c.trim().is_empty()) {
            return Err("profile has no commands".into());
        }
        self.normalizer().map(|_| ())
    }
}

/// Built-in vendor profiles.
pub fn builtin_profiles() -> Vec<VendorProfile> {
    let more = Some("--More--".to_string());
    vec![
        VendorProfile {
            id: "cisco-ios".into(),
            name: "Cisco IOS / IOS-XE".into(),
            pre_commands: s(&["terminal length 0", "terminal width 0"]),
            commands: s(&["show running-config"]),
            strip: s(&[
                r"^! Last configuration change at",
                r"^! NVRAM config last updated at",
                r"^! No configuration change since last restart",
                r"^ntp clock-period",
                r"^Building configuration",
                r"^Current configuration\s*:",
            ]),
            prompt_hint: Some(CISCO_PROMPT.into()),
            paging_hint: more.clone(),
            notes: "Use `show running-config view full` on IOS-XE with role-based views.".into(),
            ..Default::default()
        },
        VendorProfile {
            id: "cisco-nxos".into(),
            name: "Cisco NX-OS".into(),
            pre_commands: s(&["terminal length 0"]),
            commands: s(&["show running-config"]),
            strip: s(&[
                r"^!Time:",
                r"^!Running configuration last done at:",
                r"^!Command: show running-config",
                r"^ntp clock-period",
            ]),
            prompt_hint: Some(CISCO_PROMPT.into()),
            paging_hint: more.clone(),
            ..Default::default()
        },
        VendorProfile {
            id: "cisco-asa".into(),
            name: "Cisco ASA".into(),
            pre_commands: s(&["terminal pager 0"]),
            commands: s(&["show running-config"]),
            strip: s(&[
                r"^: Saved",
                r"^: Written by",
                r"^Cryptochecksum:",
                r"^ntp clock-period",
                r"^: [A-Z][a-z]{2} \d+ \d{4}",
            ]),
            prompt_hint: Some(CISCO_PROMPT.into()),
            paging_hint: Some("<--- More --->".into()),
            notes: "`more system:running-config` shows keys in clear text.".into(),
            ..Default::default()
        },
        VendorProfile {
            id: "arista-eos".into(),
            name: "Arista EOS".into(),
            pre_commands: s(&["terminal length 0"]),
            commands: s(&["show running-config"]),
            strip: s(&[
                r"^! Command: show running-config",
                r"^! Startup-config last modified at",
                r"^! Time:",
                r"^ntp clock-period",
            ]),
            prompt_hint: Some(CISCO_PROMPT.into()),
            paging_hint: more.clone(),
            ..Default::default()
        },
        VendorProfile {
            id: "junos-set".into(),
            name: "Juniper Junos (set)".into(),
            pre_commands: s(&["set cli screen-length 0"]),
            commands: s(&["show configuration | display set | no-more"]),
            strip: s(&[
                r"^## Last commit:",
                r"^## Last changed:",
                r"^\{(?:master|backup|primary|secondary|linecard)[^}]*\}$",
            ]),
            prompt_hint: Some(r"^[\w.\-]+@[\w.\-]+[>#]\s*(?:show\b.*)?$".into()),
            paging_hint: Some("---(more".into()),
            ..Default::default()
        },
        VendorProfile {
            id: "junos".into(),
            name: "Juniper Junos (hierarchical)".into(),
            pre_commands: s(&["set cli screen-length 0"]),
            commands: s(&["show configuration | no-more"]),
            strip: s(&[
                r"^## Last commit:",
                r"^## Last changed:",
                r"^\{(?:master|backup|primary|secondary|linecard)[^}]*\}$",
            ]),
            prompt_hint: Some(r"^[\w.\-]+@[\w.\-]+[>#]\s*(?:show\b.*)?$".into()),
            paging_hint: Some("---(more".into()),
            ..Default::default()
        },
        VendorProfile {
            id: "routeros".into(),
            name: "MikroTik RouterOS".into(),
            commands: s(&["/export terse"]),
            strip: s(&[r"^# \S+ \d{2}:\d{2}:\d{2} by RouterOS"]),
            notes: "No paging on exec channels. RouterOS 7 hides secrets unless \
                    `/export terse show-sensitive` is used."
                .into(),
            ..Default::default()
        },
        VendorProfile {
            id: "fortios".into(),
            name: "Fortinet FortiOS".into(),
            commands: s(&["show"]),
            strip: s(&[r"^#config-version=", r"^#conf_file_ver="]),
            mask: s(&[r"ENC [A-Za-z0-9+/=]+"]),
            prompt_hint: Some(r"^[\w.\-]+(?: \([\w.\-]+\))? [#$]\s*(?:show\b.*)?$".into()),
            paging_hint: more.clone(),
            notes: "`show full-configuration` is very large; `show` lists non-defaults. \
                    Encrypted secrets are re-salted on every read and are masked."
                .into(),
            ..Default::default()
        },
        VendorProfile {
            id: "procurve".into(),
            name: "HP / Aruba ProCurve".into(),
            pre_commands: s(&["no page"]),
            commands: s(&["show running-config"]),
            strip: s(&[r"^Running configuration:\s*$"]),
            prompt_hint: Some(CISCO_PROMPT.into()),
            paging_hint: Some("-- MORE --".into()),
            ..Default::default()
        },
        VendorProfile {
            id: "huawei-vrp".into(),
            name: "Huawei VRP".into(),
            pre_commands: s(&["screen-length 0 temporary"]),
            commands: s(&["display current-configuration"]),
            strip: s(&[r"^!Last configuration was (?:updated|saved) at", r"^!Time:"]),
            prompt_hint: Some(r"^[<\[][\w.\-]+[>\]]\s*(?:display\b.*)?$".into()),
            paging_hint: Some("---- More ----".into()),
            ..Default::default()
        },
    ]
}

/// Compiled cleanup rules of a profile.
#[derive(Debug, Clone)]
pub struct Normalizer {
    strip: Vec<Regex>,
    mask: Vec<Regex>,
    prompt: Option<Regex>,
}

static MORE: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r"(?i)<?-{2,}\s*\(?more\b[^\n]*?(?:\)|-{2,}>?|%\)?)(?:,\s*next page:.*?control-c)?")
        .ok()
});

const MAX_COL: usize = 1 << 16;

/// Emulate one terminal line at a time: CR, BS, CSI D/C/G/K; other control
/// characters and escapes are dropped. CRLF is a plain newline.
fn emulate(raw: &str) -> Vec<String> {
    let mut lines = Vec::new();
    let mut buf: Vec<char> = Vec::new();
    let mut cur = 0usize;
    let chars: Vec<char> = raw.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        match c {
            '\n' => {
                lines.push(buf.iter().collect());
                buf.clear();
                cur = 0;
            }
            '\r' => {
                if chars.get(i + 1) != Some(&'\n') {
                    cur = 0;
                }
            }
            '\u{8}' => cur = cur.saturating_sub(1),
            '\u{1b}' => {
                match chars.get(i + 1) {
                    Some('[') => {
                        let mut j = i + 2;
                        let mut param = String::new();
                        while j < chars.len()
                            && (chars[j].is_ascii_digit() || matches!(chars[j], ';' | '?'))
                        {
                            param.push(chars[j]);
                            j += 1;
                        }
                        while j < chars.len() && (' '..='/').contains(&chars[j]) {
                            j += 1;
                        }
                        let n = param
                            .split(';')
                            .next()
                            .and_then(|p| p.parse::<usize>().ok());
                        match chars.get(j) {
                            Some('D') => cur = cur.saturating_sub(n.unwrap_or(1).max(1)),
                            Some('C') => cur = (cur + n.unwrap_or(1).max(1)).min(MAX_COL),
                            Some('G') => cur = n.unwrap_or(1).saturating_sub(1).min(MAX_COL),
                            Some('K') => match n.unwrap_or(0) {
                                0 => buf.truncate(cur.min(buf.len())),
                                1 => {
                                    for ch in buf.iter_mut().take(cur) {
                                        *ch = ' ';
                                    }
                                }
                                _ => buf.clear(),
                            },
                            _ => {}
                        }
                        i = j;
                    }
                    Some(']') => {
                        // OSC: until BEL or ESC \.
                        let mut j = i + 2;
                        while j < chars.len() && chars[j] != '\u{7}' {
                            if chars[j] == '\u{1b}' && chars.get(j + 1) == Some(&'\\') {
                                j += 1;
                                break;
                            }
                            j += 1;
                        }
                        i = j;
                    }
                    Some(_) => i += 1,
                    None => {}
                }
            }
            c if c.is_control() && c != '\t' => {}
            c => {
                if cur < buf.len() {
                    buf[cur] = c;
                } else {
                    while buf.len() < cur {
                        buf.push(' ');
                    }
                    buf.push(c);
                }
                cur = (cur + 1).min(MAX_COL);
            }
        }
        i += 1;
    }
    if !buf.is_empty() {
        lines.push(buf.iter().collect());
    }
    lines
}

impl Normalizer {
    pub fn normalize(&self, raw: &str) -> String {
        let mut out: Vec<String> = Vec::new();
        for line in emulate(raw) {
            let mut l = line.trim_end().to_string();
            if let Some(re) = MORE.as_ref()
                && re.is_match(&l)
            {
                l = re.replace_all(&l, "").trim_end().to_string();
                if l.trim().is_empty() {
                    continue;
                }
                // The pager prompt sat before the line's real text.
                if l.starts_with(' ') && l.trim_start().len() < l.len() {
                    let lead = l.len() - l.trim_start().len();
                    if lead > 8 {
                        l = l.trim_start().to_string();
                    }
                }
            }
            if self.prompt.as_ref().is_some_and(|p| p.is_match(&l)) {
                continue;
            }
            if self.strip.iter().any(|r| r.is_match(&l)) {
                continue;
            }
            for m in &self.mask {
                l = m.replace_all(&l, "<masked>").into_owned();
            }
            out.push(l);
        }
        let start = out.iter().position(|l| !l.trim().is_empty());
        let end = out.iter().rposition(|l| !l.trim().is_empty());
        match (start, end) {
            (Some(s), Some(e)) => {
                let mut text = out[s..=e].join("\n");
                text.push('\n');
                text
            }
            _ => String::new(),
        }
    }
}

/// Normalise `raw` with `profile`'s rules.
pub fn normalize(profile: &VendorProfile, raw: &str) -> Result<String, String> {
    Ok(profile.normalizer()?.normalize(raw))
}

// --------------------------------------------------------------- inventory

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Device {
    pub id: String,
    pub name: String,
    /// Saved facterm session used to connect.
    pub session_id: String,
    pub vendor_profile_id: String,
    pub enabled: bool,
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(tag = "kind", content = "n", rename_all = "snake_case")]
pub enum Retention {
    #[default]
    KeepAll,
    /// Keep the newest N stored versions (at least 1).
    KeepLast(usize),
}

/// Persisted settings (`confbackup.json`): user profiles, devices, retention.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BackupConfig {
    pub version: u32,
    /// User-defined profiles; an id equal to a built-in overrides it.
    pub profiles: Vec<VendorProfile>,
    pub devices: Vec<Device>,
    pub retention: Retention,
}

impl Default for BackupConfig {
    fn default() -> Self {
        BackupConfig {
            version: Self::VERSION,
            profiles: Vec::new(),
            devices: Vec::new(),
            retention: Retention::KeepAll,
        }
    }
}

impl Versioned for BackupConfig {
    const VERSION: u32 = 1;
    fn version(&self) -> u32 {
        self.version
    }
}

impl BackupConfig {
    pub const FILE: &'static str = "confbackup";

    /// User profile first, then built-in.
    pub fn profile(&self, id: &str) -> Option<VendorProfile> {
        self.profiles
            .iter()
            .find(|p| p.id == id)
            .cloned()
            .or_else(|| builtin_profiles().into_iter().find(|p| p.id == id))
    }

    /// Built-ins (minus overridden ones) followed by user profiles.
    pub fn all_profiles(&self) -> Vec<VendorProfile> {
        let mut v: Vec<VendorProfile> = builtin_profiles()
            .into_iter()
            .filter(|b| !self.profiles.iter().any(|p| p.id == b.id))
            .collect();
        v.extend(self.profiles.iter().cloned());
        v
    }

    pub fn upsert_profile(&mut self, p: VendorProfile) -> Result<(), String> {
        p.validate()?;
        match self.profiles.iter_mut().find(|x| x.id == p.id) {
            Some(slot) => *slot = p,
            None => self.profiles.push(p),
        }
        Ok(())
    }

    pub fn remove_profile(&mut self, id: &str) -> Option<VendorProfile> {
        let i = self.profiles.iter().position(|p| p.id == id)?;
        Some(self.profiles.remove(i))
    }

    pub fn device(&self, id: &str) -> Option<&Device> {
        self.devices.iter().find(|d| d.id == id)
    }

    pub fn upsert_device(&mut self, d: Device) {
        match self.devices.iter_mut().find(|x| x.id == d.id) {
            Some(slot) => *slot = d,
            None => self.devices.push(d),
        }
    }

    pub fn remove_device(&mut self, id: &str) -> Option<Device> {
        let i = self.devices.iter().position(|d| d.id == id)?;
        Some(self.devices.remove(i))
    }
}

// ------------------------------------------------------------------- store

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct VersionEntry {
    /// File name in the device folder (`YYYYMMDDTHHMMSSZ.cfg`).
    pub file: String,
    /// Unix seconds of the capture (for unchanged entries: the last check).
    pub at: i64,
    /// SHA-256 (hex) of the normalised text.
    pub sha256: String,
    pub size: u64,
    /// `true`: this check stored a new file. `false`: same as `file`.
    pub changed: bool,
    /// Checks folded into this entry (unchanged streaks).
    pub checks: u32,
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Failure {
    pub at: i64,
    pub error: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Index {
    pub version: u32,
    pub device_id: String,
    pub device_name: String,
    /// Oldest first.
    pub versions: Vec<VersionEntry>,
    pub last_checked: Option<i64>,
    pub last_success: Option<i64>,
    pub last_failure: Option<Failure>,
    pub consecutive_failures: u32,
}

impl Default for Index {
    fn default() -> Self {
        Index {
            version: 1,
            device_id: String::new(),
            device_name: String::new(),
            versions: Vec::new(),
            last_checked: None,
            last_success: None,
            last_failure: None,
            consecutive_failures: 0,
        }
    }
}

impl Index {
    /// Entries that own a stored file, oldest first.
    pub fn stored(&self) -> impl Iterator<Item = &VersionEntry> {
        self.versions.iter().filter(|v| v.changed)
    }

    pub fn latest_stored(&self) -> Option<&VersionEntry> {
        self.versions.iter().rev().find(|v| v.changed)
    }

    pub fn has_file(&self, file: &str) -> bool {
        self.versions.iter().any(|v| v.changed && v.file == file)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveResult {
    pub version: VersionEntry,
    pub changed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SearchQuery {
    /// Case-insensitive substring.
    Text(String),
    Regex(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub device_id: String,
    pub version: String,
    /// 1-based.
    pub line_no: usize,
    pub line: String,
}

/// Maximum hits returned by [`BackupStore::search`].
pub const MAX_HITS: usize = 10_000;

fn unix_secs(t: SystemTime) -> i64 {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs() as i64,
        Err(e) => -(e.duration().as_secs() as i64),
    }
}

/// `YYYYMMDDTHHMMSSZ`.
pub fn stamp(secs: i64) -> String {
    let (d, t) = civil(secs);
    format!("{}T{}Z", d.replace('-', ""), t.replace(':', ""))
}

fn sha256_hex(b: &[u8]) -> String {
    Sha256::digest(b)
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect()
}

const RESERVED: &[&str] = &[
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8",
    "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

/// Folder name for a device id: `[A-Za-z0-9._-]`, no leading dot, at most
/// 64 characters plus an 8-hex hash suffix when anything had to change (so
/// distinct ids never share a folder).
pub fn safe_dir_name(id: &str) -> Result<String, String> {
    if id.trim().is_empty() {
        return Err("empty device id".into());
    }
    let mut name: String = id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '_'
            }
        })
        .take(64)
        .collect();
    if name.starts_with('.') {
        name.replace_range(..1, "_");
    }
    let stem = name.split('.').next().unwrap_or("").to_ascii_lowercase();
    if RESERVED.contains(&stem.as_str()) {
        // Windows reserves `NUL`, `CON.txt`, `nul.txt-1234`…: anything whose
        // part before the first dot is a device name.
        name.insert(0, '_');
    }
    if name != id || name.ends_with('.') {
        let h = sha256_hex(id.as_bytes());
        name = format!("{}-{}", name.trim_end_matches('.'), &h[..8]);
    }
    Ok(name)
}

/// Version names must be plain `.cfg` file names.
fn safe_file(file: &str) -> bool {
    !file.is_empty()
        && file.ends_with(".cfg")
        && !file.starts_with('.')
        && file
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

#[derive(Debug, Clone)]
pub struct BackupStore {
    root: PathBuf,
    pub retention: Retention,
}

impl BackupStore {
    pub fn new(root: PathBuf, retention: Retention) -> BackupStore {
        BackupStore { root, retention }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn device_dir(&self, device_id: &str) -> anyhow::Result<PathBuf> {
        Ok(self
            .root
            .join(safe_dir_name(device_id).map_err(|e| anyhow!(e))?))
    }

    /// The device's index; a default one when nothing was stored yet. A
    /// corrupt index is an error (never silently overwritten).
    pub fn load_index(&self, device_id: &str) -> anyhow::Result<Index> {
        let path = self.device_dir(device_id)?.join("index.json");
        match std::fs::read(&path) {
            Ok(b) => serde_json::from_slice(&b)
                .with_context(|| format!("corrupt backup index {}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Index {
                device_id: device_id.to_string(),
                ..Index::default()
            }),
            Err(e) => Err(anyhow!("reading {}: {e}", path.display())),
        }
    }

    fn write_index(&self, dir: &Path, idx: &Index) -> anyhow::Result<()> {
        write_atomic(&dir.join("index.json"), &serde_json::to_vec_pretty(idx)?)
    }

    /// Normalise and store `raw_output`. A new version file is written only
    /// when the normalised hash differs from the latest stored version.
    pub fn save(
        &self,
        device: &Device,
        profile: &VendorProfile,
        raw_output: &str,
        at: SystemTime,
    ) -> anyhow::Result<SaveResult> {
        let text = normalize(profile, raw_output).map_err(|e| anyhow!(e))?;
        if text.trim().is_empty() {
            bail!("the configuration is empty after normalisation");
        }
        let dir = self.device_dir(&device.id)?;
        std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
        let mut idx = self.load_index(&device.id)?;
        idx.device_id = device.id.clone();
        idx.device_name = device.name.clone();
        let secs = unix_secs(at);
        let sha = sha256_hex(text.as_bytes());
        idx.last_checked = Some(secs);
        idx.last_success = Some(secs);
        idx.consecutive_failures = 0;

        let latest = idx.latest_stored().cloned();
        let result = match latest {
            Some(l) if l.sha256 == sha && dir.join(&l.file).exists() => {
                let entry = match idx.versions.last_mut() {
                    Some(last) if !last.changed && last.file == l.file => {
                        last.at = secs;
                        last.checks = last.checks.saturating_add(1);
                        last.clone()
                    }
                    _ => {
                        let e = VersionEntry {
                            file: l.file.clone(),
                            at: secs,
                            sha256: sha,
                            size: l.size,
                            changed: false,
                            checks: 1,
                            note: "checked, unchanged".into(),
                        };
                        idx.versions.push(e.clone());
                        e
                    }
                };
                SaveResult {
                    version: entry,
                    changed: false,
                }
            }
            prev => {
                let mut file = format!("{}.cfg", stamp(secs));
                let mut n = 1;
                while dir.join(&file).exists() || idx.versions.iter().any(|v| v.file == file) {
                    file = format!("{}-{n}.cfg", stamp(secs));
                    n += 1;
                }
                write_atomic(&dir.join(&file), text.as_bytes())?;
                let e = VersionEntry {
                    file,
                    at: secs,
                    sha256: sha,
                    size: text.len() as u64,
                    changed: true,
                    checks: 1,
                    note: if prev.is_none() {
                        "first backup".into()
                    } else {
                        "configuration changed".into()
                    },
                };
                idx.versions.push(e.clone());
                SaveResult {
                    version: e,
                    changed: true,
                }
            }
        };
        self.apply_retention(&dir, &mut idx);
        self.write_index(&dir, &idx)?;
        Ok(result)
    }

    /// Record a failed backup attempt.
    pub fn record_failure(
        &self,
        device: &Device,
        error: &str,
        at: SystemTime,
    ) -> anyhow::Result<()> {
        let dir = self.device_dir(&device.id)?;
        std::fs::create_dir_all(&dir)?;
        let mut idx = self.load_index(&device.id)?;
        idx.device_id = device.id.clone();
        idx.device_name = device.name.clone();
        let secs = unix_secs(at);
        idx.last_checked = Some(secs);
        idx.last_failure = Some(Failure {
            at: secs,
            error: error.chars().take(2000).collect(),
        });
        idx.consecutive_failures = idx.consecutive_failures.saturating_add(1);
        self.write_index(&dir, &idx)
    }

    fn apply_retention(&self, dir: &Path, idx: &mut Index) {
        let Retention::KeepLast(n) = self.retention else {
            return;
        };
        let n = n.max(1);
        let stored: Vec<String> = idx.stored().map(|v| v.file.clone()).collect();
        if stored.len() <= n {
            return;
        }
        let drop: Vec<String> = stored[..stored.len() - n].to_vec();
        for f in &drop {
            if safe_file(f) {
                let _ = std::fs::remove_file(dir.join(f));
            }
        }
        idx.versions.retain(|v| !drop.contains(&v.file));
    }

    /// Stored versions (with files) of a device, oldest first.
    pub fn versions(&self, device_id: &str) -> anyhow::Result<Vec<VersionEntry>> {
        Ok(self.load_index(device_id)?.stored().cloned().collect())
    }

    /// Text of a stored version; `version` must be listed in the index.
    pub fn read(&self, device_id: &str, version: &str) -> anyhow::Result<String> {
        let idx = self.load_index(device_id)?;
        if !safe_file(version) || !idx.has_file(version) {
            bail!("unknown version {version:?} for device {device_id:?}");
        }
        let path = self.device_dir(device_id)?.join(version);
        std::fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))
    }

    /// Latest stored version and its text.
    pub fn latest(&self, device_id: &str) -> anyhow::Result<Option<(VersionEntry, String)>> {
        let idx = self.load_index(device_id)?;
        match idx.latest_stored() {
            Some(v) => Ok(Some((v.clone(), self.read(device_id, &v.file)?))),
            None => Ok(None),
        }
    }

    /// Unified diff from version `a` to `b` with `context` lines.
    pub fn diff(
        &self,
        device_id: &str,
        a: &str,
        b: &str,
        context: usize,
    ) -> anyhow::Result<String> {
        let ta = self.read(device_id, a)?;
        let tb = self.read(device_id, b)?;
        Ok(textdiff::unified(&ta, &tb, a, b, context))
    }

    /// Ids of devices that have an index under the root.
    pub fn device_ids(&self) -> anyhow::Result<Vec<String>> {
        let mut out = Vec::new();
        let rd = match std::fs::read_dir(&self.root) {
            Ok(r) => r,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(out),
            Err(e) => return Err(e.into()),
        };
        for entry in rd.flatten() {
            let p = entry.path().join("index.json");
            if let Ok(b) = std::fs::read(&p)
                && let Ok(idx) = serde_json::from_slice::<Index>(&b)
                && !idx.device_id.is_empty()
                && self.device_dir(&idx.device_id).ok() == Some(entry.path())
            {
                out.push(idx.device_id);
            }
        }
        out.sort();
        Ok(out)
    }

    /// Search stored configs (all versions, or only the latest per device).
    pub fn search(&self, query: &SearchQuery, latest_only: bool) -> anyhow::Result<Vec<Hit>> {
        let matcher: Box<dyn Fn(&str) -> bool> = match query {
            SearchQuery::Text(t) => {
                let t = t.to_lowercase();
                if t.is_empty() {
                    bail!("empty search");
                }
                Box::new(move |l: &str| l.to_lowercase().contains(&t))
            }
            SearchQuery::Regex(r) => {
                let re = Regex::new(r).map_err(|e| anyhow!("invalid regex: {e}"))?;
                Box::new(move |l: &str| re.is_match(l))
            }
        };
        let mut hits = Vec::new();
        for id in self.device_ids()? {
            let idx = self.load_index(&id)?;
            let files: Vec<String> = if latest_only {
                idx.latest_stored()
                    .map(|v| v.file.clone())
                    .into_iter()
                    .collect()
            } else {
                idx.stored().map(|v| v.file.clone()).collect()
            };
            for f in files {
                let Ok(text) = self.read(&id, &f) else {
                    continue;
                };
                for (i, line) in text.lines().enumerate() {
                    if matcher(line) {
                        hits.push(Hit {
                            device_id: id.clone(),
                            version: f.clone(),
                            line_no: i + 1,
                            line: line.to_string(),
                        });
                        if hits.len() >= MAX_HITS {
                            return Ok(hits);
                        }
                    }
                }
            }
        }
        Ok(hits)
    }

    /// Copy a stored version to `dest` (atomically).
    pub fn export(&self, device_id: &str, version: &str, dest: &Path) -> anyhow::Result<()> {
        let text = self.read(device_id, version)?;
        write_atomic(dest, text.as_bytes())
    }

    /// Status of each device.
    pub fn report(&self, devices: &[Device]) -> Report {
        let rows = devices
            .iter()
            .map(|d| {
                let idx = self.load_index(&d.id);
                let (idx, err) = match idx {
                    Ok(i) => (i, None),
                    Err(e) => (Index::default(), Some(e.to_string())),
                };
                ReportRow {
                    device_id: d.id.clone(),
                    name: d.name.clone(),
                    enabled: d.enabled,
                    versions: idx.stored().count(),
                    last_success: idx.last_success,
                    last_change: idx.latest_stored().map(|v| v.at),
                    last_failure: idx.last_failure.as_ref().map(|f| f.at),
                    last_error: err.or_else(|| {
                        idx.last_failure
                            .as_ref()
                            .filter(|_| idx.consecutive_failures > 0)
                            .map(|f| f.error.clone())
                    }),
                    consecutive_failures: idx.consecutive_failures,
                }
            })
            .collect();
        Report { rows }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportRow {
    pub device_id: String,
    pub name: String,
    pub enabled: bool,
    pub versions: usize,
    pub last_success: Option<i64>,
    pub last_change: Option<i64>,
    pub last_failure: Option<i64>,
    /// Set while the device is failing (or its index is unreadable).
    pub last_error: Option<String>,
    pub consecutive_failures: u32,
}

impl ReportRow {
    pub fn status(&self) -> &'static str {
        if !self.enabled {
            "disabled"
        } else if self.last_error.is_some() {
            "failing"
        } else if self.last_success.is_none() {
            "never"
        } else {
            "ok"
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub rows: Vec<ReportRow>,
}

fn ts(v: Option<i64>) -> String {
    v.map(|s| {
        let (d, t) = civil(s);
        format!("{d} {t}")
    })
    .unwrap_or_default()
}

fn csv_cell(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

impl Report {
    const HEADERS: [&'static str; 8] = [
        "device",
        "name",
        "status",
        "versions",
        "last_success",
        "last_change",
        "last_failure",
        "error",
    ];

    fn cells(r: &ReportRow) -> [String; 8] {
        [
            r.device_id.clone(),
            r.name.clone(),
            r.status().to_string(),
            r.versions.to_string(),
            ts(r.last_success),
            ts(r.last_change),
            ts(r.last_failure),
            r.last_error.clone().unwrap_or_default().replace('\n', " "),
        ]
    }

    pub fn to_csv(&self) -> String {
        let mut out = Self::HEADERS.join(",");
        out.push('\n');
        for r in &self.rows {
            let c: Vec<String> = Self::cells(r).iter().map(|c| csv_cell(c)).collect();
            out.push_str(&c.join(","));
            out.push('\n');
        }
        out
    }

    /// Aligned plain-text table (times in UTC).
    pub fn to_text(&self) -> String {
        let rows: Vec<[String; 8]> = self.rows.iter().map(Self::cells).collect();
        let mut w = Self::HEADERS.map(|h| h.len());
        for r in &rows {
            for (i, c) in r.iter().enumerate() {
                w[i] = w[i].max(c.chars().count());
            }
        }
        let mut out = String::new();
        let line = |cells: Vec<&str>, out: &mut String| {
            let s: Vec<String> = cells
                .iter()
                .enumerate()
                .map(|(i, c)| format!("{c:<width$}", width = w[i]))
                .collect();
            out.push_str(s.join("  ").trim_end());
            out.push('\n');
        };
        line(Self::HEADERS.to_vec(), &mut out);
        for r in &rows {
            line(r.iter().map(String::as_str).collect(), &mut out);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn t(s: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(s)
    }

    fn prof(id: &str) -> VendorProfile {
        builtin_profiles().into_iter().find(|p| p.id == id).unwrap()
    }

    fn dev(id: &str) -> Device {
        Device {
            id: id.into(),
            name: format!("name {id}"),
            session_id: "s".into(),
            vendor_profile_id: "cisco-ios".into(),
            enabled: true,
            tags: vec![],
        }
    }

    const IOS: &str = "Building configuration...\r\n\r\nCurrent configuration : 1234 bytes\r\n!\r\n! Last configuration change at 10:11:12 UTC Mon Jan 1 2024 by admin\r\n! NVRAM config last updated at 10:11:13 UTC Mon Jan 1 2024 by admin\r\n!\r\nversion 15.2   \r\nhostname R1\r\n!\r\ninterface GigabitEthernet0/0\r\n ip address 10.0.0.1 255.255.255.0\r\n --More-- \u{8}\u{8}\u{8}\u{8}\u{8}\u{8}\u{8}\u{8}\u{8}\u{8}          \u{8}\u{8}\u{8}\u{8}\u{8}\u{8}\u{8}\u{8}\u{8}\u{8} no shutdown\r\n!\r\nntp clock-period 17179869\r\nend\r\nR1#\r\n";

    #[test]
    fn normalises_ios() {
        let n = normalize(&prof("cisco-ios"), IOS).unwrap();
        assert_eq!(
            n,
            "!\n!\nversion 15.2\nhostname R1\n!\ninterface GigabitEthernet0/0\n ip address 10.0.0.1 255.255.255.0\n no shutdown\n!\nend\n"
        );
        // Same config, different volatile lines → same text.
        let later = IOS
            .replace("10:11:12 UTC Mon Jan 1", "09:00:00 UTC Tue Feb 6")
            .replace("17179869", "17180000")
            .replace("1234 bytes", "1240 bytes");
        assert_eq!(normalize(&prof("cisco-ios"), &later).unwrap(), n);
    }

    #[test]
    fn normalises_other_vendors() {
        let nx = "!Command: show running-config\n!Running configuration last done at: Mon Jan  1 10:00:00 2024\n!Time: Mon Jan  1 10:05:00 2024\n\nversion 9.3(8) Bios:version\nhostname N9K\n";
        assert_eq!(
            normalize(&prof("cisco-nxos"), nx).unwrap(),
            "version 9.3(8) Bios:version\nhostname N9K\n"
        );
        let junos = "## Last commit: 2024-01-01 10:00:00 UTC by admin\n{master:0}\nset version 21.4R3\nset system host-name ex1\n";
        assert_eq!(
            normalize(&prof("junos-set"), junos).unwrap(),
            "set version 21.4R3\nset system host-name ex1\n"
        );
        let ros = "# jan/02/2024 12:34:56 by RouterOS 6.49.10\n# software id = ABCD-1234\n/interface bridge add name=br0\n";
        let ros7 = "# 2024-01-02 12:34:56 by RouterOS 7.13\n# software id = ABCD-1234\n/interface bridge add name=br0\n";
        let a = normalize(&prof("routeros"), ros).unwrap();
        assert_eq!(
            a,
            "# software id = ABCD-1234\n/interface bridge add name=br0\n"
        );
        assert_eq!(normalize(&prof("routeros"), ros7).unwrap(), a);
        let fgt1 = "#config-version=FGT60E-6.4.5-FW-build1828-210217:opmode=0:vdom=0:user=admin\n#conf_file_ver=123456\nconfig system admin\n    edit \"admin\"\n        set password ENC SH2abc+/=\n    next\nend\n";
        let fgt2 = fgt1
            .replace("user=admin", "user=bob")
            .replace("123456", "999")
            .replace("SH2abc+/=", "SH2zzz");
        let f = normalize(&prof("fortios"), fgt1).unwrap();
        assert!(f.contains("set password <masked>"), "{f}");
        assert!(!f.contains("config-version"));
        assert_eq!(normalize(&prof("fortios"), &fgt2).unwrap(), f);
        // Huawei pager erased with cursor-left.
        let vrp = "!Software Version V200R019C10SPC500\n!Last configuration was updated at 2024-01-01 10:00:00+00:00\n#\nsysname SW1\n  ---- More ----\u{1b}[42D                                          \u{1b}[42D ip address 10.0.0.1 24\n#\n<SW1>\n";
        assert_eq!(
            normalize(&prof("huawei-vrp"), vrp).unwrap(),
            "!Software Version V200R019C10SPC500\n#\nsysname SW1\n ip address 10.0.0.1 24\n#\n"
        );
        let asa = ": Saved\n:\n: Serial Number: JAD123\n: Hardware:   ASA5506\n: Written by enable_15 at 10:00:00.000 UTC Mon Jan 1 2024\nASA Version 9.8(2)\nCryptochecksum:abcd 1234\nhostname fw1\n<--- More --->\n              \nend\n";
        let n = normalize(&prof("cisco-asa"), asa).unwrap();
        assert!(!n.contains("Saved") && !n.contains("Written") && !n.contains("Crypto"));
        assert!(!n.contains("More"));
        assert!(n.contains("ASA Version 9.8(2)\nhostname fw1\n"));
        let hp = "Running configuration:\n\n; J9772A Configuration Editor; Created on release #YA.16.02.0012\nhostname \"SW\"\n-- MORE --, next page: Space, next line: Enter, quit: Control-C\u{1b}[2K\rvlan 1\n";
        assert_eq!(
            normalize(&prof("procurve"), hp).unwrap(),
            "; J9772A Configuration Editor; Created on release #YA.16.02.0012\nhostname \"SW\"\nvlan 1\n"
        );
        let ansi = "\u{1b}[1mhostname X\u{1b}[0m\u{1b}]0;title\u{7}\n";
        assert_eq!(
            normalize(&VendorProfile::custom("c", "c", &["x"]), ansi).unwrap(),
            "hostname X\n"
        );
        for p in builtin_profiles() {
            p.validate().unwrap();
        }
        assert!(VendorProfile::linux_template().validate().is_ok());
    }

    #[test]
    fn changed_vs_unchanged_and_index() {
        let dir = tempfile::tempdir().unwrap();
        let store = BackupStore::new(dir.path().to_path_buf(), Retention::KeepAll);
        let d = dev("r1");
        let p = prof("cisco-ios");
        let r1 = store.save(&d, &p, IOS, t(1_704_103_200)).unwrap();
        assert!(r1.changed);
        assert_eq!(r1.version.file, "20240101T100000Z.cfg");
        let later = IOS.replace("10:11:12", "11:00:00");
        let r2 = store.save(&d, &p, &later, t(1_704_106_800)).unwrap();
        assert!(!r2.changed);
        assert_eq!(r2.version.file, r1.version.file);
        let r3 = store.save(&d, &p, &later, t(1_704_110_400)).unwrap();
        assert!(!r3.changed);
        let idx = store.load_index("r1").unwrap();
        assert_eq!(idx.versions.len(), 2);
        assert_eq!(idx.versions[1].checks, 2);
        assert_eq!(idx.versions[1].at, 1_704_110_400);
        assert_eq!(idx.last_checked, Some(1_704_110_400));

        let changed = IOS.replace("hostname R1", "hostname R1-new");
        let r4 = store.save(&d, &p, &changed, t(1_704_114_000)).unwrap();
        assert!(r4.changed);
        assert_eq!(store.versions("r1").unwrap().len(), 2);
        let diff = store
            .diff("r1", &r1.version.file, &r4.version.file, 1)
            .unwrap();
        assert!(diff.contains("-hostname R1\n+hostname R1-new\n"), "{diff}");
        assert!(diff.starts_with(&format!("--- {}\n", r1.version.file)));
        // Same-second change gets a suffixed file name.
        let r5 = store
            .save(&d, &p, &IOS.replace("R1", "R2"), t(1_704_114_000))
            .unwrap();
        assert_eq!(r5.version.file, "20240101T130000Z-1.cfg");
        // No temp files left behind.
        let dd = store.device_dir("r1").unwrap();
        for e in std::fs::read_dir(&dd).unwrap() {
            let n = e.unwrap().file_name().to_string_lossy().to_string();
            assert!(!n.ends_with(".tmp"), "{n}");
        }
        assert!(store.save(&d, &p, "\r\n  \n", t(5)).is_err());
    }

    #[test]
    fn retention_keep_last() {
        let dir = tempfile::tempdir().unwrap();
        let store = BackupStore::new(dir.path().to_path_buf(), Retention::KeepLast(2));
        let d = dev("sw");
        let p = VendorProfile::custom("c", "c", &["x"]);
        for i in 0..5u64 {
            store
                .save(&d, &p, &format!("cfg {i}\n"), t(1000 + i * 60))
                .unwrap();
            store
                .save(&d, &p, &format!("cfg {i}\n"), t(1010 + i * 60))
                .unwrap();
        }
        let v = store.versions("sw").unwrap();
        assert_eq!(v.len(), 2);
        assert_eq!(store.read("sw", &v[1].file).unwrap(), "cfg 4\n");
        let files = std::fs::read_dir(store.device_dir("sw").unwrap())
            .unwrap()
            .filter(|e| {
                e.as_ref()
                    .map(|e| e.file_name().to_string_lossy().ends_with(".cfg"))
                    .unwrap_or(false)
            })
            .count();
        assert_eq!(files, 2);
        let idx = store.load_index("sw").unwrap();
        assert!(
            idx.versions
                .iter()
                .all(|e| v.iter().any(|x| x.file == e.file))
        );
    }

    #[test]
    fn search_export_report() {
        let dir = tempfile::tempdir().unwrap();
        let store = BackupStore::new(dir.path().join("b"), Retention::KeepAll);
        let p = VendorProfile::custom("c", "c", &["x"]);
        let (a, b) = (dev("a"), dev("b"));
        store
            .save(&a, &p, "hostname A\nsnmp-server community old RO\n", t(100))
            .unwrap();
        store
            .save(&a, &p, "hostname A\nsnmp-server community new RO\n", t(200))
            .unwrap();
        store
            .save(&b, &p, "hostname B\nntp server 1.1.1.1\n", t(150))
            .unwrap();
        let all = store
            .search(&SearchQuery::Text("SNMP-SERVER".into()), false)
            .unwrap();
        assert_eq!(all.len(), 2);
        let latest = store
            .search(&SearchQuery::Text("snmp-server".into()), true)
            .unwrap();
        assert_eq!(latest.len(), 1);
        assert_eq!(latest[0].line, "snmp-server community new RO");
        assert_eq!(latest[0].line_no, 2);
        let re = store
            .search(&SearchQuery::Regex(r"^hostname [AB]$".into()), true)
            .unwrap();
        assert_eq!(re.len(), 2);
        assert!(store.search(&SearchQuery::Regex("(".into()), true).is_err());

        let v = store.versions("a").unwrap();
        let dest = dir.path().join("out.cfg");
        store.export("a", &v[0].file, &dest).unwrap();
        assert_eq!(
            std::fs::read_to_string(&dest).unwrap(),
            "hostname A\nsnmp-server community old RO\n"
        );
        assert!(store.export("a", "../b/index.json", &dest).is_err());
        assert!(store.read("a", "nope.cfg").is_err());

        let c = dev("c");
        store.record_failure(&c, "auth failed", t(300)).unwrap();
        let mut off = dev("z");
        off.enabled = false;
        let r = store.report(&[a, b, c, off]);
        assert_eq!(r.rows[0].versions, 2);
        assert_eq!(r.rows[0].last_change, Some(200));
        assert_eq!(r.rows[0].status(), "ok");
        assert_eq!(r.rows[2].status(), "failing");
        assert_eq!(r.rows[3].status(), "disabled");
        let csv = r.to_csv();
        assert!(csv.starts_with("device,name,status,versions,"));
        assert!(
            csv.contains("c,name c,failing,0,,,1970-01-01 00:05:00,auth failed\n"),
            "{csv}"
        );
        assert_eq!(r.to_text().lines().count(), 5);
        assert_eq!(store.device_ids().unwrap(), ["a", "b", "c"]);
    }

    #[test]
    fn hostile_device_ids() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        let store = BackupStore::new(root.clone(), Retention::KeepAll);
        let p = VendorProfile::custom("c", "c", &["x"]);
        let ids = [
            "../escape",
            "..",
            ".",
            "/etc/passwd",
            "a/b",
            "a_b",
            "C:\\Windows",
            "con",
            "NUL.txt",
            "x\0y",
            "émoji 🚀",
            &"long".repeat(100),
        ];
        let mut dirs = Vec::new();
        for id in ids {
            let d = store.device_dir(id).unwrap();
            assert_eq!(d.parent(), Some(root.as_path()), "{id}");
            let name = d.file_name().unwrap().to_string_lossy().to_string();
            assert!(
                !name.starts_with('.') && !name.contains(['/', '\\']),
                "{name}"
            );
            assert!(name.len() <= 73);
            dirs.push(name);
            store.save(&dev(id), &p, "cfg\n", t(1)).unwrap();
        }
        let mut uniq = dirs.clone();
        uniq.sort();
        uniq.dedup();
        assert_eq!(uniq.len(), dirs.len(), "{dirs:?}");
        assert!(safe_dir_name("").is_err());
        assert!(store.device_dir("  ").is_err());
        assert_eq!(safe_dir_name("core-sw01.lan").unwrap(), "core-sw01.lan");
        for id in ["con", "NUL.txt", "Com1.cfg", "aux"] {
            let n = safe_dir_name(id).unwrap();
            let stem = n.split('.').next().unwrap().to_ascii_lowercase();
            assert!(!RESERVED.contains(&stem.as_str()), "{n}");
        }
        // Nothing was written outside the root.
        assert!(!dir.path().join("escape").exists());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn config_profiles_and_serde() {
        let mut c = BackupConfig::default();
        assert_eq!(
            c.profile("cisco-ios").unwrap().commands,
            ["show running-config"]
        );
        let mut custom = prof("cisco-ios");
        custom.commands = vec!["show running-config all".into()];
        c.upsert_profile(custom).unwrap();
        assert_eq!(
            c.profile("cisco-ios").unwrap().commands,
            ["show running-config all"]
        );
        assert_eq!(c.all_profiles().len(), builtin_profiles().len());
        let mut bad = VendorProfile::custom("bad", "bad", &["x"]);
        bad.strip = vec!["(".into()];
        assert!(c.upsert_profile(bad).is_err());
        assert!(
            c.upsert_profile(VendorProfile::custom("e", "e", &[]))
                .is_err()
        );
        c.upsert_device(dev("r1"));
        c.retention = Retention::KeepLast(10);
        let json = serde_json::to_string(&c).unwrap();
        let back: BackupConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(back, c);
        assert!(c.remove_device("r1").is_some());
    }

    #[test]
    fn corrupt_index_is_not_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let store = BackupStore::new(dir.path().to_path_buf(), Retention::KeepAll);
        let dd = store.device_dir("r").unwrap();
        std::fs::create_dir_all(&dd).unwrap();
        std::fs::write(dd.join("index.json"), b"{not json").unwrap();
        let p = VendorProfile::custom("c", "c", &["x"]);
        assert!(store.save(&dev("r"), &p, "cfg\n", t(1)).is_err());
        assert_eq!(std::fs::read(dd.join("index.json")).unwrap(), b"{not json");
        let r = store.report(&[dev("r")]);
        assert_eq!(r.rows[0].status(), "failing");
    }

    #[test]
    fn emulator_does_not_panic() {
        for s in [
            "\u{1b}",
            "\u{1b}[",
            "\u{1b}[99999999999999999999D",
            "\u{1b}[65535Cx",
            "\u{1b}]no end",
            "\r\r\n\u{8}\u{8}",
            "\u{1b}[2K\u{1b}[1K\u{1b}[K",
        ] {
            let _ = emulate(s);
        }
        assert_eq!(stamp(0), "19700101T000000Z");
    }
}
