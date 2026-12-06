//! RDP through the system's client.
//!
//! | OS      | client                                   | how                                    |
//! |---------|------------------------------------------|----------------------------------------|
//! | Windows | `mstsc.exe`                              | generated `.rdp` file                  |
//! | macOS   | Windows App / Microsoft Remote Desktop   | `open -a <app> file.rdp`               |
//! | any     | FreeRDP (`xfreerdp3`, `xfreerdp`, `wlfreerdp`, `sdl-freerdp`…) | command-line arguments |
//! | Linux   | Remmina                                  | `remmina -c file.rdp`                  |
//!
//! Passwords never go on a command line or into a file. FreeRDP gets the
//! password on its standard input (`/from-stdin`); mstsc, the macOS app
//! and Remmina ask the user themselves (or use credentials they saved).
//!
//! `.rdp` files are written to a fresh private directory (0700, file 0600
//! on Unix) that is removed when the [`Launched`] handle is dropped.

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use facterm_core::profile::RdpProfile;
use parking_lot::Mutex;

/// Prefix of the private directories holding generated `.rdp` files.
const TEMP_PREFIX: &str = "facterm-rdp-";
/// How long the macOS app gets to read the file after `open` returns.
const MAC_FILE_GRACE: Duration = Duration::from_secs(60);
/// Bytes of client output kept for error display.
const TAIL_BYTES: usize = 16 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RdpClientKind {
    /// Windows Remote Desktop Connection.
    Mstsc,
    /// A macOS app opened with `open -a`: Microsoft "Windows App" or the
    /// older "Microsoft Remote Desktop" (bundle id `com.microsoft.rdc.macos`).
    MacApp,
    /// FreeRDP; `major` is 2 or 3 (they differ in the gateway option).
    FreeRdp {
        major: u32,
    },
    Remmina,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RdpClient {
    pub kind: RdpClientKind,
    /// Display name ("FreeRDP 3.10.3 (xfreerdp3)", "Windows App"…).
    pub name: String,
    /// The executable, or the `.app` bundle for [`RdpClientKind::MacApp`].
    pub program: PathBuf,
    pub version: Option<String>,
}

/// What to install when no client is found, for this OS.
pub fn install_hint() -> &'static str {
    if cfg!(windows) {
        "Remote Desktop Connection (mstsc.exe) was not found; it ships with Windows"
    } else if cfg!(target_os = "macos") {
        "Install \"Windows App\" from the Mac App Store (or FreeRDP with Homebrew)"
    } else {
        "Install FreeRDP (package freerdp3-x11 / freerdp3-wayland, or freerdp2-x11) or Remmina"
    }
}

// ---------------------------------------------------------------------------
// .rdp file
// ---------------------------------------------------------------------------

/// Value safe to put on one `.rdp` line.
fn one_line(s: &str) -> String {
    s.chars().filter(|c| *c != '\r' && *c != '\n').collect()
}

