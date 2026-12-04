//! Remmina profile import (`*.remmina`, plus `remmina.pref` to recover
//! saved passwords).
//!
//! Format facts, checked against the Remmina sources
//! (<https://gitlab.com/Remmina/Remmina>, `master`, December 2026) and GLib:
//!
//! * A profile is a GLib key file (`glib/gkeyfile.c`): `[group]` lines,
//!   `key=value` lines (spaces before `=` and after it are dropped), `#`
//!   comments, escapes `\s \n \t \r \\` in values. A repeated key keeps the
//!   last value (`g_hash_table_replace`); a repeated group continues the
//!   first one. Keys like `name[fr]` are translations and are ignored.
//! * Settings live in the `[remmina]` group; Remmina refuses a file without
//!   a `name` key (`remmina_file_load`). Integers and booleans are read with
//!   `remmina_file_get_int`: empty is the default, a value starting with
//!   `t` is true, anything else goes through `atoi`.
//! * `protocol` is the plugin name: `SSH`, `SFTP`, `RDP`, `VNC`, `VNCI`
//!   (incoming VNC), `WWW` (its `server` holds the URL), `SPICE`, `X2GO`,
//!   `EXEC`…
//! * `server` is `host`, `host:port` or `[v6]:port`; an address with
//!   several colons and no brackets is an IPv6 address
//!   (`remmina_public_get_server_port_old`). VNC adds 5900 to a port below
//!   100 (display number; `start_direct_tunnel(gp, 5900, TRUE)`).
//! * SSH: `username`, `ssh_auth` 0 password, 1 identity file
//!   (`ssh_privatekey`), 2 agent, 3 public key (automatic), 4 Kerberos,
//!   5 keyboard-interactive (`remmina_ssh_plugin.c`, `ssh_auth[]`);
//!   `ssh_passphrase`, `ssh_proxycommand`, `ssh_compression`.
//! * SSH tunnel for any protocol (`remmina_ssh.c`, `remmina_protocol_widget.c`):
//!   `ssh_tunnel_enabled`, `ssh_tunnel_server` (`host[:port]`, empty means
//!   the profile's own server on port 22), `ssh_tunnel_username`,
//!   `ssh_tunnel_auth` (same numbers as `ssh_auth`), `ssh_tunnel_privatekey`,
//!   `ssh_tunnel_password`, `ssh_tunnel_passphrase`, `ssh_tunnel_loopback`
//!   (forward to 127.0.0.1 on the SSH server). Profiles older than 1.4 use
//!   `ssh_enabled`, `ssh_server`, `ssh_username`, `ssh_auth`,
//!   `ssh_privatekey`, `ssh_password`, `ssh_loopback`; they are upgraded the
//!   way `upgrade_sshkeys_202001` does.
//! * RDP (`plugins/rdp/rdp_plugin.c`): `username`, `domain`,
//!   `resolution_mode` (0 custom, 1 client size, 2 initial window size;
//!   missing: custom when `resolution_width`/`resolution_height` are set),
//!   old `resolution=WxH`, `colordepth` (99 automatic, 0/63–66 RemoteFX/GFX
//!   32 bpp, 32/24/16/15/8), `gateway_server`, `drive` (older `sharefolder`),
//!   `shareprinter`, `disableclipboard`, `sound` (`off`, `local`, `remote`),
//!   `cert_ignore`, `console`.
//! * VNC (`plugins/vnc/vnc_plugin.c`): `username`, `password`, `viewonly`.
//! * Passwords (`remmina_file.c`, `remmina_crypt.c`): a setting of type
//!   password, plus `ssh_tunnel_password`, `ssh_tunnel_passphrase` and
//!   `ssh_password`, holds `.` when it is in the desktop keyring, is empty
//!   when not saved, and is otherwise `base64(3DES-EDE3-CBC(value))`, the
//!   value padded with NUL bytes to the next multiple of 8 (always at least
//!   one). Key and IV come from `secret` in the `[remmina_pref]` group of
//!   `remmina.pref`: base64 of 32 bytes, the first 24 the key, the last 8
//!   the IV.
//!
//! Groups are `/`-separated paths (`remmina_file_manager_add_group`).

use super::framework::{
    Candidate, Confidence, ImportFile, Issue, Parsed, SecretState, SessionImporter,
};
use crate::library::normalize_folder;
use crate::profile::{
    ForwardKind, PortForward, ProxyConfig, ProxyKind, RdpProfile, SessionKind, SessionProfile,
    SshAuth, SshProfile, VncProfile, WebProfile,
};
use crate::secrets::Secret;
use std::collections::{BTreeMap, BTreeSet, HashMap};

