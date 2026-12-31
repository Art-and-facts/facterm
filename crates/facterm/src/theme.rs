//! The design system: colour tokens for every theme, in one place. Screens
//! never hard-code colours; they read [`Tokens`] (via `kit::tokens(ui)`).
//!
//! The look follows Tern's "Tiles" layout: one calm ground under the window's
//! chrome, terminals and pages as cards on it, hairlines instead of fills,
//! and lightness as elevation. Surfaces are neutral greys; one accent (never
//! blue) marks focus and the main action. Functional colours (success,
//! warning, danger) are only used for states.

use egui::Color32;
use std::sync::atomic::{AtomicU8, Ordering};

const fn hex(rgb: u32) -> Color32 {
    Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tokens {
    pub dark: bool,
    /// The ground: behind everything, and the fill of the title row, the
    /// rail, the sidebar and the status bar.
    pub window: Color32,
    /// Chrome that must stay a step off the ground (inactive headers).
    pub rail: Color32,
    /// Cards on the ground: terminals, the Hosts screen, setting groups.
    pub surface: Color32,
    /// What floats: popups, menus, modals (elevated surface).
    pub card: Color32,
    pub hover: Color32,
    /// Input and inactive-control fill.
    pub field: Color32,
    pub border: Color32,
    pub text: Color32,
    pub text_dim: Color32,
    /// Focus edges, active icons, primary buttons. Never a row's fill.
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
    /// The one selection plate: a neutral wash of ink over any surface.
    pub fn selected(&self) -> Color32 {
        self.text
            .gamma_multiply(if self.dark { 0.13 } else { 0.09 })
    }

    /// The wash behind something switched on (an active toggle, a chip).
    pub fn tint(&self) -> Color32 {
        self.accent
            .gamma_multiply(if self.dark { 0.16 } else { 0.12 })
    }

    /// The outline of a focused field or drop target.
    pub fn ring(&self) -> Color32 {
        self.accent.gamma_multiply(0.7)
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
    window: hex(0x0b0b0d),
    rail: hex(0x0f0f11),
    surface: hex(0x131316),
    card: hex(0x1c1c1f),
    hover: hex(0x2b2b2f),
    field: hex(0x232326),
    border: hex(0x2c2c30),
    text: hex(0xededed),
    text_dim: hex(0xa1a1a3),
    accent: hex(0xa3a3a3),
    accent_hover: hex(0xd4d4d4),
    on_accent: hex(0x171717),
    success: hex(0x4fc98c),
    warning: hex(0xeda73c),
    danger: hex(0xf2696b),
    multiexec: hex(0xeda73c),
};

pub const GRAPHITE_LIGHT: Tokens = Tokens {
    dark: false,
    window: hex(0xefefec),
    rail: hex(0xf4f4f2),
    surface: hex(0xfbfbfa),
    card: hex(0xffffff),
    hover: hex(0xe6e6e3),
    field: hex(0xf0f0ee),
    border: hex(0xdcdcd8),
    text: hex(0x1b1c20),
    text_dim: hex(0x5a5c63),
    accent: hex(0x525252),
    accent_hover: hex(0x262626),
    on_accent: hex(0xffffff),
    success: hex(0x1d7d4c),
    warning: hex(0x9a5b00),
    danger: hex(0xc0303a),
    multiexec: hex(0x8a4f00),
};

pub const STONE_DARK: Tokens = Tokens {
    window: hex(0x110f0e),
    rail: hex(0x151312),
    surface: hex(0x1a1816),
    card: hex(0x23201e),
    hover: hex(0x33302d),
    field: hex(0x2b2825),
    border: hex(0x35312e),
    text: hex(0xf0eeec),
    text_dim: hex(0xa8a29e),
    accent: hex(0xa8a29e),
    accent_hover: hex(0xd6d3d1),
    on_accent: hex(0x1c1917),
    ..GRAPHITE_DARK
};

pub const STONE_LIGHT: Tokens = Tokens {
    window: hex(0xedeae6),
    rail: hex(0xf2f0ec),
    surface: hex(0xfaf8f5),
    card: hex(0xfffefc),
    hover: hex(0xe5e1dc),
    field: hex(0xf0ede9),
    border: hex(0xdad5cf),
    text: hex(0x1c1917),
    text_dim: hex(0x5f5954),
    accent: hex(0x57534e),
    accent_hover: hex(0x292524),
    ..GRAPHITE_LIGHT
};

pub const CARBON_DARK: Tokens = Tokens {
    window: hex(0x000000),
    rail: hex(0x060606),
    surface: hex(0x0a0a0a),
    card: hex(0x141414),
    hover: hex(0x262626),
    field: hex(0x1c1c1c),
    border: hex(0x2a2a2a),
    text: hex(0xfafafa),
    text_dim: hex(0xb0b0b0),
    accent: hex(0xbdbdbd),
    accent_hover: hex(0xe5e5e5),
    on_accent: hex(0x0e0e0e),
    ..GRAPHITE_DARK
};

pub const CARBON_LIGHT: Tokens = Tokens {
    window: hex(0xe8e8e8),
    rail: hex(0xf0f0f0),
    surface: hex(0xffffff),
    border: hex(0xc6c6c6),
    text: hex(0x0a0a0a),
    text_dim: hex(0x4d4d4d),
    accent: hex(0x404040),
    accent_hover: hex(0x171717),
    ..GRAPHITE_LIGHT
};

/// The one colour that marks focus and the main action. No blue on offer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Accent {
    #[default]
    Teal,
    Green,
    Amber,
    Rose,
    /// The tint's own grey.
    Neutral,
}

impl Accent {
    pub const ALL: [Accent; 5] = [
        Accent::Teal,
        Accent::Green,
        Accent::Amber,
        Accent::Rose,
        Accent::Neutral,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Accent::Teal => "Teal",
            Accent::Green => "Green",
            Accent::Amber => "Amber",
            Accent::Rose => "Rose",
            Accent::Neutral => "Neutral",
        }
    }

    /// `t` wearing this accent.
    pub fn on(self, t: Tokens) -> Tokens {
        let (accent, accent_hover, on_accent) = match (self, t.dark) {
            (Accent::Neutral, _) => return t,
            (Accent::Teal, true) => (0x46c7b6, 0x74dccf, 0x06201c),
            (Accent::Teal, false) => (0x0f766e, 0x0b5a54, 0xffffff),
            (Accent::Green, true) => (0x7cc96b, 0x9fdc92, 0x0b2006),
            (Accent::Green, false) => (0x3a7a1e, 0x2c5e16, 0xffffff),
            (Accent::Amber, true) => (0xe5b25a, 0xf0c983, 0x241802),
            (Accent::Amber, false) => (0x8a5a00, 0x6a4500, 0xffffff),
            (Accent::Rose, true) => (0xee8fa5, 0xf5b3c2, 0x2a0a12),
            (Accent::Rose, false) => (0xb0355a, 0x8f2747, 0xffffff),
        };
        Tokens {
            accent: hex(accent),
            accent_hover: hex(accent_hover),
            on_accent: hex(on_accent),
            ..t
        }
    }
}