fn host_port(host: &str, port: u16) -> String {
    let host = one_line(host.trim());
    if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

/// A `.rdp` file for mstsc / Windows App / Remmina. Never contains a password.
///
/// Keys and values as documented by Microsoft, "Supported RDP properties"
/// (<https://learn.microsoft.com/en-us/azure/virtual-desktop/rdp-properties>):
/// `username:s:`, `domain:s:`, `screen mode id:i:` (1 windowed, 2 full
/// screen), `desktopwidth:i:` / `desktopheight:i:` (200..=8192),
/// `dynamic resolution:i:`, `redirectclipboard:i:`, `drivestoredirect:s:`
/// (`*` = all drives, empty = none), `audiomode:i:` (0 play locally,
/// 2 don't play), `authentication level:i:` (0 connect without warning,
/// 2 warn and let the user choose), `promptcredentialonce:i:`.
///
/// Not on that page but long-standing Remote Desktop Connection keys (the
/// ones mstsc itself writes when saving a connection, from the older
/// "RDP settings for Remote Desktop Services" reference): `full address:s:`,
/// `session bpp:i:`, `gatewayhostname:s:`, `gatewayusagemethod:i:`
/// (1 = always use the gateway), `gatewayprofileusagemethod:i:` (1 = use
/// the explicit settings), `administrative session:i:`.
///
/// `prompt for credentials:i:` is deliberately not written: forcing a prompt
/// would ignore credentials the user saved in the client, and without a
/// stored password every client asks anyway.
pub fn rdp_file(p: &RdpProfile) -> String {
    let mut lines: Vec<String> = vec![format!("full address:s:{}", host_port(&p.host, p.port))];
    let user = one_line(p.username.trim());
    let domain = one_line(p.domain.trim());
    if !user.is_empty() {
        if domain.is_empty() || user.contains('\\') || user.contains('@') {
            lines.push(format!("username:s:{user}"));
        } else {
            lines.push(format!("username:s:{domain}\\{user}"));
        }
    }
    if !domain.is_empty() {
        lines.push(format!("domain:s:{domain}"));
    }
    lines.push(format!(
        "screen mode id:i:{}",
        if p.fullscreen { 2 } else { 1 }
    ));
    match (p.width, p.height) {
        (Some(w), Some(h)) => {
            lines.push(format!("desktopwidth:i:{}", w.clamp(200, 8192)));
            lines.push(format!("desktopheight:i:{}", h.clamp(200, 8192)));
            lines.push("dynamic resolution:i:0".into());
        }
        _ => lines.push("dynamic resolution:i:1".into()),
    }
    if let Some(bpp) = p.color_depth {
        lines.push(format!("session bpp:i:{bpp}"));
    }
    let gateway = one_line(p.gateway.trim());
    if !gateway.is_empty() {
        lines.push(format!("gatewayhostname:s:{gateway}"));
        lines.push("gatewayusagemethod:i:1".into());
        lines.push("gatewayprofileusagemethod:i:1".into());
        lines.push("promptcredentialonce:i:1".into());
    }
    lines.push(format!("redirectclipboard:i:{}", u8::from(p.clipboard)));
    lines.push(format!(
        "drivestoredirect:s:{}",
        if p.drives { "*" } else { "" }
    ));
    lines.push(format!("audiomode:i:{}", if p.audio { 0 } else { 2 }));
    if p.admin {
        lines.push("administrative session:i:1".into());
    }
    lines.push(format!(
        "authentication level:i:{}",
        if p.ignore_certificate { 0 } else { 2 }
    ));
    let mut out = lines.join("\r\n");
    out.push_str("\r\n");
    out
}

/// UTF-16LE with a byte-order mark, the encoding mstsc itself saves in.
pub fn utf16le_with_bom(s: &str) -> Vec<u8> {
    let mut out = vec![0xff, 0xfe];
    for u in s.encode_utf16() {
        out.extend_from_slice(&u.to_le_bytes());
    }
    out
}

// ---------------------------------------------------------------------------
// FreeRDP
// ---------------------------------------------------------------------------

/// `(major, minor, patch)` from FreeRDP's `/version` output,
/// "This is FreeRDP version 3.10.3 (…)" (`freerdp_client_print_version`).
pub fn parse_freerdp_version(output: &str) -> Option<(u32, u32, u32)> {
    let rest = &output[output.find("FreeRDP version ")? + "FreeRDP version ".len()..];
    let token: &str = rest.split_whitespace().next()?;
    let mut parts = token.split(['.', '-', '+']);
    let num = |s: Option<&str>| -> Option<u32> {
        let s = s?;
        let digits: String = s.chars().take_while(char::is_ascii_digit).collect();
        digits.parse().ok()
    };
    let major = num(parts.next())?;
    let minor = num(parts.next()).unwrap_or(0);
    let patch = num(parts.next()).unwrap_or(0);
    Some((major, minor, patch))
}

/// FreeRDP arguments (no program name, never a password).
///
/// Verified against FreeRDP's option table (`client/common/cmdline.h`,
/// branches `stable-2.0` and `master`) and parser (`cmdline.c`):
/// * `/v:<server>[:port]`, `/u:`, `/d:`, `/size:<w>x<h>`, `/f`, `/bpp:`,
///   `/dynamic-resolution`, `/admin`, `/sound`, `/clipboard` / `-clipboard`:
///   same in 2.x and 3.x.
/// * `/cert:ignore` and `/cert:tofu` exist in both; the old `/cert-ignore`
///   is deprecated in 2.x and only compiled into 3.x with
///   `WITH_FREERDP_DEPRECATED_COMMANDLINE`, so it is not used.
///   Without `ignore_certificate` we pass `/cert:tofu`: FreeRDP refuses
///   (does not prompt for) an unknown certificate when credentials come
///   from stdin, so trust-on-first-use is the only way a self-signed host
///   works; a certificate that later changes is still refused.
/// * `/drive:<name>,<path>`; `%` is FreeRDP's token for the home directory
///   (`freerdp_path_valid` / `name_from_path`, both versions).
/// * Gateway: 2.x `/g:<host>[:port]`; 3.x `/gateway:g:<host>[:port]` (the
///   old `/g:` is deprecated there).
/// * `/from-stdin`: read missing credentials from stdin when the server
///   asks (`:force` would ask up front); in both versions.
pub fn freerdp_args(p: &RdpProfile, major: u32, password_on_stdin: bool) -> Vec<String> {
    let mut a = vec![format!("/v:{}", host_port(&p.host, p.port))];
    let user = p.username.trim();
    if !user.is_empty() {
        a.push(format!("/u:{user}"));
    }
    let domain = p.domain.trim();
    if !domain.is_empty() {
        a.push(format!("/d:{domain}"));
    }
    if p.fullscreen {
        a.push("/f".into());
    }
    match (p.width, p.height) {
        (Some(w), Some(h)) => a.push(format!("/size:{w}x{h}")),
        _ => a.push("/dynamic-resolution".into()),
    }
    if let Some(bpp) = p.color_depth {
        a.push(format!("/bpp:{bpp}"));
    }
    let gateway = p.gateway.trim();
    if !gateway.is_empty() {
        if major >= 3 {
            a.push(format!("/gateway:g:{gateway}"));
        } else {
            a.push(format!("/g:{gateway}"));
        }
    }
    if p.admin {
        a.push("/admin".into());
    }
    a.push(if p.clipboard {
        "/clipboard".into()
    } else {
        "-clipboard".into()
    });
    if p.drives {
        a.push("/drive:home,%".into());
    }
    if p.audio {
        a.push("/sound".into());
    }
    a.push(if p.ignore_certificate {
        "/cert:ignore".into()
    } else {
        "/cert:tofu".into()
    });
    if password_on_stdin {
        a.push("/from-stdin".into());
    }
    a
}

/// What FreeRDP reads on stdin with `/from-stdin`.
///
/// Its console prompt (`client_cli_authenticate_raw` in 3.x,
/// `client_cli_authenticate` in 2.x, `client/common/client.c`) asks, in
/// order, for the user name and the domain only when they are unset, then
/// for the password. The user name is always given with `/u:`; the domain
/// only when the profile has one, so an empty domain line comes first
/// otherwise.
pub fn freerdp_stdin(p: &RdpProfile, password: &str) -> String {
    let mut s = String::new();
    if p.domain.trim().is_empty() {
        s.push('\n');
    }
    s.push_str(password);
    s.push('\n');
    s
}

/// Whether the password can be handed to FreeRDP (it needs a user name, or
/// the first stdin line would be taken as one).
fn freerdp_can_take_password(p: &RdpProfile) -> bool {
    !p.username.trim().is_empty()
}

// ---------------------------------------------------------------------------
// Detection
// ---------------------------------------------------------------------------

fn find_in_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(name))
        .find(|p| p.is_file())
}