pub struct RemminaImporter;

/// Remmina's default local port for SSH tunnels (`DEFAULT_SSHTUNNEL_PORT`).
const FIRST_FORWARD_PORT: u16 = 4732;

impl SessionImporter for RemminaImporter {
    fn id(&self) -> &'static str {
        "remmina"
    }
    fn name(&self) -> &'static str {
        "Remmina"
    }
    fn extensions(&self) -> &'static [&'static str] {
        &["remmina"]
    }
    fn hint(&self) -> &'static str {
        "Choose the Remmina profile folder (~/.local/share/remmina) or .remmina files. \
         Add ~/.config/remmina/remmina.pref to recover saved passwords."
    }
    fn detect(&self, file: &ImportFile) -> Confidence {
        let (text, _) = file.text();
        let has_group = |g: &str| text.lines().any(|l| l.trim() == g);
        if file.file_name().eq_ignore_ascii_case("remmina.pref") {
            return if has_group("[remmina_pref]") {
                Confidence::Yes
            } else {
                Confidence::Maybe
            };
        }
        if has_group("[remmina]") {
            Confidence::Yes
        } else if file.extension() == "remmina" {
            Confidence::Maybe
        } else {
            Confidence::No
        }
    }
    fn parse(&self, files: &[ImportFile]) -> Parsed {
        parse_files(files)
    }
}

// ---------------------------------------------------------------- key file

/// A GLib key file: groups in file order, keys in file order, last value wins.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct KeyFile {
    pub groups: Vec<(String, Vec<(String, String)>)>,
}

impl KeyFile {
    pub fn group(&self, name: &str) -> Option<&[(String, String)]> {
        self.groups
            .iter()
            .find(|(g, _)| g == name)
            .map(|(_, k)| k.as_slice())
    }
    pub fn get(&self, group: &str, key: &str) -> Option<&str> {
        self.group(group)?
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }
}

/// Parses a key file like GLib, but keeps going past bad lines; their
/// 1-based numbers are returned.
pub fn parse_keyfile(text: &str) -> (KeyFile, Vec<usize>) {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut kf = KeyFile::default();
    let mut bad = Vec::new();
    let mut current: Option<usize> = None;
    for (n, raw) in text.split('\n').enumerate() {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        let line = line.trim_start();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') {
            match line.rfind(']') {
                Some(end) if end > 1 => {
                    let name = &line[1..end];
                    let idx = match kf.groups.iter().position(|(g, _)| g == name) {
                        Some(i) => i,
                        None => {
                            kf.groups.push((name.to_string(), Vec::new()));
                            kf.groups.len() - 1
                        }
                    };
                    current = Some(idx);
                }
                _ => bad.push(n + 1),
            }
            continue;
        }
        let (Some((k, v)), Some(g)) = (line.split_once('='), current) else {
            bad.push(n + 1);
            continue;
        };
        let key = k.trim_end();
        if key.is_empty() {
            bad.push(n + 1);
            continue;
        }
        let value = unescape(v.trim_start());
        if let Some((_, keys)) = kf.groups.get_mut(g) {
            match keys.iter_mut().find(|(kk, _)| kk == key) {
                Some(slot) => slot.1 = value,
                None => keys.push((key.to_string(), value)),
            }
        }
    }
    (kf, bad)
}

/// GLib string escapes; unknown ones are kept as written.
pub fn unescape(v: &str) -> String {
    let mut out = String::with_capacity(v.len());
    let mut it = v.chars();
    while let Some(c) = it.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match it.next() {
            Some('s') => out.push(' '),
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('\\') => out.push('\\'),
            Some(o) => {
                out.push('\\');
                out.push(o);
            }
            None => out.push('\\'),
        }
    }
    out
}

// ---------------------------------------------------------------- secrets

/// The 32-byte `secret` of `remmina.pref`, if valid.
pub fn pref_secret(kf: &KeyFile) -> Option<Vec<u8>> {
    use base64::Engine;
    let s = kf.get("remmina_pref", "secret")?.trim();
    let b = base64::engine::general_purpose::STANDARD
        .decode(s)
        .or_else(|_| base64::engine::general_purpose::STANDARD_NO_PAD.decode(s))
        .ok()?;
    (b.len() >= 32).then_some(b)
}

