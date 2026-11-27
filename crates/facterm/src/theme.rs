//! Colour tokens (baseline spec §9.1) and egui visuals.

use egui::Color32;

const fn hex(rgb: u32) -> Color32 {
    Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tokens {
    pub dark: bool,
    pub background: Color32,
    pub foreground: Color32,
    pub chrome: Color32,
    pub sidebar: Color32,
    pub card: Color32,
    pub border: Color32,
    pub muted: Color32,
    pub muted_fg: Color32,
    pub accent: Color32,
    pub primary: Color32,
    pub success: Color32,
    pub warning: Color32,
    pub destructive: Color32,
}

pub const DARK: Tokens = Tokens {
    dark: true,
    background: hex(0x151619),
    foreground: hex(0xd7dbe0),
    chrome: hex(0x1f2023),
    sidebar: hex(0x1a1b1e),
    card: hex(0x212326),
    border: hex(0x323439),
    muted: hex(0x282a2e),
    muted_fg: hex(0x9298a0),
    accent: hex(0x2b2d31),
    primary: hex(0x498ad4),
    success: hex(0x57a875),
    warning: hex(0xd29d41),
    destructive: hex(0xd25e56),
};

pub const LIGHT: Tokens = Tokens {
    dark: false,
    background: hex(0xf0f2f4),
    foreground: hex(0x1d232b),
    chrome: hex(0xe2e6e9),
    sidebar: hex(0xe8ebed),
    card: hex(0xffffff),
    border: hex(0xc7ccd1),
    muted: hex(0xdde0e4),
    muted_fg: hex(0x5e656e),
    accent: hex(0xd7dbe0),
    primary: hex(0x2066b6),
    success: hex(0x317249),
    warning: hex(0x985f16),
    destructive: hex(0xb8372e),
};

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

/// The explicit preference opposite to what is shown now.
pub fn toggle(pref: ThemePref, os_dark: Option<bool>) -> ThemePref {
    if resolve(pref, os_dark) {
        ThemePref::Light
    } else {
        ThemePref::Dark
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

/// Pane header colours are fixed: panes sit on the near-black terminal surface.
pub const PANE_HEADER_ACTIVE_BG: Color32 = hex(0x16191d);
pub const PANE_HEADER_ACTIVE_FG: Color32 = hex(0xd3d7dc);
pub const PANE_HEADER_INACTIVE_BG: Color32 = hex(0x101214);
pub const PANE_HEADER_INACTIVE_FG: Color32 = hex(0x7c848d);

pub fn apply(ctx: &egui::Context, t: &Tokens) {
    let mut v = if t.dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    v.panel_fill = t.background;
    v.window_fill = t.card;
    v.extreme_bg_color = if t.dark { hex(0x111215) } else { hex(0xffffff) };
    v.faint_bg_color = t.muted;
    v.window_stroke = egui::Stroke::new(1.0, t.border);
    v.override_text_color = Some(t.foreground);
    v.selection.bg_fill = t.primary.gamma_multiply(0.45);
    v.selection.stroke = egui::Stroke::new(1.0, t.primary);
    v.hyperlink_color = t.primary;
    v.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0, t.border);
    v.widgets.noninteractive.bg_fill = t.chrome;
    v.widgets.inactive.bg_fill = t.muted;
    v.widgets.inactive.weak_bg_fill = t.muted;
    v.widgets.hovered.bg_fill = t.accent;
    v.widgets.hovered.weak_bg_fill = t.accent;
    v.widgets.active.bg_fill = t.accent;
    v.widgets.active.weak_bg_fill = t.accent;
    ctx.set_visuals(v);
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
    fn toggle_from_system_flips_effective() {
        // OS is light, pref is System: effective light, toggle must give Dark.
        assert_eq!(toggle(ThemePref::System, Some(false)), ThemePref::Dark);
        assert_eq!(toggle(ThemePref::System, Some(true)), ThemePref::Light);
        assert_eq!(toggle(ThemePref::Dark, Some(true)), ThemePref::Light);
        assert_eq!(toggle(ThemePref::Light, None), ThemePref::Dark);
    }
}