/// Run a short command (with a deadline) and return its stdout + stderr.
fn quick_output(program: &Path, args: &[&str], timeout: Duration) -> Option<String> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .ok()?;
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    let mut text = String::new();
    if let Some(mut o) = child.stdout.take() {
        let _ = o.read_to_string(&mut text);
    }
    if let Some(mut e) = child.stderr.take() {
        let _ = e.read_to_string(&mut text);
    }
    Some(text)
}

/// FreeRDP binaries in order of preference.
const FREERDP_BINARIES: [&str; 7] = [
    "xfreerdp3",
    "xfreerdp",
    "wlfreerdp3",
    "wlfreerdp",
    "sdl-freerdp3",
    "sdl-freerdp",
    "sdl-freerdp2",
];

fn detect_freerdp(binary: &str) -> Option<RdpClient> {
    let program = find_in_path(binary)?;
    let out = quick_output(&program, &["/version"], Duration::from_secs(3));
    let parsed = out.as_deref().and_then(parse_freerdp_version);
    // Unknown output: binaries named *3 are FreeRDP 3, the rest assumed 2.
    let major = parsed.map_or(if binary.ends_with('3') { 3 } else { 2 }, |v| v.0);
    let version = parsed.map(|(a, b, c)| format!("{a}.{b}.{c}"));
    let name = match &version {
        Some(v) => format!("FreeRDP {v} ({binary})"),
        None => format!("FreeRDP ({binary})"),
    };
    Some(RdpClient {
        kind: RdpClientKind::FreeRdp { major },
        name,
        program,
        version,
    })
}