/// Decrypts a saved Remmina password (see the module notes). `None` when the
/// value cannot be what Remmina wrote with this secret.
pub fn decrypt_password(secret: &[u8], value: &str) -> Option<String> {
    use base64::Engine;
    use cbc::cipher::{BlockModeDecrypt, KeyIvInit, block_padding::NoPadding};
    let data = base64::engine::general_purpose::STANDARD
        .decode(value.trim())
        .ok()?;
    if data.is_empty() || !data.len().is_multiple_of(8) {
        return None;
    }
    let key = secret.get(..24)?;
    let iv = secret.get(24..32)?;
    let plain = cbc::Decryptor::<des::TdesEde3>::new_from_slices(key, iv)
        .ok()?
        .decrypt_padded_vec::<NoPadding>(&data)
        .ok()?;
    let nul = plain.iter().position(|&b| b == 0)?;
    let (text, pad) = plain.split_at(nul);
    if pad.iter().any(|&b| b != 0) || pad.len() > 8 {
        return None;
    }
    let s = String::from_utf8(text.to_vec()).ok()?;
    if s.is_empty() || s.chars().any(char::is_control) {
        return None;
    }
    Some(s)
}

/// Keys whose value must never be shown.
fn is_secret_key(k: &str) -> bool {
    let k = k.to_ascii_lowercase();
    ["password", "passphrase", "secret", "pin", "token"]
        .iter()
        .any(|w| k.contains(w))
}

// ---------------------------------------------------------------- profile settings

/// One profile's `[remmina]` settings; remembers which keys were used.
struct Settings {
    vals: BTreeMap<String, String>,
    used: BTreeSet<String>,
}

impl Settings {
    fn raw(&mut self, k: &str) -> Option<String> {
        self.used.insert(k.to_string());
        self.vals.get(k).cloned()
    }
    /// Non-empty value.
    fn s(&mut self, k: &str) -> Option<String> {
        self.raw(k).filter(|v| !v.is_empty())
    }
    fn s_or(&mut self, k: &str) -> String {
        self.s(k).unwrap_or_default()
    }
    /// `remmina_file_get_int`.
    fn int(&mut self, k: &str) -> Option<i64> {
        let v = self.s(k)?;
        Some(if v.starts_with('t') { 1 } else { atoi(&v) })
    }
    fn flag(&mut self, k: &str) -> bool {
        self.int(k).unwrap_or(0) != 0
    }
    fn set(&mut self, k: &str, v: Option<String>) {
        match v {
            Some(v) => {
                self.vals.insert(k.to_string(), v);
            }
            None => {
                self.vals.remove(k);
            }
        }
    }
    /// `name = value` lines for everything not used.
    fn leftovers(&self) -> Vec<String> {
        const UI_STATE: [&str; 9] = [
            "window_width",
            "window_height",
            "window_maximize",
            "toolbar_opacity",
            "scale",
            "last_success",
            "viewmode",
            "keyboard_grab",
            "disablepasswordstoring",
        ];
        self.vals
            .iter()
            .filter(|(k, v)| {
                !self.used.contains(*k)
                    && !k.contains('[')
                    && !UI_STATE.contains(&k.as_str())
                    && !v.is_empty()
                    && v.as_str() != "0"
                    && v.as_str() != "false"
            })
            .map(|(k, v)| {
                if is_secret_key(k) {
                    format!("{k} (value hidden, not imported)")
                } else {
                    format!("{k} = {v}")
                }
            })
            .collect()
    }
}

/// C `atoi`: leading spaces, sign, digits; 0 when there are none.
fn atoi(s: &str) -> i64 {
    let s = s.trim_start();
    let (neg, rest) = match s.as_bytes().first() {
        Some(b'-') => (true, &s[1..]),
        Some(b'+') => (false, &s[1..]),
        _ => (false, s),
    };
    let mut n: i64 = 0;
    for b in rest.bytes().take_while(u8::is_ascii_digit) {
        n = n.saturating_mul(10).saturating_add(i64::from(b - b'0'));
    }
    if neg { -n } else { n }
}

