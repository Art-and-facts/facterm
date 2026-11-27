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
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            version: Self::VERSION,
            theme: ThemePref::System,
            font_size: FONT_DEFAULT,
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
