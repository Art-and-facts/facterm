//! Embedded fonts: JetBrains Mono for terminals and Inter for the UI (both OFL),
//! plus the Phosphor icon font (MIT).

use egui::{FontData, FontDefinitions, FontFamily};
use facterm_term::view::{
    FAMILY_MONO, FAMILY_MONO_BOLD, FAMILY_MONO_BOLD_ITALIC, FAMILY_MONO_ITALIC,
};
use std::sync::Arc;

pub const FAMILY_UI_MEDIUM: &str = "ui-medium";
pub const FAMILY_UI_SEMIBOLD: &str = "ui-semibold";
/// Phosphor icons, Regular and Fill weights (icons-only families: never a
/// fallback of the UI font, which has its own private-use glyphs).
pub const FAMILY_ICON: &str = "icon";
pub const FAMILY_ICON_FILL: &str = "icon-fill";

macro_rules! font {
    ($file:literal) => {
        Arc::new(FontData::from_static(include_bytes!(concat!(
            "../assets/fonts/",
            $file
        ))))
    };
}

pub fn definitions() -> FontDefinitions {
    let mut defs = FontDefinitions::default();
    // egui's bundled fonts stay as fallbacks (emoji, symbols), then a system CJK font.
    let mut fallbacks: Vec<String> = defs
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    if let Some(cjk) = system_cjk_font() {
        defs.font_data
            .insert("system-cjk".to_string(), Arc::new(cjk));
        fallbacks.push("system-cjk".to_string());
    }

    let faces = [
        ("jbm-regular", font!("JetBrainsMono-Regular.ttf")),
        ("jbm-bold", font!("JetBrainsMono-Bold.ttf")),
        ("jbm-italic", font!("JetBrainsMono-Italic.ttf")),
        ("jbm-bold-italic", font!("JetBrainsMono-BoldItalic.ttf")),
        ("inter-regular", font!("Inter-Regular.ttf")),
        ("inter-medium", font!("Inter-Medium.ttf")),
        ("inter-semibold", font!("Inter-SemiBold.ttf")),
        ("phosphor", font!("Phosphor-Regular.ttf")),
        ("phosphor-fill", font!("Phosphor-Fill.ttf")),
    ];
    for (name, data) in faces {
        defs.font_data.insert(name.to_string(), data);
    }

    let family = |primary: &str| {
        let mut v = vec![primary.to_string()];
        v.extend(fallbacks.iter().cloned());
        v
    };
    let ui_family = family;
    defs.families
        .insert(FontFamily::Name(FAMILY_MONO.into()), family("jbm-regular"));
    defs.families.insert(
        FontFamily::Name(FAMILY_MONO_BOLD.into()),
        family("jbm-bold"),
    );
    defs.families.insert(
        FontFamily::Name(FAMILY_MONO_ITALIC.into()),
        family("jbm-italic"),
    );
    defs.families.insert(
        FontFamily::Name(FAMILY_MONO_BOLD_ITALIC.into()),
        family("jbm-bold-italic"),
    );
    defs.families.insert(
        FontFamily::Name(FAMILY_UI_MEDIUM.into()),
        ui_family("inter-medium"),
    );
    defs.families.insert(
        FontFamily::Name(FAMILY_UI_SEMIBOLD.into()),
        ui_family("inter-semibold"),
    );
    defs.families.insert(
        FontFamily::Name(FAMILY_ICON.into()),
        vec!["phosphor".to_string()],
    );
    defs.families.insert(
        FontFamily::Name(FAMILY_ICON_FILL.into()),
        vec!["phosphor-fill".to_string()],
    );
    defs.families
        .insert(FontFamily::Proportional, ui_family("inter-regular"));
    defs.families
        .insert(FontFamily::Monospace, family("jbm-regular"));
    defs
}

/// Well-known CJK fonts shipped with each OS (not bundled: they are large and not ours to ship).
const CJK_CANDIDATES: &[&str] = &[
    // macOS
    "/System/Library/Fonts/PingFang.ttc",
    "/System/Library/Fonts/Hiragino Sans GB.ttc",
    "/System/Library/Fonts/ヒラギノ角ゴシック W3.ttc",
    "/Library/Fonts/Arial Unicode.ttf",
    // Windows
    "C:\\Windows\\Fonts\\msyh.ttc",
    "C:\\Windows\\Fonts\\YuGothM.ttc",
    "C:\\Windows\\Fonts\\malgun.ttf",
    // Linux
    "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/google-noto-cjk/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/truetype/droid/DroidSansFallbackFull.ttf",
    "/usr/share/fonts/wenquanyi/wqy-microhei/wqy-microhei.ttc",
];

fn system_cjk_font() -> Option<FontData> {
    CJK_CANDIDATES
        .iter()
        .find_map(|p| std::fs::read(p).ok())
        .map(FontData::from_owned)
}

