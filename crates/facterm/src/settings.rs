//! User settings, saved as `settings.json`.

pub use crate::theme::ThemePref;
use facterm_core::store::Versioned;
use serde::{Deserialize, Serialize};

pub const FONT_MIN: f32 = 8.0;
pub const FONT_MAX: f32 = 32.0;
pub const FONT_DEFAULT: f32 = 13.0;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub version: u32,
    pub theme: ThemePref,
    /// Neutral grey family of the interface.
    pub tint: crate::theme::Tint,
    /// The colour of focus and the main action.
    pub accent: crate::theme::Accent,
    /// Skip interface animations.
    pub reduce_motion: bool,
    /// Fade the text of split panes that do not have the keyboard.
    pub dim_inactive: bool,
    /// Terminal colour scheme while the interface is dark, and while it is
    /// light (`facterm_term::palette::SCHEMES` ids; `None` matches the interface).
    pub scheme_dark: Option<String>,
    pub scheme_light: Option<String>,
    /// The cursor while the program has not chosen one.
    pub cursor: facterm_term::view::CursorStyle,
    pub copy_on_select: bool,
    /// Ask before pasting several lines where each one would run at once.
    pub paste_guard: bool,
    /// Saved sessions opened last, newest first (profile ids).
    pub recents: Vec<String>,
    /// Interface zoom (fonts and controls), 0.8 to 1.5.
    pub ui_scale: f32,
    pub font_size: f32,
    pub sidebar: bool,
    pub sidebar_w: f32,
    pub explorer_w: f32,
    /// Expanded sidebar folders; `None` means all (first run).
    pub expanded: Option<Vec<String>>,
    /// Let programs in the terminal set the clipboard (OSC 52). Off by default:
    /// a remote host could otherwise replace what you paste next.
    pub osc52_clipboard: bool,
    pub ai: Option<AiPrefs>,
    pub tftp: TftpPrefs,
    pub log: LogPrefs,
    /// Keyword highlighting.
    /// Grid or list on the Hosts screen; None until the user picks one.
    #[serde(default)]
    pub home_view: Option<crate::ui::home::HomeView>,
    pub highlight: bool,
    pub highlight_scheme: facterm_core::highlight::Scheme,
    pub highlight_rules: Vec<facterm_core::highlight::Rule>,
    pub agent: AgentPrefs,
    /// Unknown SSH host keys: ask (default), trust on first use, or refuse.
    pub host_key_policy: facterm_core::known_hosts::HostKeyPolicy,
    /// App lock password hash (`None`: no lock).
    pub lock_hash: Option<String>,
    /// Lock after this many idle minutes (0 = only by hand).
    pub lock_after_mins: u32,
}

/// The MCP agent connector.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentPrefs {
    /// Off until the user turns it on.
    pub enabled: bool,
    /// `None` = 39127 (or any free port when taken).
    pub port: Option<u16>,
    pub approval_timeout_secs: u32,
}

impl Default for AgentPrefs {
    fn default() -> Self {
        AgentPrefs {
            enabled: false,
            port: None,
            approval_timeout_secs: 300,
        }
    }
}

/// Session logging. Per-session choices override `enabled`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LogPrefs {
    /// Log every session unless the session says otherwise.
    pub enabled: bool,
    /// Folder for log files; `None` = Documents/facterm logs.
    pub folder: Option<String>,
    pub template: String,
    pub timestamps: bool,
    /// Saved session id → always (true) / never (false).
    pub sessions: std::collections::BTreeMap<String, bool>,
}

impl Default for LogPrefs {
    fn default() -> Self {
        LogPrefs {
            enabled: false,
            folder: None,
            template: "{session}_{date}_{time}.log".into(),
            timestamps: false,
            sessions: Default::default(),
        }
    }
}

impl LogPrefs {
    /// Whether a session with this profile id is logged.
    pub fn wants(&self, profile_id: &str) -> bool {
        self.sessions
            .get(profile_id)
            .copied()
            .unwrap_or(self.enabled)
    }

    pub fn folder_path(&self) -> std::path::PathBuf {
        match &self.folder {
            Some(f) if !f.trim().is_empty() => std::path::PathBuf::from(f),
            _ => directories::UserDirs::new()
                .and_then(|u| u.document_dir().map(|d| d.to_path_buf()))
                .or_else(|| directories::BaseDirs::new().map(|b| b.home_dir().to_path_buf()))
                .unwrap_or_else(|| std::path::PathBuf::from("."))
                .join("facterm logs"),
        }
    }
}

/// TFTP server settings (the server itself never starts on its own).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TftpPrefs {
    /// Folder served; `None` until chosen.
    pub root: Option<String>,
    pub bind: String,
    pub port: u16,
    pub allow_write: bool,
}

impl Default for TftpPrefs {
    fn default() -> Self {
        TftpPrefs {
            root: None,
            bind: "0.0.0.0".into(),
            port: 69,
            allow_write: false,
        }
    }
}