/// `upgrade_sshkeys_202001`: settings of Remmina before 1.4.
fn upgrade_legacy_ssh(st: &mut Settings, protocol: &str) {
    if !st.vals.contains_key("ssh_enabled") {
        return;
    }
    let enabled = st.flag("ssh_enabled");
    let is_ssh = protocol == "SSH";
    for suffix in [
        "stricthostkeycheck",
        "kex_algorithms",
        "hostkeytypes",
        "ciphers",
        "proxycommand",
        "passphrase",
        "auth",
        "privatekey",
    ] {
        let src = format!("ssh_{suffix}");
        let Some(v) = st.vals.get(&src).cloned() else {
            continue;
        };
        if enabled && !v.is_empty() {
            st.set(&format!("ssh_tunnel_{suffix}"), Some(v));
        }
        if !is_ssh {
            st.set(&src, None);
        }
    }
    if let Some(v) = st.vals.remove("ssh_loopback") {
        st.set("ssh_tunnel_loopback", Some(v));
    }
    if let Some(v) = st.vals.remove("ssh_username") {
        st.set("ssh_tunnel_username", Some(v.clone()));
        if is_ssh {
            st.set("username", Some(v));
        }
    }
    if let Some(v) = st.vals.remove("ssh_password") {
        st.set("ssh_tunnel_password", Some(v.clone()));
        if is_ssh {
            st.set("password", Some(v));
        }
    }
    if let Some(v) = st.vals.remove("ssh_server") {
        st.set("ssh_tunnel_server", Some(v));
    }
    st.set(
        "ssh_tunnel_enabled",
        Some(if enabled { "1" } else { "0" }.to_string()),
    );
    for k in ["save_ssh_server", "save_ssh_username"] {
        st.used.insert(k.to_string());
    }
}

/// `host`, `host:port`, `[v6]:port` (Remmina's own rules). The port is
/// `None` when absent; `Err` when it is not a number.
pub fn split_server(s: &str) -> (String, Result<Option<u16>, String>) {
    let s = s.trim();
    if let Some(rest) = s.strip_prefix('[') {
        return match rest.split_once(']') {
            Some((h, tail)) => (
                h.to_string(),
                match tail.strip_prefix(':') {
                    Some(p) => p.parse().map(Some).map_err(|_| p.to_string()),
                    None => Ok(None),
                },
            ),
            None => (rest.to_string(), Ok(None)),
        };
    }
    match s.split_once(':') {
        Some((h, p)) if !p.contains(':') => (
            h.to_string(),
            p.parse().map(Some).map_err(|_| p.to_string()),
        ),
        _ => (s.to_string(), Ok(None)),
    }
}

/// `ssh_auth` / `ssh_tunnel_auth` to facterm, with a note when approximate.
fn ssh_auth(n: i64, key: Option<String>) -> (SshAuth, Option<String>, Option<&'static str>) {
    match n {
        1 => (SshAuth::Key, key, None),
        2 => (SshAuth::Agent, None, None),
        3 => (
            SshAuth::Agent,
            None,
            Some(
                "Remmina used “public key (automatic)”; it was imported as SSH agent authentication.",
            ),
        ),
        4 => (
            SshAuth::Password,
            None,
            Some(
                "Remmina used Kerberos (GSSAPI), which facterm does not support; it was imported with password authentication.",
            ),
        ),
        5 => (
            SshAuth::Password,
            None,
            Some(
                "Remmina used keyboard-interactive authentication; it was imported with password authentication.",
            ),
        ),
        _ => (SshAuth::Password, None, None),
    }
}

/// `%h %p %r` (libssh/OpenSSH) to facterm's `%host %port %user`.
fn convert_proxy_command(c: &str) -> String {
    let mut out = String::new();
    let mut it = c.chars().peekable();
    while let Some(ch) = it.next() {
        if ch != '%' {
            out.push(ch);
            continue;
        }
        match it.peek() {
            Some('h') => {
                it.next();
                out.push_str("%host");
            }
            Some('p') => {
                it.next();
                out.push_str("%port");
            }
            Some('r') => {
                it.next();
                out.push_str("%user");
            }
            _ => out.push('%'),
        }
    }
    out
}

// ---------------------------------------------------------------- parse

struct Ctx {
    secret: Option<Vec<u8>>,
    issues: Vec<Issue>,
    any_encrypted: bool,
    any_keyring: bool,
    bad_decrypt: bool,
}

impl Ctx {
    /// What the source holds for one password-type value.
    fn secret_state(&mut self, value: Option<String>) -> Option<SecretState> {
        let v = value?;
        if v == "." {
            self.any_keyring = true;
            return Some(SecretState::Encrypted);
        }
        if v.starts_with('$') {
            self.any_encrypted = true;
            return Some(SecretState::Encrypted);
        }
        match &self.secret {
            Some(s) => match decrypt_password(s, &v) {
                Some(p) => Some(SecretState::Available(p)),
                None => {
                    self.bad_decrypt = true;
                    Some(SecretState::Encrypted)
                }
            },
            None => {
                self.any_encrypted = true;
                Some(SecretState::Encrypted)
            }
        }
    }
}

