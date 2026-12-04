//! The design system: colour tokens for every theme, in one place. Screens
//! never hard-code colours; they read [`Tokens`] (via `kit::tokens(ui)`).
//!
//! The palette is neutral (graphite greys, no blue accent). Functional
//! colours (success, warning, danger) are only used for states.

use egui::Color32;
use std::sync::atomic::{AtomicU8, Ordering};

const fn hex(rgb: u32) -> Color32 {
    Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tokens {
    pub dark: bool,
    /// Behind everything.
    pub window: Color32,
    /// The icon rail and the title-bar row.
    pub rail: Color32,
    /// Panels, the sidebar, the Hosts screen.
    pub surface: Color32,
    /// Host cards, popups, modals (elevated surface).
    pub card: Color32,
    pub hover: Color32,
    /// Input and inactive-control fill.
    pub field: Color32,
    pub border: Color32,
    pub text: Color32,
    pub text_dim: Color32,
    /// Neutral accent: selection marks, active icons, primary buttons.
    pub accent: Color32,
    pub accent_hover: Color32,
    /// Text and icons drawn on `accent`.
    pub on_accent: Color32,
    pub success: Color32,
    pub warning: Color32,
    pub danger: Color32,
    /// Frame and chip of panes included in MultiExec.
    pub multiexec: Color32,
}

impl Tokens {
    /// Fill of a selected row, card or tab.
    pub fn selected(&self) -> Color32 {
        self.accent
            .gamma_multiply(if self.dark { 0.22 } else { 0.16 })
    }
}

/// A neutral family of greys. None of them is blue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Tint {
    /// Pure neutral greys.
    #[default]
    Graphite,
    /// Warm greys.
    Stone,
    /// Deeper blacks and higher contrast.
    Carbon,
}

impl Tint {
    pub const ALL: [Tint; 3] = [Tint::Graphite, Tint::Stone, Tint::Carbon];
    pub fn label(self) -> &'static str {
        match self {
            Tint::Graphite => "Graphite",
            Tint::Stone => "Stone",
            Tint::Carbon => "Carbon",
        }
    }
}

pub const GRAPHITE_DARK: Tokens = Tokens {
    dark: true,
    window: hex(0x171717),
    rail: hex(0x131313),
    surface: hex(0x202020),
    card: hex(0x292929),
    hover: hex(0x333333),
    field: hex(0x262626),
    border: hex(0x353535),
    text: hex(0xf5f5f5),
    text_dim: hex(0xa3a3a3),
    accent: hex(0xa3a3a3),
    accent_hover: hex(0xd4d4d4),
    on_accent: hex(0x171717),
    success: hex(0x6cbf84),
    warning: hex(0xe0a04a),
    danger: hex(0xe5675c),
    multiexec: hex(0xe0a04a),
};

pub const GRAPHITE_LIGHT: Tokens = Tokens {
    dark: false,
    window: hex(0xf5f5f4),
    rail: hex(0xececeb),
    surface: hex(0xffffff),
    card: hex(0xffffff),
    hover: hex(0xececeb),
    field: hex(0xf0f0ef),
    border: hex(0xd6d3d1),
    text: hex(0x171717),
    text_dim: hex(0x646464),
    accent: hex(0x525252),
    accent_hover: hex(0x262626),
    on_accent: hex(0xffffff),
    success: hex(0x2f7d4a),
    warning: hex(0x9a5b00),
    danger: hex(0xb83a32),
    multiexec: hex(0xa8620a),
};

pub const STONE_DARK: Tokens = Tokens {
    dark: true,
    window: hex(0x1c1917),
    rail: hex(0x171412),
    surface: hex(0x24201d),
    card: hex(0x2e2926),
    hover: hex(0x3a3532),
    field: hex(0x2a2623),
    border: hex(0x3f3a36),
    text: hex(0xf5f5f4),
    text_dim: hex(0xa8a29e),
    accent: hex(0xa8a29e),
    accent_hover: hex(0xd6d3d1),
    on_accent: hex(0x1c1917),
    ..GRAPHITE_DARK
};

pub const STONE_LIGHT: Tokens = Tokens {
    window: hex(0xf5f5f4),
    rail: hex(0xe7e5e4),
    hover: hex(0xefedec),
    field: hex(0xf1efee),
    border: hex(0xd6d3d1),
    text: hex(0x1c1917),
    text_dim: hex(0x615b57),
    accent: hex(0x57534e),
    accent_hover: hex(0x292524),
    ..GRAPHITE_LIGHT
};

pub const CARBON_DARK: Tokens = Tokens {
    window: hex(0x0e0e0e),
    rail: hex(0x0a0a0a),
    surface: hex(0x161616),
    card: hex(0x1e1e1e),
    hover: hex(0x2a2a2a),
    field: hex(0x1b1b1b),
    border: hex(0x2c2c2c),
    text: hex(0xfafafa),
    text_dim: hex(0xb0b0b0),
    accent: hex(0xbdbdbd),
    accent_hover: hex(0xe5e5e5),
    on_accent: hex(0x0e0e0e),
    ..GRAPHITE_DARK
};