/// Why a low port may fail to bind: Linux needs admin rights, and macOS too
/// unless every interface is listened on.
pub fn low_port_hint(bind: &str, port: u16) -> Option<&'static str> {
    let every = bind
        .trim()
        .parse()
        .is_ok_and(|a: std::net::IpAddr| a.is_unspecified());
    let asks = cfg!(unix) && port < 1024 && !(cfg!(target_os = "macos") && every);
    asks.then_some(
        "Ports below 1024 need administrator rights. Use 6969 and point the device at it, or start facterm as administrator.",
    )
}

/// Non-secret AI settings (the key lives in the secret store).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiPrefs {
    pub provider: String,
    pub model: String,
    #[serde(default)]
    pub base_url: Option<String>,
}

pub const SIDEBAR_W: (f32, f32, f32) = (180.0, 248.0, 520.0);
pub const EXPLORER_W: (f32, f32, f32) = (200.0, 340.0, 640.0);

fn clamp_or(v: f32, (min, def, max): (f32, f32, f32)) -> f32 {
    if v.is_finite() {
        v.clamp(min, max)
    } else {
        def
    }
}

/// Clipboard text a terminal program asked to set, if the user allows it.
pub fn clipboard_from_remote(enabled: bool, text: Option<String>) -> Option<String> {
    text.filter(|_| enabled)
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            version: Self::VERSION,
            theme: ThemePref::System,
            tint: crate::theme::Tint::Graphite,
            accent: Default::default(),
            reduce_motion: false,
            dim_inactive: true,
            scheme_dark: None,
            scheme_light: None,
            cursor: facterm_term::view::CursorStyle::Bar,
            copy_on_select: false,
            paste_guard: true,
            recents: Vec::new(),
            ui_scale: 1.0,
            font_size: FONT_DEFAULT,
            sidebar: true,
            sidebar_w: SIDEBAR_W.1,
            explorer_w: EXPLORER_W.1,
            expanded: None,
            osc52_clipboard: false,
            ai: None,
            tftp: TftpPrefs::default(),
            log: LogPrefs::default(),
            home_view: None,
            highlight: true,
            highlight_scheme: facterm_core::highlight::Scheme::Network,
            highlight_rules: Vec::new(),
            agent: AgentPrefs::default(),
            host_key_policy: Default::default(),
            lock_hash: None,
            lock_after_mins: 0,
        }
    }
}

/// How many recently opened sessions are remembered.
pub const RECENTS: usize = 8;

impl Settings {
    pub const FILE: &'static str = "settings";

    /// The colours terminals are drawn with while the interface is `dark`.
    /// `ground` is the interface's own card colour: terminals that match the
    /// interface sit on it without a seam.
    pub fn terminal_palette(
        &self,
        dark: bool,
        ground: egui::Color32,
    ) -> facterm_term::palette::Palette {
        use facterm_term::palette::{DARK, LIGHT, Palette, scheme};
        let id = if dark {
            &self.scheme_dark
        } else {
            &self.scheme_light
        };
        match id.as_deref().and_then(scheme) {
            Some(s) => s.palette,
            None => Palette {
                bg: ground,
                ..if dark { DARK } else { LIGHT }
            },
        }
    }

    /// Puts a session first in the recent list.
    pub fn remember(&mut self, profile_id: &str) {
        self.recents.retain(|r| r != profile_id);
        self.recents.insert(0, profile_id.to_string());
        self.recents.truncate(RECENTS);
    }

    /// Values clamped to their valid ranges.
    pub fn normalized(mut self) -> Settings {
        self.ui_scale = if self.ui_scale.is_finite() {
            self.ui_scale.clamp(0.8, 1.5)
        } else {
            1.0
        };
        self.font_size = if self.font_size.is_finite() {
            self.font_size.clamp(FONT_MIN, FONT_MAX)
        } else {
            FONT_DEFAULT
        };
        self.sidebar_w = clamp_or(self.sidebar_w, SIDEBAR_W);
        self.explorer_w = clamp_or(self.explorer_w, EXPLORER_W);
        self
    }
}