/// SSH tunnels shared by profiles, one helper session each.
#[derive(Default)]
struct Tunnels {
    cands: Vec<Candidate>,
    by_id: HashMap<String, usize>,
    next_port: u16,
}

pub fn parse_files(files: &[ImportFile]) -> Parsed {
    let mut ctx = Ctx {
        secret: None,
        issues: Vec::new(),
        any_encrypted: false,
        any_keyring: false,
        bad_decrypt: false,
    };
    let mut profiles = Vec::new();
    for f in files {
        let (text, _) = f.text();
        let (kf, bad) = parse_keyfile(&text);
        let is_pref = f.file_name().eq_ignore_ascii_case("remmina.pref")
            || (kf.group("remmina_pref").is_some() && kf.group("remmina").is_none());
        if is_pref {
            match pref_secret(&kf) {
                Some(s) => {
                    if ctx.secret.is_none() {
                        ctx.secret = Some(s);
                    }
                }
                None => ctx.issues.push(Issue::warning(
                    None,
                    format!(
                        "{}: no usable “secret” in it, so saved passwords cannot be recovered.",
                        f.file_name()
                    ),
                )),
            }
            continue;
        }
        profiles.push((f, kf, bad));
    }

    let mut cands: Vec<Candidate> = Vec::new();
    let mut keys_seen: BTreeSet<String> = BTreeSet::new();
    let mut tunnels = Tunnels {
        next_port: FIRST_FORWARD_PORT,
        ..Tunnels::default()
    };
    for (f, kf, bad) in profiles {
        let fname = f.file_name().to_string();
        let Some(group) = kf.group("remmina") else {
            ctx.issues.push(Issue::error(
                None,
                format!("{fname}: not a Remmina profile (no [remmina] section). It was skipped."),
            ));
            continue;
        };
        if !bad.is_empty() {
            let lines: Vec<String> = bad.iter().take(5).map(usize::to_string).collect();
            ctx.issues.push(Issue::warning(
                None,
                format!(
                    "{fname}: line(s) {} are not valid and were ignored.",
                    lines.join(", ")
                ),
            ));
        }
        let mut st = Settings {
            vals: group.iter().cloned().collect(),
            used: BTreeSet::new(),
        };
        let mut key = fname.clone();
        let mut n = 2;
        while keys_seen.contains(&key) {
            key = format!("{fname}#{n}");
            n += 1;
        }
        keys_seen.insert(key.clone());
        let Some(name) = st.s("name") else {
            ctx.issues.push(Issue::error(
                None,
                format!(
                    "{fname}: the profile has no name (Remmina ignores such files). It was skipped."
                ),
            ));
            continue;
        };
        if let Some(c) = profile(&mut ctx, &mut tunnels, &mut st, key, name, &fname) {
            cands.push(c);
        }
    }
    cands.extend(tunnels.cands);

    if ctx.any_encrypted {
        ctx.issues.push(Issue::info(
            None,
            "Saved passwords are encrypted with the key in remmina.pref (~/.config/remmina/remmina.pref). Add that file to the import to recover them.",
        ));
    }
    if ctx.bad_decrypt {
        ctx.issues.push(Issue::warning(
            None,
            "Some saved passwords could not be decrypted with the remmina.pref given (it may belong to another installation). They must be typed again.",
        ));
    }
    if ctx.any_keyring {
        ctx.issues.push(Issue::info(
            None,
            "Some passwords are kept in the desktop keyring, not in the profiles. They must be typed again.",
        ));
    }
    Parsed {
        importer: "remmina",
        candidates: cands,
        issues: ctx.issues,
    }
}

fn base_profile(name: String, folder: String, fname: &str, kind: SessionKind) -> SessionProfile {
    SessionProfile {
        name,
        folder,
        kind,
        origin: Some(format!("remmina:{fname}")),
        ..SessionProfile::default()
    }
}