/// The default palettes, named by tests and previews.
#[cfg(test)]
pub const DARK: Tokens = GRAPHITE_DARK;
#[cfg(test)]
#[allow(dead_code)]
pub const LIGHT: Tokens = GRAPHITE_LIGHT;

static TINT: AtomicU8 = AtomicU8::new(0);
static ACCENT: AtomicU8 = AtomicU8::new(0);

/// Sets the accent every later [`tokens`] call uses.
pub fn set_accent(a: Accent) {
    ACCENT.store(a as u8, Ordering::Relaxed);
}

pub fn accent() -> Accent {
    Accent::ALL
        .into_iter()
        .find(|a| *a as u8 == ACCENT.load(Ordering::Relaxed))
        .unwrap_or_default()
}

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

/// Seconds a hover, a switch or a sheet takes to change.
pub const ANIMATION: f32 = 0.12;

/// Spacing scale (points). Use these instead of ad-hoc numbers in new screens.
pub const SPACE_S: f32 = 8.0;
pub const SPACE_M: f32 = 12.0;
pub const SPACE_L: f32 = 16.0;

/// Corner radii: inputs, buttons and tabs; cards and menus; modals.
pub const RADIUS_S: u8 = 6;
pub const RADIUS_M: u8 = 12;
pub const RADIUS_L: u8 = 16;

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

/// The tokens for the current tint and accent.
pub fn tokens(dark: bool) -> Tokens {
    accent().on(palette(tint(), dark))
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
    v.faint_bg_color = t.field.gamma_multiply(0.5);
    v.code_bg_color = t.field;
    v.window_stroke = Stroke::new(1.0, t.border);
    v.override_text_color = Some(t.text);
    v.weak_text_color = Some(t.text_dim);
    v.selection.bg_fill = t.accent.gamma_multiply(0.32);
    v.selection.stroke = Stroke::new(1.0, t.accent_hover);
    v.text_cursor.stroke = Stroke::new(2.0, t.accent_hover);
    v.hyperlink_color = t.accent_hover;
    v.warn_fg_color = t.warning;
    v.error_fg_color = t.danger;
    v.window_corner_radius = CornerRadius::same(RADIUS_L);
    v.menu_corner_radius = CornerRadius::same(RADIUS_M);
    let shadow_alpha = if t.dark { 130 } else { 34 };
    v.window_shadow = Shadow {
        offset: [0, 14],
        blur: 44,
        spread: 0,
        color: Color32::from_black_alpha(shadow_alpha),
    };
    v.popup_shadow = Shadow {
        offset: [0, 6],
        blur: 20,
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
    // Also the title bar of windows, which should not outshine their content.
    w.open.weak_bg_fill = t.field;
    w.open.corner_radius = r;
    ctx.set_visuals(v);
    ctx.global_style_mut(|s| {
        s.spacing.item_spacing = egui::vec2(SPACE_S, 6.0);
        s.spacing.button_padding = egui::vec2(10.0, 5.0);
        s.spacing.interact_size.y = 28.0;
        s.spacing.menu_margin = egui::Margin::same(5);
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
    fn no_accent_is_blue() {
        for a in Accent::ALL {
            for dark in [true, false] {
                let c = a.on(palette(Tint::Graphite, dark)).accent;
                assert!(
                    !(c.b() as u16 > c.r() as u16 + 8 && c.b() as u16 > c.g() as u16 + 8),
                    "{a:?} dark={dark} leans blue: {c:?}"
                );
            }
        }
    }

    #[test]
    fn elevation_reads_as_lightness_in_the_dark() {
        let l = |c: Color32| c.r() as u16 + c.g() as u16 + c.b() as u16;
        for tint in Tint::ALL {
            let t = palette(tint, true);
            assert!(l(t.window) < l(t.surface), "{tint:?} card on the ground");
            assert!(l(t.surface) < l(t.card), "{tint:?} float over a card");
            assert!(l(t.card) < l(t.field), "{tint:?} control on a float");
            assert!(l(t.field) < l(t.hover), "{tint:?} hover");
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
            .flat_map(|t| Accent::ALL.map(|a| a.on(t)))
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
                ("accent", t.accent),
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