#[cfg(target_os = "macos")]
fn detect_mac_apps() -> Vec<RdpClient> {
    let mut found: Vec<PathBuf> = Vec::new();
    let home = std::env::var_os("HOME").map(PathBuf::from);
    for name in ["Windows App.app", "Microsoft Remote Desktop.app"] {
        let mut candidates = vec![PathBuf::from("/Applications").join(name)];
        if let Some(h) = &home {
            candidates.push(h.join("Applications").join(name));
        }
        found.extend(candidates.into_iter().filter(|p| p.is_dir()));
    }
    // Elsewhere (Setapp, custom folders): ask Spotlight by bundle id.
    if let Some(out) = quick_output(
        Path::new("/usr/bin/mdfind"),
        &["kMDItemCFBundleIdentifier == 'com.microsoft.rdc.macos'"],
        Duration::from_secs(3),
    ) {
        for line in out.lines() {
            let p = PathBuf::from(line.trim());
            if p.extension().is_some_and(|e| e == "app") && p.is_dir() && !found.contains(&p) {
                found.push(p);
            }
        }
    }
    found
        .into_iter()
        .map(|p| RdpClient {
            kind: RdpClientKind::MacApp,
            name: p
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "Remote Desktop".into()),
            program: p,
            version: None,
        })
        .collect()
}

/// Clients found on this machine, best first. Runs `/version` and `mdfind`;
/// call off the UI thread.
pub fn detect_clients() -> Vec<RdpClient> {
    let mut out = Vec::new();
    #[cfg(windows)]
    {
        let system = std::env::var_os("SystemRoot")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
        let mstsc = system.join("System32").join("mstsc.exe");
        if let Some(p) = Some(mstsc)
            .filter(|p| p.is_file())
            .or_else(|| find_in_path("mstsc.exe"))
        {
            out.push(RdpClient {
                kind: RdpClientKind::Mstsc,
                name: "Remote Desktop Connection".into(),
                program: p,
                version: None,
            });
        }
    }
    #[cfg(target_os = "macos")]
    out.extend(detect_mac_apps());
    #[cfg(unix)]
    {
        out.extend(FREERDP_BINARIES.iter().filter_map(|b| detect_freerdp(b)));
        if let Some(p) = find_in_path("remmina") {
            out.push(RdpClient {
                kind: RdpClientKind::Remmina,
                name: "Remmina".into(),
                program: p,
                version: None,
            });
        }
    }
    #[cfg(not(unix))]
    let _ = (
        FREERDP_BINARIES,
        detect_freerdp as fn(&str) -> Option<RdpClient>,
    );
    out
}

