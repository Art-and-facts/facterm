//! Colour tokens (baseline spec §9.1) and egui visuals.

use egui::Color32;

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
    /// Host cards, popups, modals.
    pub card: Color32,
    pub hover: Color32,
    /// Input and inactive-control fill.
    pub field: Color32,
    pub border: Color32,
    pub text: Color32,
    pub text_dim: Color32,
    pub accent: Color32,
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
            .gamma_multiply(if self.dark { 0.18 } else { 0.12 })
    }
}

pub const DARK: Tokens = Tokens {
    dark: true,
    window: hex(0x15171c),
    rail: hex(0x111317),
    surface: hex(0x1b1e24),
    card: hex(0x22262e),
    hover: hex(0x30353f),
    field: hex(0x2a2f37),
    border: hex(0x2a2e36),
    text: hex(0xe7e9ee),
    text_dim: hex(0x9aa1ad),
    accent: hex(0x4f8dff),
    success: hex(0x32c46a),
    warning: hex(0xffa424),
    danger: hex(0xff5a4f),
    multiexec: hex(0xff9f2e),
};

pub const LIGHT: Tokens = Tokens {
    dark: false,
    window: hex(0xf4f5f7),
    rail: hex(0xe9ebef),
    surface: hex(0xffffff),
    card: hex(0xffffff),
    hover: hex(0xeceef2),
    field: hex(0xeef0f3),
    border: hex(0xdfe2e7),
    text: hex(0x1c1f24),
    text_dim: hex(0x5f6672),
    accent: hex(0x0a62f0),
    success: hex(0x1f8f4a),
    warning: hex(0xa65f00),
    danger: hex(0xc8322a),
    multiexec: hex(0xc46a00),
};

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

pub fn tokens(dark: bool) -> Tokens {
    if dark { DARK } else { LIGHT }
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
    v.selection.stroke = Stroke::new(1.0, t.accent);
    v.hyperlink_color = t.accent;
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
        s.spacing.item_spacing = egui::vec2(8.0, 6.0);
        s.spacing.button_padding = egui::vec2(10.0, 5.0);
        s.spacing.interact_size.y = 28.0;
        s.spacing.menu_margin = egui::Margin::same(6);
        s.spacing.window_margin = egui::Margin::same(16);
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

    #[test]
    fn text_pairs_meet_contrast() {
        for t in [DARK, LIGHT] {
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
            let on_accent = contrast(Color32::WHITE, t.accent);
            assert!(
                on_accent >= 3.0,
                "dark={} white on accent: {on_accent:.2}",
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