fn profile(
    ctx: &mut Ctx,
    tunnels: &mut Tunnels,
    st: &mut Settings,
    key: String,
    name: String,
    fname: &str,
) -> Option<Candidate> {
    let protocol = st.s_or("protocol").to_ascii_uppercase();
    upgrade_legacy_ssh(st, &protocol);
    let folder = normalize_folder(&st.s_or("group").replace('\\', "/"));
    let server = st.s_or("server");
    let k = Some(key.as_str());
    let mut issues: Vec<Issue> = Vec::new();
    let mut secrets: Vec<(Secret, SecretState)> = Vec::new();

    let endpoint = |default: u16, display: bool, issues: &mut Vec<Issue>| {
        let (host, port) = split_server(&server);
        let port = match port {
            Ok(Some(p)) if display && p < 100 => p.saturating_add(5900),
            Ok(Some(p)) if p > 0 => p,
            Ok(_) => default,
            Err(p) => {
                issues.push(Issue::warning(
                    k,
                    format!("The port “{p}” is not a number; {default} was used."),
                ));
                default
            }
        };
        (host, port)
    };

    let kind = match protocol.as_str() {
        "SSH" | "SFTP" => {
            let (host, port) = endpoint(22, false, &mut issues);
            let auth_n = st.int("ssh_auth").unwrap_or(0);
            let (auth, key_path, note) = ssh_auth(auth_n, st.s("ssh_privatekey"));
            if let Some(n) = note {
                issues.push(Issue::info(k, n));
            }
            let pw = st.raw("password").filter(|v| !v.is_empty());
            let pass = st.raw("ssh_passphrase").filter(|v| !v.is_empty());
            match (auth, ctx.secret_state(pw)) {
                (SshAuth::Password, Some(s)) => secrets.push((Secret::Password, s)),
                (SshAuth::Password, None) => secrets.push((Secret::Password, SecretState::Prompt)),
                _ => {}
            }
            if auth == SshAuth::Key
                && let Some(s) = ctx.secret_state(pass)
            {
                secrets.push((Secret::Passphrase, s));
            }
            let proxy = st.s("ssh_proxycommand").map(|c| ProxyConfig {
                kind: ProxyKind::Command,
                command: convert_proxy_command(&c),
                ..ProxyConfig::default()
            });
            if protocol == "SFTP" {
                issues.push(Issue::info(
                    k,
                    "Remmina SFTP profile: imported as an SSH session; use its file browser for transfers.",
                ));
            }
            let mut ssh = SshProfile {
                host: host.clone(),
                port,
                username: st.s("username").unwrap_or_default(),
                auth,
                key_path,
                proxy,
                compression: st.flag("ssh_compression"),
                ..SshProfile::default()
            };
            if st.flag("ssh_tunnel_enabled") {
                if st.s("ssh_tunnel_server").is_none() {
                    // "Same server at port 22": a hop through the host itself.
                    st.used.extend(
                        st.vals
                            .keys()
                            .filter(|k| k.starts_with("ssh_tunnel_"))
                            .cloned()
                            .collect::<Vec<_>>(),
                    );
                    issues.push(Issue::info(
                        k,
                        "Remmina tunnelled this session through the same server; facterm connects directly.",
                    ));
                } else if let Some(t) =
                    tunnel(ctx, tunnels, st, &host, &folder, fname, &mut issues, k)
                {
                    ssh.jumps.push(t);
                }
            }
            SessionKind::Ssh(ssh)
        }
        "RDP" => {
            let (host, port) = endpoint(3389, false, &mut issues);
            let mut rdp = RdpProfile {
                host: host.clone(),
                port,
                username: st.s_or("username"),
                domain: st.s_or("domain"),
                gateway: st.s_or("gateway_server"),
                ..RdpProfile::default()
            };
            if let Some(r) = st.s("resolution") {
                // Before resolution_width/height: "WxH".
                if let Some((w, h)) = r.split_once('x') {
                    st.vals
                        .entry("resolution_width".into())
                        .or_insert_with(|| w.trim().to_string());
                    st.vals
                        .entry("resolution_height".into())
                        .or_insert_with(|| h.trim().to_string());
                }
            }
            let w = st.int("resolution_width").filter(|v| *v > 0);
            let h = st.int("resolution_height").filter(|v| *v > 0);
            let custom = match st.int("resolution_mode") {
                Some(0) => true,
                Some(_) => false,
                None => w.is_some() && h.is_some(),
            };
            if custom && let (Some(w), Some(h)) = (w, h) {
                rdp.width = u32::try_from(w).ok();
                rdp.height = u32::try_from(h).ok();
            }
            rdp.color_depth = match st.int("colordepth") {
                Some(d @ (8 | 15 | 16 | 24 | 32)) => u8::try_from(d).ok(),
                Some(0 | 63..=66) => Some(32),
                _ => None,
            };
            let drive = st.s("drive").or_else(|| st.s("sharefolder"));
            if let Some(d) = drive {
                rdp.drives = true;
                issues.push(Issue::info(
                    k,
                    format!("Remmina shared the local folder “{d}”; facterm redirects drives without choosing a folder."),
                ));
            }
            rdp.clipboard = !st.flag("disableclipboard");
            rdp.audio = st.s_or("sound").starts_with("local");
            rdp.ignore_certificate = st.flag("cert_ignore");
            rdp.admin = st.flag("console");
            let pw = st.raw("password").filter(|v| !v.is_empty());
            match ctx.secret_state(pw) {
                Some(s) => secrets.push((Secret::Password, s)),
                None if !rdp.username.is_empty() => {
                    secrets.push((Secret::Password, SecretState::Prompt));
                }
                None => {}
            }
            if st.flag("ssh_tunnel_enabled")
                && let Some(t) = tunnel(ctx, tunnels, st, &host, &folder, fname, &mut issues, k)
            {
                let loopback = st.flag("ssh_tunnel_loopback");
                let dest = if loopback {
                    "127.0.0.1".to_string()
                } else {
                    host.clone()
                };
                if let Some(&i) = tunnels.by_id.get(&t)
                    && let Some(tc) = tunnels.cands.get_mut(i)
                    && let SessionKind::Ssh(s) = &mut tc.profile.kind
                {
                    let local = tunnels.next_port;
                    tunnels.next_port = tunnels.next_port.saturating_add(1);
                    s.forwards.push(PortForward {
                        kind: ForwardKind::Local,
                        bind_address: "127.0.0.1".into(),
                        bind_port: local,
                        dest_host: dest.clone(),
                        dest_port: port,
                        auto_start: true,
                        label: format!("RDP {name}"),
                    });
                    tc.helper = false;
                    let tname = tc.profile.name.clone();
                    issues.push(Issue::warning(
                        k,
                        format!(
                            "Remmina reached it through an SSH tunnel. facterm RDP sessions have no tunnel setting: the SSH session “{tname}” got a port forward 127.0.0.1:{local} → {dest}:{port}. Open it first, then point this session at 127.0.0.1:{local}."
                        ),
                    ));
                }
            }
            SessionKind::Rdp(rdp)
        }
        "VNC" => {
            let (host, port) = endpoint(5900, true, &mut issues);
            let mut vnc = VncProfile {
                host: host.clone(),
                port,
                username: st.s_or("username"),
                view_only: st.flag("viewonly"),
                ..VncProfile::default()
            };
            let pw = st.raw("password").filter(|v| !v.is_empty());
            if let Some(s) = ctx.secret_state(pw) {
                secrets.push((Secret::Password, s));
            }
            if st.flag("ssh_tunnel_enabled")
                && let Some(t) = tunnel(ctx, tunnels, st, &host, &folder, fname, &mut issues, k)
            {
                if st.flag("ssh_tunnel_loopback") {
                    vnc.host = "127.0.0.1".into();
                    issues.push(Issue::info(
                        k,
                        format!("Remmina connected to 127.0.0.1 on the SSH server (server “{host}” in the profile); the host was set to 127.0.0.1."),
                    ));
                }
                vnc.ssh_tunnel = Some(t);
            }
            SessionKind::Vnc(vnc)
        }
        "WWW" => {
            let url = server.trim().to_string();
            SessionKind::Web(WebProfile { url })
        }
        other => {
            let label = match other {
                "VNCI" => "VNC (incoming)".to_string(),
                "" => "unknown".to_string(),
                o => o.to_string(),
            };
            let (host, port) = split_server(&server);
            let port = match other {
                "VNCI" => st.int("listenport").and_then(|p| u16::try_from(p).ok()),
                _ => port.ok().flatten(),
            }
            .unwrap_or(0);
            issues.push(Issue::warning(
                k,
                format!(
                    "facterm cannot open {label} sessions; it was kept as an unsupported session."
                ),
            ));
            SessionKind::Unsupported {
                kind_name: label,
                host,
                port,
                username: st.s_or("username"),
            }
        }
    };
    let mut c = Candidate::new(key, base_profile(name, folder, fname, kind));
    c.secrets = secrets;
    c.unsupported = st.leftovers();
    ctx.issues.extend(issues);
    Some(c)
}