pub fn install_fonts(ctx: &egui::Context) {
    ctx.set_fonts(definitions());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_families_exist_and_have_fallbacks() {
        let d = definitions();
        for fam in [
            FAMILY_MONO,
            FAMILY_MONO_BOLD,
            FAMILY_MONO_ITALIC,
            FAMILY_MONO_BOLD_ITALIC,
        ] {
            let list = &d.families[&FontFamily::Name(fam.into())];
            assert!(list.len() > 1, "{fam} has no fallback");
            assert!(d.font_data.contains_key(&list[0]));
        }
    }

    #[test]
    fn cjk_fallback_when_system_has_one() {
        let d = definitions();
        let has_system_font = CJK_CANDIDATES
            .iter()
            .any(|p| std::path::Path::new(p).is_file());
        assert_eq!(d.font_data.contains_key("system-cjk"), has_system_font);
    }

    #[test]
    fn inter_is_the_ui_face() {
        let d = definitions();
        assert_eq!(d.families[&FontFamily::Proportional][0], "inter-regular");
        assert_eq!(
            d.families[&FontFamily::Name(FAMILY_UI_MEDIUM.into())][0],
            "inter-medium"
        );
        assert_eq!(
            d.families[&FontFamily::Name(FAMILY_UI_SEMIBOLD.into())][0],
            "inter-semibold"
        );
    }

    #[test]
    fn plex_is_gone() {
        assert!(!definitions().font_data.keys().any(|k| k.contains("plex")));
    }

    #[test]
    fn every_icon_has_a_glyph_in_both_weights() {
        let ctx = egui::Context::default();
        install_fonts(&ctx);
        ctx.run_ui(Default::default(), |_| {})
            .textures_delta
            .clear();
        // Icons come from an icons-only family: Inter has its own glyphs at
        // some private-use codepoints, so a fallback chain would show those.
        let regular = egui::FontId::new(14.0, FontFamily::Name(FAMILY_ICON.into()));
        assert_eq!(
            definitions().families[&FontFamily::Name(FAMILY_ICON.into())],
            vec!["phosphor".to_string()]
        );
        assert!(
            !definitions().families[&FontFamily::Proportional].contains(&"phosphor".to_string())
        );
        let fill = egui::FontId::new(14.0, FontFamily::Name(FAMILY_ICON_FILL.into()));
        let missing: Vec<&str> = ctx.fonts_mut(|f| {
            crate::ui::icons::ALL
                .iter()
                .filter(|(_, c)| !f.has_glyph(&regular, *c) || !f.has_glyph(&fill, *c))
                .map(|(n, _)| *n)
                .collect()
        });
        assert!(missing.is_empty(), "missing glyphs: {missing:?}");
        ctx.run_ui(Default::default(), |_| {})
            .textures_delta
            .clear();
    }

    #[test]
    fn icons_render_from_phosphor_at_one_em() {
        // Phosphor glyphs are one em wide; a glyph from another font is not.
        let ctx = egui::Context::default();
        install_fonts(&ctx);
        ctx.run_ui(Default::default(), |_| {})
            .textures_delta
            .clear();
        for fam in [FAMILY_ICON, FAMILY_ICON_FILL] {
            let font = egui::FontId::new(40.0, FontFamily::Name(fam.into()));
            let bad: Vec<(&str, f32)> = ctx.fonts_mut(|f| {
                crate::ui::icons::ALL
                    .iter()
                    .map(|(n, c)| (*n, f.glyph_width(&font, *c)))
                    .filter(|(_, w)| (w - 40.0).abs() > 0.5)
                    .collect()
            });
            assert!(bad.is_empty(), "{fam}: {bad:?}");
            // The layout path (shaping) must agree with the per-glyph path.
            let bad_layout: Vec<(&str, f32)> = ctx.fonts_mut(|f| {
                crate::ui::icons::ALL
                    .iter()
                    .map(|(n, c)| {
                        let g = f.layout_no_wrap(c.to_string(), font.clone(), egui::Color32::WHITE);
                        (*n, g.size().x)
                    })
                    .filter(|(_, w)| (w - 40.0).abs() > 0.5)
                    .collect()
            });
            assert!(bad_layout.is_empty(), "{fam} layout: {bad_layout:?}");
        }
        ctx.run_ui(Default::default(), |_| {})
            .textures_delta
            .clear();
    }

    #[test]
    fn mono_cell_is_monospaced() {
        let ctx = egui::Context::default();
        install_fonts(&ctx);
        let mut out = ctx.run_ui(Default::default(), |_| {});
        out.textures_delta.clear();
        let font = egui::FontId::new(13.0, FontFamily::Name(FAMILY_MONO.into()));
        let (w_m, w_i) = ctx.fonts_mut(|f| (f.glyph_width(&font, 'M'), f.glyph_width(&font, 'i')));
        assert!(w_m > 0.0);
        assert!((w_m - w_i).abs() < 0.01, "M={w_m} i={w_i}");
        ctx.run_ui(Default::default(), |_| {})
            .textures_delta
            .clear();
    }
}