pub const CARBON_LIGHT: Tokens = Tokens {
    border: hex(0xcfcfcf),
    text: hex(0x0a0a0a),
    text_dim: hex(0x555555),
    accent: hex(0x404040),
    accent_hover: hex(0x171717),
    ..GRAPHITE_LIGHT
};

/// The default palettes, named by tests and previews.
#[cfg(test)]
pub const DARK: Tokens = GRAPHITE_DARK;
#[cfg(test)]
#[allow(dead_code)]
pub const LIGHT: Tokens = GRAPHITE_LIGHT;

static TINT: AtomicU8 = AtomicU8::new(0);

/// Sets the tint every later [`tokens`] call uses.
pub fn set_tint(t: Tint) {
    TINT.store(t as u8, Ordering::Relaxed);
}

pub fn tint() -> Tint {
    match TINT.load(Ordering::Relaxed) {
        1 => Tint::Stone,
        2 => Tint::Carbon,
        _ => Tint::Graphite,
    }
}

pub fn palette(tint: Tint, dark: bool) -> Tokens {
    match (tint, dark) {
        (Tint::Graphite, true) => GRAPHITE_DARK,
        (Tint::Graphite, false) => GRAPHITE_LIGHT,
        (Tint::Stone, true) => STONE_DARK,
        (Tint::Stone, false) => STONE_LIGHT,
        (Tint::Carbon, true) => CARBON_DARK,
        (Tint::Carbon, false) => CARBON_LIGHT,
    }
}

/// Spacing scale (points). Use these instead of ad-hoc numbers in new screens.
pub const SPACE_S: f32 = 8.0;
pub const SPACE_M: f32 = 12.0;
pub const SPACE_L: f32 = 16.0;

/// Corner radii: inputs, buttons and tabs; cards and menus; modals.
pub const RADIUS_S: u8 = 6;
pub const RADIUS_M: u8 = 10;
pub const RADIUS_L: u8 = 14;