/// Creates or reuses the helper SSH session for a profile's tunnel; returns
/// its candidate key.
#[allow(clippy::too_many_arguments)]
fn tunnel(
    ctx: &mut Ctx,
    tunnels: &mut Tunnels,
    st: &mut Settings,
    own_host: &str,
    folder: &str,
    fname: &str,
    issues: &mut Vec<Issue>,
    k: Option<&str>,
) -> Option<String> {
    let server = st.s("ssh_tunnel_server");
    let (host, port) = match &server {
        Some(s) => {
            let (h, p) = split_server(s);
            let p = match p {
                Ok(Some(p)) if p > 0 => p,
                Ok(_) => 22,
                Err(bad) => {
                    issues.push(Issue::warning(
                        k,
                        format!("The SSH tunnel port “{bad}” is not a number; 22 was used."),
                    ));
                    22
                }
            };
            (h, p)
        }
        None => (own_host.to_string(), 22),
    };
    let user = st.s_or("ssh_tunnel_username");
    let (auth, key_path, note) = ssh_auth(
        st.int("ssh_tunnel_auth").unwrap_or(0),
        st.s("ssh_tunnel_privatekey"),
    );
    let pw = st.raw("ssh_tunnel_password").filter(|v| !v.is_empty());
    let pass = st.raw("ssh_tunnel_passphrase").filter(|v| !v.is_empty());
    st.used.insert("ssh_tunnel_loopback".into());
    if host.trim().is_empty() {
        issues.push(Issue::warning(
            k,
            "The SSH tunnel has no server; the session was imported without it.",
        ));
        return None;
    }
    let id = format!(
        "ssh-tunnel:{user}@{host}:{port}:{auth:?}:{}",
        key_path.as_deref().unwrap_or("")
    );
    if let Some(&i) = tunnels.by_id.get(&id) {
        return tunnels.cands.get(i).map(|c| c.key.clone());
    }
    let disp = if host.contains(':') {
        format!("[{host}]")
    } else {
        host.clone()
    };
    let name = if user.is_empty() {
        format!("{disp} (SSH tunnel)")
    } else {
        format!("{user}@{disp} (SSH tunnel)")
    };
    let mut c = Candidate::new(
        id.clone(),
        base_profile(
            name,
            folder.to_string(),
            fname,
            SessionKind::Ssh(SshProfile {
                host,
                port,
                username: user,
                auth,
                key_path,
                ..SshProfile::default()
            }),
        ),
    );
    if let Some(n) = note {
        issues.push(Issue::info(Some(&id), n));
    }
    match (auth, ctx.secret_state(pw)) {
        (SshAuth::Password, Some(s)) => c.secrets.push((Secret::Password, s)),
        (SshAuth::Password, None) => c.secrets.push((Secret::Password, SecretState::Prompt)),
        _ => {}
    }
    if auth == SshAuth::Key
        && let Some(s) = ctx.secret_state(pass)
    {
        c.secrets.push((Secret::Passphrase, s));
    }
    c.helper = true;
    tunnels.by_id.insert(id.clone(), tunnels.cands.len());
    tunnels.cands.push(c);
    Some(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyfile_rules() {
        let (kf, bad) = parse_keyfile(
            "\u{feff}# c\r\n[remmina]\r\nname = a\\sb\\\\c\\q\r\nname=last\r\n  server=h\njunk\n[other]\nx=1\n[remmina]\nz=2\n",
        );
        assert_eq!(kf.get("remmina", "name"), Some("last"));
        assert_eq!(kf.get("remmina", "server"), Some("h"));
        assert_eq!(kf.get("remmina", "z"), Some("2"), "groups merge");
        assert_eq!(bad, vec![6]);
        assert_eq!(unescape("a\\sb\\\\c\\q\\"), "a b\\c\\q\\");
    }

    #[test]
    fn servers() {
        assert_eq!(split_server("h:2222").0, "h");
        assert_eq!(split_server("h:2222").1, Ok(Some(2222)));
        assert_eq!(split_server("[2001:db8::1]:3390").1, Ok(Some(3390)));
        assert_eq!(split_server("2001:db8::1").0, "2001:db8::1");
        assert_eq!(split_server("2001:db8::1").1, Ok(None));
        assert!(split_server("h:x").1.is_err());
        assert_eq!(split_server("[broken").0, "broken");
    }

    #[test]
    fn atoi_like_c() {
        assert_eq!(atoi(" 12ab"), 12);
        assert_eq!(atoi("-3"), -3);
        assert_eq!(atoi("x"), 0);
        assert_eq!(atoi("99999999999999999999999"), i64::MAX);
    }

    #[test]
    fn proxy_command_tokens() {
        assert_eq!(
            convert_proxy_command("nc -X 5 %h %p %r %% %"),
            "nc -X 5 %host %port %user %% %"
        );
    }

    #[test]
    fn decrypt_rejects_garbage() {
        let secret = [7u8; 32];
        assert_eq!(decrypt_password(&secret, "not base64!"), None);
        assert_eq!(decrypt_password(&secret, "AAAA"), None);
        assert_eq!(decrypt_password(&secret[..10], "AAAAAAAAAAA="), None);
    }
}