impl Versioned for Settings {
    const VERSION: u32 = 1;
    fn version(&self) -> u32 {
        self.version
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use facterm_core::store::{LoadOutcome, Store};

    #[test]
    fn stage1_settings_file_still_loads_with_new_defaults() {
        let s: Settings =
            serde_json::from_str(r#"{"version":1,"theme":"dark","font_size":14.0}"#).unwrap();
        assert_eq!(
            (s.sidebar, s.sidebar_w, s.osc52_clipboard),
            (true, 248.0, false)
        );
        assert!(s.expanded.is_none());
    }

    #[test]
    fn terminal_palette_follows_the_interface_until_a_scheme_is_picked() {
        let ground = egui::Color32::from_rgb(1, 2, 3);
        let mut s = Settings::default();
        let dark = s.terminal_palette(true, ground);
        assert!(dark.dark && dark.bg == ground);
        assert!(!s.terminal_palette(false, ground).dark);
        s.scheme_light = Some("nord".into());
        assert!(s.terminal_palette(false, ground).dark, "a dark scheme");
        assert_eq!(s.terminal_palette(true, ground), dark, "dark is untouched");
        s.scheme_light = Some("removed-scheme".into());
        assert_eq!(s.terminal_palette(false, ground).bg, ground);
    }

    #[test]
    fn recents_are_unique_newest_first_and_capped() {
        let mut s = Settings::default();
        for i in 0..12 {
            s.remember(&format!("p{i}"));
        }
        s.remember("p9");
        assert_eq!(s.recents.len(), RECENTS);
        assert_eq!(s.recents[..3], ["p9", "p11", "p10"]);
        assert_eq!(s.recents.iter().filter(|r| *r == "p9").count(), 1);
    }

    #[test]
    fn widths_are_clamped() {
        let s = Settings {
            sidebar_w: 5000.0,
            explorer_w: f32::NAN,
            ..Settings::default()
        }
        .normalized();
        assert_eq!((s.sidebar_w, s.explorer_w), (520.0, 340.0));
    }

    #[test]
    fn osc52_is_ignored_unless_enabled() {
        assert_eq!(clipboard_from_remote(false, Some("x".into())), None);
        assert_eq!(
            clipboard_from_remote(true, Some("x".into())).as_deref(),
            Some("x")
        );
        assert_eq!(clipboard_from_remote(true, None), None);
    }

    #[test]
    fn tftp_prefs_defaults_and_roundtrip() {
        let t = TftpPrefs::default();
        assert_eq!(
            (t.root.as_deref(), t.bind.as_str(), t.port, t.allow_write),
            (None, "0.0.0.0", 69, false)
        );
        let s = Settings {
            tftp: TftpPrefs {
                root: Some("/srv/tftp".into()),
                bind: "192.168.1.10".into(),
                port: 6969,
                allow_write: true,
            },
            ..Settings::default()
        };
        let back: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(back.tftp, s.tftp);
        let old: Settings = serde_json::from_str(r#"{"version":1}"#).unwrap();
        assert_eq!(old.tftp, TftpPrefs::default());
    }

    #[test]
    fn low_port_hint_unix_only() {
        let every = low_port_hint("0.0.0.0", 69);
        assert_eq!(every.is_some(), cfg!(target_os = "linux"));
        assert_eq!(low_port_hint("10.0.0.1", 69).is_some(), cfg!(unix));
        assert!(low_port_hint("10.0.0.1", 6969).is_none());
    }

    #[test]
    fn per_session_log_choice_overrides_global() {
        let mut l = LogPrefs::default();
        assert!(!l.wants("a"));
        l.sessions.insert("a".into(), true);
        assert!(l.wants("a"));
        l.enabled = true;
        l.sessions.insert("b".into(), false);
        assert!(!l.wants("b") && l.wants("c"));
        assert!(l.folder_path().ends_with("facterm logs"));
    }

    #[test]
    fn defaults() {
        let s = Settings::default();
        assert_eq!(s.version, 1);
        assert_eq!(s.theme, ThemePref::System);
        assert_eq!(s.font_size, 13.0);
    }

    #[test]
    fn settings_roundtrip_and_clamp() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().to_path_buf());
        let s = Settings {
            theme: ThemePref::Light,
            font_size: 15.0,
            ..Settings::default()
        };
        store.save(Settings::FILE, &s).unwrap();
        let back = store
            .load::<Settings>(Settings::FILE)
            .into_value()
            .normalized();
        assert_eq!(back, s);

        let huge = Settings {
            font_size: 99.0,
            ..Settings::default()
        };
        store.save(Settings::FILE, &huge).unwrap();
        assert_eq!(
            store
                .load::<Settings>(Settings::FILE)
                .into_value()
                .normalized()
                .font_size,
            32.0
        );
        let nan = r#"{"version":1,"theme":"dark","font_size":2.0}"#;
        std::fs::write(dir.path().join("settings.json"), nan).unwrap();
        let s = store.load::<Settings>(Settings::FILE);
        assert!(matches!(s, LoadOutcome::Loaded(_)));
        assert_eq!(s.into_value().normalized().font_size, 8.0);
    }

    #[test]
    fn unknown_fields_and_missing_fields_are_tolerated() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("settings.json"),
            r#"{"version":1,"future":true}"#,
        )
        .unwrap();
        let store = Store::new(dir.path().to_path_buf());
        let s = store.load::<Settings>(Settings::FILE);
        assert!(matches!(s, LoadOutcome::Loaded(_)), "{s:?}");
        assert_eq!(s.into_value(), Settings::default());
    }
}