#[cfg(test)]
/// WCAG 2 contrast ratio between two opaque colours (1.0 to 21.0).
pub fn contrast(a: Color32, b: Color32) -> f32 {
    fn lum(c: Color32) -> f32 {
        let ch = |v: u8| {
            let v = v as f32 / 255.0;
            if v <= 0.03928 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * ch(c.r()) + 0.7152 * ch(c.g()) + 0.0722 * ch(c.b())
    }
    let (la, lb) = (lum(a), lum(b));
    let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

/// The user's theme setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemePref {
    #[default]
    System,
    Light,
    Dark,
}

/// Whether the effective theme is dark. `os_dark = None` (unknown) counts as dark.
pub fn resolve(pref: ThemePref, os_dark: Option<bool>) -> bool {
    match pref {
        ThemePref::System => os_dark.unwrap_or(true),
        ThemePref::Light => false,
        ThemePref::Dark => true,
    }
}

/// The OS appearance as egui reports it, if known.
pub fn os_dark(ctx: &egui::Context) -> Option<bool> {
    ctx.input(|i| i.raw.system_theme)
        .map(|t| t == egui::Theme::Dark)
}

/// The tokens for the current tint.
pub fn tokens(dark: bool) -> Tokens {
    palette(tint(), dark)
}

pub fn apply(ctx: &egui::Context, t: &Tokens) {
    use egui::{CornerRadius, Shadow, Stroke};
    let mut v = if t.dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    v.panel_fill = t.window;
    v.window_fill = t.card;
    v.extreme_bg_color = t.field;
    v.text_edit_bg_color = Some(t.field);
    v.faint_bg_color = t.surface;
    v.code_bg_color = t.field;
    v.window_stroke = Stroke::new(1.0, t.border);
    v.override_text_color = Some(t.text);
    v.weak_text_color = Some(t.text_dim);
    v.selection.bg_fill = t.accent.gamma_multiply(0.40);
    v.selection.stroke = Stroke::new(1.0, t.accent_hover);
    v.hyperlink_color = t.accent_hover;
    v.warn_fg_color = t.warning;
    v.error_fg_color = t.danger;
    v.window_corner_radius = CornerRadius::same(RADIUS_L);
    v.menu_corner_radius = CornerRadius::same(RADIUS_M);
    let shadow_alpha = if t.dark { 90 } else { 30 };
    v.window_shadow = Shadow {
        offset: [0, 8],
        blur: 24,
        spread: 0,
        color: Color32::from_black_alpha(shadow_alpha),
    };
    v.popup_shadow = Shadow {
        offset: [0, 4],
        blur: 16,
        spread: 0,
        color: Color32::from_black_alpha(shadow_alpha),
    };
    let r = CornerRadius::same(RADIUS_S);
    let w = &mut v.widgets;
    w.noninteractive.bg_stroke = Stroke::new(1.0, t.border);
    w.noninteractive.bg_fill = t.surface;
    w.noninteractive.weak_bg_fill = t.surface;
    w.noninteractive.fg_stroke = Stroke::new(1.0, t.text);
    w.noninteractive.corner_radius = r;
    w.inactive.bg_fill = t.field;
    w.inactive.weak_bg_fill = t.field;
    w.inactive.bg_stroke = Stroke::NONE;
    w.inactive.fg_stroke = Stroke::new(1.0, t.text);
    w.inactive.corner_radius = r;
    w.hovered.bg_fill = t.hover;
    w.hovered.weak_bg_fill = t.hover;
    w.hovered.bg_stroke = Stroke::NONE;
    w.hovered.fg_stroke = Stroke::new(1.0, t.text);
    w.hovered.corner_radius = r;
    w.hovered.expansion = 0.0;
    w.active.bg_fill = t.hover;
    w.active.weak_bg_fill = t.hover;
    w.active.bg_stroke = Stroke::new(1.0, t.accent);
    w.active.fg_stroke = Stroke::new(1.0, t.text);
    w.active.corner_radius = r;
    w.active.expansion = 0.0;
    w.open.bg_fill = t.hover;
    w.open.weak_bg_fill = t.hover;
    w.open.corner_radius = r;
    ctx.set_visuals(v);
    ctx.global_style_mut(|s| {
        s.spacing.item_spacing = egui::vec2(SPACE_S, 6.0);
        s.spacing.button_padding = egui::vec2(10.0, 5.0);
        s.spacing.interact_size.y = 28.0;
        s.spacing.menu_margin = egui::Margin::same(6);
        s.spacing.window_margin = egui::Margin::same(SPACE_L as i8);
        s.spacing.indent = SPACE_M + 6.0;
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_rules() {
        assert!(!resolve(ThemePref::System, Some(false)));
        assert!(resolve(ThemePref::System, Some(true)));
        assert!(resolve(ThemePref::System, None));
        assert!(!resolve(ThemePref::Light, Some(true)));
        assert!(resolve(ThemePref::Dark, Some(false)));
    }

    #[test]
    fn contrast_of_black_on_white_is_21() {
        let r = contrast(Color32::BLACK, Color32::WHITE);
        assert!((r - 21.0).abs() < 0.01, "{r}");
        assert!((contrast(Color32::WHITE, Color32::WHITE) - 1.0).abs() < 0.01);
    }

    /// Spread between the strongest and weakest channel (0 = pure grey).
    fn chroma(c: Color32) -> u8 {
        let max = c.r().max(c.g()).max(c.b());
        let min = c.r().min(c.g()).min(c.b());
        max - min
    }

    #[test]
    fn accents_are_neutral_never_blue() {
        for tint in Tint::ALL {
            for dark in [true, false] {
                let t = palette(tint, dark);
                for (name, c) in [
                    ("accent", t.accent),
                    ("accent_hover", t.accent_hover),
                    ("window", t.window),
                    ("surface", t.surface),
                    ("card", t.card),
                    ("border", t.border),
                    ("text_dim", t.text_dim),
                ] {
                    assert!(
                        chroma(c) <= 18,
                        "{tint:?} dark={dark} {name} is not neutral: {c:?}"
                    );
                    assert!(
                        !(c.b() as u16 > c.r() as u16 + 8 && c.b() as u16 > c.g() as u16 + 8),
                        "{tint:?} dark={dark} {name} leans blue"
                    );
                }
            }
        }
    }

    #[test]
    fn tint_round_trips() {
        for t in Tint::ALL {
            set_tint(t);
            assert_eq!(tint(), t);
        }
        set_tint(Tint::Graphite);
    }

    #[test]
    fn text_pairs_meet_contrast() {
        let all: Vec<Tokens> = Tint::ALL
            .iter()
            .flat_map(|t| [palette(*t, true), palette(*t, false)])
            .collect();
        for t in all {
            for (name, bg) in [
                ("window", t.window),
                ("rail", t.rail),
                ("surface", t.surface),
                ("card", t.card),
                ("field", t.field),
                ("hover", t.hover),
            ] {
                let a = contrast(t.text, bg);
                let b = contrast(t.text_dim, bg);
                assert!(a >= 4.5, "dark={} text on {name}: {a:.2}", t.dark);
                assert!(b >= 4.5, "dark={} text_dim on {name}: {b:.2}", t.dark);
            }
            let on_accent = contrast(t.on_accent, t.accent);
            assert!(
                on_accent >= 4.5,
                "dark={} on_accent on accent: {on_accent:.2}",
                t.dark
            );
            let on_hover = contrast(t.on_accent, t.accent_hover);
            assert!(
                on_hover >= 4.5,
                "dark={} on_accent on accent_hover: {on_hover:.2}",
                t.dark
            );
            for (name, c) in [
                ("success", t.success),
                ("warning", t.warning),
                ("danger", t.danger),
            ] {
                let r = contrast(c, t.surface);
                assert!(r >= 3.0, "dark={} {name} on surface: {r:.2}", t.dark);
            }
        }
    }
}