// ---------------------------------------------------------------------------
// Launch
// ---------------------------------------------------------------------------

/// The last bytes a client printed (stdout and stderr interleaved).
#[derive(Default)]
struct Tail(VecDeque<u8>);

impl Tail {
    fn push(&mut self, bytes: &[u8]) {
        self.0.extend(bytes);
        let excess = self.0.len().saturating_sub(TAIL_BYTES);
        self.0.drain(..excess);
    }
}

fn pump(mut from: impl Read + Send + 'static, tail: Arc<Mutex<Tail>>) {
    std::thread::spawn(move || {
        let mut buf = [0u8; 4096];
        while let Ok(n) = from.read(&mut buf) {
            if n == 0 {
                break;
            }
            tail.lock().push(&buf[..n]);
        }
    });
}

/// A started client.
pub struct Launched {
    child: Child,
    tail: Arc<Mutex<Tail>>,
    files: Option<tempfile::TempDir>,
    /// Keep the files a while after drop (the macOS app reads them after
    /// `open` has already returned).
    grace: Option<Duration>,
}

impl Launched {
    /// Whether the process is still running. For the macOS app this is the
    /// short-lived `open` command, not the app.
    pub fn is_running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    /// Exit status once finished.
    pub fn exit_status(&mut self) -> Option<ExitStatus> {
        self.child.try_wait().ok().flatten()
    }

