//! The window icon (Dock, taskbar, title bar), built from assets/icon.svg
//! by assets/make_icons.py.

#[cfg(target_os = "macos")]
pub const PNG: &[u8] = include_bytes!("../assets/icon-macos-512.png");
#[cfg(not(target_os = "macos"))]
pub const PNG: &[u8] = include_bytes!("../assets/icon-256.png");

pub fn app_icon() -> egui::IconData {
    eframe::icon_data::from_png_bytes(PNG).expect("the embedded icon is a valid PNG")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_icon_is_a_square_image() {
        let i = app_icon();
        assert_eq!(i.width, i.height);
        assert!(i.width >= 256, "{}", i.width);
        assert_eq!(i.rgba.len(), (i.width * i.height * 4) as usize);
    }

    #[test]
    fn window_icon_follows_the_platform_shape() {
        let i = app_icon();
        let px = |x: u32, y: u32| {
            let o = ((y * i.width + x) * 4) as usize;
            [i.rgba[o], i.rgba[o + 1], i.rgba[o + 2], i.rgba[o + 3]]
        };
        let mid = i.width / 2;
        // The bottom middle is the black tile on every platform.
        assert_eq!(px(mid, i.height * 3 / 4), [0, 0, 0, 255]);
        if cfg!(target_os = "macos") {
            // Apple's grid: transparent margins around a rounded tile.
            assert_eq!(px(0, 0)[3], 0);
            assert_eq!(px(4, 4)[3], 0);
        } else {
            // Full bleed, opaque to the corner.
            assert_eq!(px(0, 0), [0, 0, 0, 255]);
        }
    }

    #[test]
    fn the_glyphs_are_white_not_holes() {
        // The "_" of "&_" sits about 30% down and 50% across the art.
        let i = app_icon();
        let (x, y) = if cfg!(target_os = "macos") {
            // Tile of 824/1024 inset by 100/1024.
            let f = |v: f32| ((100.0 + v * 824.0) / 1024.0 * i.width as f32) as u32;
            (f(0.53), f(0.35))
        } else {
            let f = |v: f32| (v * i.width as f32) as u32;
            (f(0.53), f(0.35))
        };
        let o = ((y * i.width + x) * 4) as usize;
        assert_eq!(&i.rgba[o..o + 4], &[255, 255, 255, 255]);
    }

    const ASSETS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/assets");

    #[test]
    fn windows_ico_holds_six_png_sizes() {
        let b = std::fs::read(format!("{ASSETS}/icon.ico")).unwrap();
        assert_eq!(&b[0..4], &[0, 0, 1, 0]);
        let n = u16::from_le_bytes([b[4], b[5]]) as usize;
        assert_eq!(n, 6);
        for k in 0..n {
            let e = &b[6 + 16 * k..6 + 16 * (k + 1)];
            let size = u32::from_le_bytes(e[8..12].try_into().unwrap()) as usize;
            let off = u32::from_le_bytes(e[12..16].try_into().unwrap()) as usize;
            assert!(off + size <= b.len());
            assert_eq!(&b[off + 1..off + 4], b"PNG");
        }
    }

    #[test]
    fn macos_icns_is_complete() {
        let b = std::fs::read(format!("{ASSETS}/icon.icns")).unwrap();
        assert_eq!(&b[0..4], b"icns");
        assert_eq!(
            u32::from_be_bytes(b[4..8].try_into().unwrap()) as usize,
            b.len()
        );
        // The 1024 px (512@2x) image is present.
        assert!(b.windows(4).any(|w| w == b"ic10"));
    }

    #[test]
    fn packaged_pngs_decode() {
        for (f, w) in [
            ("icon.png", 1024),
            ("icon-256.png", 256),
            ("icon-macos-512.png", 512),
        ] {
            let i =
                eframe::icon_data::from_png_bytes(&std::fs::read(format!("{ASSETS}/{f}")).unwrap())
                    .unwrap();
            assert_eq!((i.width, i.height), (w, w), "{f}");
        }
    }
}
