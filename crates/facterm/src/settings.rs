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
            font_size: FONT_DEFAULT,
            sidebar: true,
            sidebar_w: SIDEBAR_W.1,
            explorer_w: EXPLORER_W.1,
            expanded: None,
            osc52_clipboard: false,
            ai: None,
        }
    }
}

impl Settings {
    pub const FILE: &'static str = "settings";

    /// Values clamped to their valid ranges.
    pub fn normalized(mut self) -> Settings {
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