    /// The last 16 KiB the client printed, for an error message.
    pub fn output_tail(&self) -> String {
        let tail = self.tail.lock();
        let (a, b) = tail.0.as_slices();
        let mut bytes = a.to_vec();
        bytes.extend_from_slice(b);
        String::from_utf8_lossy(&bytes).into_owned()
    }

    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    pub fn kill(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for Launched {
    fn drop(&mut self) {
        // Reap if done; a running client keeps running.
        let _ = self.child.try_wait();
        if let (Some(dir), Some(grace)) = (self.files.take(), self.grace) {
            std::thread::spawn(move || {
                std::thread::sleep(grace);
                drop(dir);
            });
        }
    }
}

/// Remove leftovers of earlier runs (a crash or exit before the grace
/// period ended) older than a day.
fn sweep_stale() {
    let Ok(entries) = std::fs::read_dir(std::env::temp_dir()) else {
        return;
    };
    for e in entries.flatten() {
        let name = e.file_name();
        if !name.to_string_lossy().starts_with(TEMP_PREFIX) {
            continue;
        }
        let old = e
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age > Duration::from_secs(24 * 3600));
        if old {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(path)?;
    f.write_all(bytes)?;
    f.sync_all()
}

/// Write the `.rdp` file into a new private directory.
fn rdp_file_on_disk(p: &RdpProfile, utf16: bool) -> Result<(tempfile::TempDir, PathBuf), String> {
    sweep_stale();
    let mut builder = tempfile::Builder::new();
    builder.prefix(TEMP_PREFIX);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    let dir = builder
        .tempdir()
        .map_err(|e| format!("cannot create a temporary directory: {e}"))?;
    let safe: String = p
        .host
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .take(64)
        .collect();
    let path = dir.path().join(format!(
        "{}.rdp",
        if safe.is_empty() { "session" } else { &safe }
    ));
    let text = rdp_file(p);
    let bytes = if utf16 {
        utf16le_with_bom(&text)
    } else {
        text.into_bytes()
    };
    write_private(&path, &bytes).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    Ok((dir, path))
}

/// Start `client` for `profile`. `password` is only used by FreeRDP (on its
/// stdin, and only with a user name); other clients prompt themselves.
pub fn launch(
    profile: &RdpProfile,
    password: Option<&str>,
    client: &RdpClient,
) -> Result<Launched, String> {
    if profile.host.trim().is_empty() {
        return Err("no host".into());
    }
    let mut files = None;
    let mut grace = None;
    let mut stdin_payload = None;
    let mut cmd = match &client.kind {
        RdpClientKind::Mstsc => {
            let (dir, path) = rdp_file_on_disk(profile, true)?;
            files = Some(dir);
            let mut c = Command::new(&client.program);
            c.arg(path);
            c
        }
        RdpClientKind::MacApp => {
            let (dir, path) = rdp_file_on_disk(profile, true)?;
            files = Some(dir);
            grace = Some(MAC_FILE_GRACE);
            let mut c = Command::new("/usr/bin/open");
            c.arg("-a").arg(&client.program).arg(path);
            c
        }
        RdpClientKind::Remmina => {
            let (dir, path) = rdp_file_on_disk(profile, false)?;
            files = Some(dir);
            let mut c = Command::new(&client.program);
            c.arg("-c").arg(path);
            c
        }
        RdpClientKind::FreeRdp { major } => {
            let pw = password.filter(|p| !p.is_empty() && freerdp_can_take_password(profile));
            let mut c = Command::new(&client.program);
            c.args(freerdp_args(profile, *major, pw.is_some()));
            stdin_payload = pw.map(|p| freerdp_stdin(profile, p));
            c
        }
    };
    cmd.stdin(if stdin_payload.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    })
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("cannot start {}: {e}", client.program.display()))?;
    if let (Some(payload), Some(mut stdin)) = (stdin_payload, child.stdin.take()) {
        // A thread, so a client that never reads cannot block the caller.
        std::thread::spawn(move || {
            let mut bytes = payload.into_bytes();
            let _ = stdin.write_all(&bytes);
            let _ = stdin.flush();
            bytes.fill(0);
        });
    }
    let tail = Arc::new(Mutex::new(Tail::default()));
    if let Some(o) = child.stdout.take() {
        pump(o, tail.clone());
    }
    if let Some(e) = child.stderr.take() {
        pump(e, tail.clone());
    }
    Ok(Launched {
        child,
        tail,
        files,
        grace,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile() -> RdpProfile {
        RdpProfile {
            host: "srv.example.com".into(),
            port: 3390,
            username: "alice".into(),
            domain: "CORP".into(),
            width: Some(1280),
            height: Some(800),
            fullscreen: false,
            color_depth: Some(24),
            gateway: "gw.example.com".into(),
            admin: true,
            clipboard: true,
            drives: true,
            audio: true,
            ignore_certificate: true,
        }
    }

    #[test]
    fn rdp_file_full() {
        let f = rdp_file(&profile());
        let lines: Vec<&str> = f.split("\r\n").collect();
        for want in [
            "full address:s:srv.example.com:3390",
            "username:s:CORP\\alice",
            "domain:s:CORP",
            "screen mode id:i:1",
            "desktopwidth:i:1280",
            "desktopheight:i:800",
            "dynamic resolution:i:0",
            "session bpp:i:24",
            "gatewayhostname:s:gw.example.com",
            "gatewayusagemethod:i:1",
            "redirectclipboard:i:1",
            "drivestoredirect:s:*",
            "audiomode:i:0",
            "administrative session:i:1",
            "authentication level:i:0",
        ] {
            assert!(lines.contains(&want), "missing {want:?} in\n{f}");
        }
        assert!(f.ends_with("\r\n"));
        assert!(!f.to_lowercase().contains("password"));
    }

    #[test]
    fn rdp_file_minimal_and_sanitised() {
        let p = RdpProfile {
            host: "fe80::1".into(),
            username: "bob\r\nfull address:s:evil".into(),
            fullscreen: true,
            clipboard: false,
            ..RdpProfile::default()
        };
        let f = rdp_file(&p);
        assert!(f.contains("full address:s:[fe80::1]:3389\r\n"));
        assert!(f.contains("username:s:bobfull address:s:evil\r\n"));
        assert_eq!(f.matches("full address").count(), 2); // the injected one is inside the username value
        assert!(f.starts_with("full address:s:[fe80::1]:3389"));
        assert!(f.contains("screen mode id:i:2"));
        assert!(f.contains("dynamic resolution:i:1"));
        assert!(f.contains("redirectclipboard:i:0"));
        assert!(f.contains("drivestoredirect:s:\r\n"));
        assert!(f.contains("audiomode:i:2"));
        assert!(f.contains("authentication level:i:2"));
        assert!(!f.contains("gateway"));
        assert!(!f.contains("administrative"));
        assert!(!f.contains("domain:s:"));
    }

    #[test]
    fn utf16() {
        assert_eq!(utf16le_with_bom("a:"), vec![0xff, 0xfe, b'a', 0, b':', 0]);
    }

    #[test]
    fn version_parsing() {
        assert_eq!(
            parse_freerdp_version("This is FreeRDP version 3.10.3 (n/a)\n"),
            Some((3, 10, 3))
        );
        assert_eq!(
            parse_freerdp_version("This is FreeRDP version 2.11.5 (2.11.5)"),
            Some((2, 11, 5))
        );
        assert_eq!(
            parse_freerdp_version("This is FreeRDP version 3.0.0-dev (abc)"),
            Some((3, 0, 0))
        );
        assert_eq!(parse_freerdp_version("xfreerdp: command not found"), None);
    }

    #[test]
    fn freerdp_v3_args() {
        let a = freerdp_args(&profile(), 3, true);
        assert_eq!(
            a,
            [
                "/v:srv.example.com:3390",
                "/u:alice",
                "/d:CORP",
                "/size:1280x800",
                "/bpp:24",
                "/gateway:g:gw.example.com",
                "/admin",
                "/clipboard",
                "/drive:home,%",
                "/sound",
                "/cert:ignore",
                "/from-stdin",
            ]
        );
    }

    #[test]
    fn freerdp_v2_args_defaults() {
        let mut p = profile();
        p.width = None;
        p.fullscreen = true;
        p.color_depth = None;
        p.admin = false;
        p.clipboard = false;
        p.drives = false;
        p.audio = false;
        p.ignore_certificate = false;
        let a = freerdp_args(&p, 2, false);
        assert_eq!(
            a,
            [
                "/v:srv.example.com:3390",
                "/u:alice",
                "/d:CORP",
                "/f",
                "/dynamic-resolution",
                "/g:gw.example.com",
                "-clipboard",
                "/cert:tofu",
            ]
        );
        assert!(a.iter().all(|s| !s.starts_with("/p:")));
    }

    #[test]
    fn stdin_payload() {
        let mut p = profile();
        assert_eq!(freerdp_stdin(&p, "s3cret"), "s3cret\n");
        p.domain.clear();
        assert_eq!(freerdp_stdin(&p, "s3cret"), "\ns3cret\n");
        p.username.clear();
        assert!(!freerdp_can_take_password(&p));
    }

    #[test]
    fn tail_is_bounded() {
        let mut t = Tail::default();
        t.push(&vec![b'a'; TAIL_BYTES]);
        t.push(b"end");
        assert_eq!(t.0.len(), TAIL_BYTES);
        assert_eq!(t.0.back(), Some(&b'd'));
    }

    #[cfg(unix)]
    #[test]
    fn rdp_file_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let (dir, path) = rdp_file_on_disk(&profile(), false).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let dmode = std::fs::metadata(dir.path()).unwrap().permissions().mode() & 0o777;
        assert_eq!(dmode, 0o700);
        let d = dir.path().to_path_buf();
        drop(dir);
        assert!(!d.exists());
    }
}
