//! Terminal colours: the two palettes that follow the interface, and the
//! named colour schemes people know from other terminals.

use egui::Color32;

const fn hex(rgb: u32) -> Color32 {
    Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

/// Every colour a terminal grid is drawn with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Palette {
    /// Light text on a dark ground.
    pub dark: bool,
    pub bg: Color32,
    pub fg: Color32,
    pub cursor: Color32,
    /// Opaque: drawn under the selected text, which keeps `fg`.
    pub selection: Color32,
    pub find_match: Color32,
    pub find_active: Color32,
    pub ansi: [Color32; 16],
}

/// The dark interface's terminal.
pub const DARK: Palette = Palette {
    dark: true,
    bg: hex(0x131316),
    fg: hex(0xd7d9de),
    cursor: hex(0xd7d9de),
    selection: hex(0x35373d),
    find_match: hex(0x5a4a1a),
    find_active: hex(0x9a7a1c),
    ansi: [
        hex(0x26282d),
        hex(0xe5766d),
        hex(0x7fbf7a),
        hex(0xd6b35a),
        hex(0x5c9de0),
        hex(0xb58be0),
        hex(0x5fb3c9),
        hex(0xd3d7dc),
        hex(0x6b727b),
        hex(0xf0928a),
        hex(0x9fd69b),
        hex(0xe6c97a),
        hex(0x82b6ec),
        hex(0xc9a8ec),
        hex(0x86cbdb),
        hex(0xf2f4f6),
    ],
};

/// The light interface's terminal.
pub const LIGHT: Palette = Palette {
    dark: false,
    bg: hex(0xfbfbfa),
    fg: hex(0x24262b),
    cursor: hex(0x24262b),
    selection: hex(0xd5d9de),
    find_match: hex(0xf6e3a1),
    find_active: hex(0xf0c04a),
    ansi: [
        hex(0x2b2d33),
        hex(0xc0352f),
        hex(0x2c7a3a),
        hex(0x8a6100),
        hex(0x2f62b8),
        hex(0x8a45b5),
        hex(0x14757f),
        hex(0xc9cbd1),
        hex(0x74777f),
        hex(0xd4483f),
        hex(0x3a8f4b),
        hex(0xa07400),
        hex(0x3f78d6),
        hex(0xa05ccb),
        hex(0x1f8b97),
        hex(0xe9eaed),
    ],
};

/// A named colour scheme.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Scheme {
    /// Saved in the settings file; never change one.
    pub id: &'static str,
    pub name: &'static str,
    pub palette: Palette,
}

/// Builds a scheme from the colours its authors publish; the find colours
/// are the interface's own, which stay readable on every ground.
const fn scheme_of(
    id: &'static str,
    name: &'static str,
    dark: bool,
    [bg, fg, cursor, selection]: [u32; 4],
    a: [u32; 16],
) -> Scheme {
    let base = if dark { DARK } else { LIGHT };
    let mut ansi = [Color32::BLACK; 16];
    let mut i = 0;
    while i < 16 {
        ansi[i] = hex(a[i]);
        i += 1;
    }
    Scheme {
        id,
        name,
        palette: Palette {
            dark,
            bg: hex(bg),
            fg: hex(fg),
            cursor: hex(cursor),
            selection: hex(selection),
            find_match: base.find_match,
            find_active: base.find_active,
            ansi,
        },
    }
}

pub const SCHEMES: &[Scheme] = &[
    scheme_of(
        "nord",
        "Nord",
        true,
        [0x2e3440, 0xd8dee9, 0xd8dee9, 0x434c5e],
        [
            0x3b4252, 0xbf616a, 0xa3be8c, 0xebcb8b, 0x81a1c1, 0xb48ead, 0x88c0d0, 0xe5e9f0,
            0x4c566a, 0xbf616a, 0xa3be8c, 0xebcb8b, 0x81a1c1, 0xb48ead, 0x8fbcbb, 0xeceff4,
        ],
    ),
    scheme_of(
        "dracula",
        "Dracula",
        true,
        [0x282a36, 0xf8f8f2, 0xf8f8f2, 0x44475a],
        [
            0x21222c, 0xff5555, 0x50fa7b, 0xf1fa8c, 0xbd93f9, 0xff79c6, 0x8be9fd, 0xf8f8f2,
            0x6272a4, 0xff6e6e, 0x69ff94, 0xffffa5, 0xd6acff, 0xff92df, 0xa4ffff, 0xffffff,
        ],
    ),
    scheme_of(
        "one-dark",
        "One Dark",
        true,
        [0x282c34, 0xabb2bf, 0x528bff, 0x3e4451],
        [
            0x3f4451, 0xe06c75, 0x98c379, 0xe5c07b, 0x61afef, 0xc678dd, 0x56b6c2, 0xabb2bf,
            0x5c6370, 0xe06c75, 0x98c379, 0xe5c07b, 0x61afef, 0xc678dd, 0x56b6c2, 0xffffff,
        ],
    ),
    scheme_of(
        "tokyo-night",
        "Tokyo Night",
        true,
        [0x1a1b26, 0xc0caf5, 0xc0caf5, 0x283457],
        [
            0x15161e, 0xf7768e, 0x9ece6a, 0xe0af68, 0x7aa2f7, 0xbb9af7, 0x7dcfff, 0xa9b1d6,
            0x414868, 0xf7768e, 0x9ece6a, 0xe0af68, 0x7aa2f7, 0xbb9af7, 0x7dcfff, 0xc0caf5,
        ],
    ),
    scheme_of(
        "catppuccin-mocha",
        "Catppuccin Mocha",
        true,
        [0x1e1e2e, 0xcdd6f4, 0xf5e0dc, 0x45475a],
        [
            0x45475a, 0xf38ba8, 0xa6e3a1, 0xf9e2af, 0x89b4fa, 0xf5c2e7, 0x94e2d5, 0xbac2de,
            0x585b70, 0xf38ba8, 0xa6e3a1, 0xf9e2af, 0x89b4fa, 0xf5c2e7, 0x94e2d5, 0xa6adc8,
        ],
    ),
    scheme_of(
        "gruvbox-dark",
        "Gruvbox Dark",
        true,
        [0x282828, 0xebdbb2, 0xebdbb2, 0x504945],
        [
            0x3c3836, 0xcc241d, 0x98971a, 0xd79921, 0x458588, 0xb16286, 0x689d6a, 0xa89984,
            0x928374, 0xfb4934, 0xb8bb26, 0xfabd2f, 0x83a598, 0xd3869b, 0x8ec07c, 0xebdbb2,
        ],
    ),
    scheme_of(
        "solarized-dark",
        "Solarized Dark",
        true,
        [0x002b36, 0x93a1a1, 0x93a1a1, 0x0d4654],
        [
            0x073642, 0xdc322f, 0x859900, 0xb58900, 0x268bd2, 0xd33682, 0x2aa198, 0xeee8d5,
            0x586e75, 0xcb4b16, 0x859900, 0xb58900, 0x268bd2, 0x6c71c4, 0x2aa198, 0xfdf6e3,
        ],
    ),
    scheme_of(
        "monokai",
        "Monokai",
        true,
        [0x272822, 0xf8f8f2, 0xf8f8f0, 0x49483e],
        [
            0x3a3b34, 0xf92672, 0xa6e22e, 0xf4bf75, 0x66d9ef, 0xae81ff, 0xa1efe4, 0xf8f8f2,
            0x75715e, 0xf92672, 0xa6e22e, 0xf4bf75, 0x66d9ef, 0xae81ff, 0xa1efe4, 0xf9f8f5,
        ],
    ),
    scheme_of(
        "rose-pine",
        "Rosé Pine",
        true,
        [0x191724, 0xe0def4, 0xe0def4, 0x403d52],
        [
            0x26233a, 0xeb6f92, 0x9ccfd8, 0xf6c177, 0x31748f, 0xc4a7e7, 0xebbcba, 0xe0def4,
            0x6e6a86, 0xeb6f92, 0x9ccfd8, 0xf6c177, 0x31748f, 0xc4a7e7, 0xebbcba, 0xe0def4,
        ],
    ),
    scheme_of(
        "classic",
        "Classic black",
        true,
        [0x000000, 0xd3d7cf, 0xffffff, 0x3a3a3a],
        [
            0x2e3436, 0xef2929, 0x4e9a06, 0xc4a000, 0x5c8fd6, 0x9a6fb0, 0x06989a, 0xd3d7cf,
            0x6b6f6a, 0xff5b5b, 0x8ae234, 0xfce94f, 0x82aee3, 0xc79bc0, 0x34e2e2, 0xeeeeec,
        ],
    ),
    scheme_of(
        "github-light",
        "GitHub Light",
        false,
        [0xffffff, 0x24292f, 0x24292f, 0xd0d7de],
        [
            0x24292f, 0xcf222e, 0x116329, 0x7d4e00, 0x0969da, 0x8250df, 0x1b7c83, 0xc9cfd6,
            0x6e7781, 0xa40e26, 0x1a7f37, 0x9a6700, 0x218bff, 0xa475f9, 0x3192aa, 0xeaeef2,
        ],
    ),
    scheme_of(
        "catppuccin-latte",
        "Catppuccin Latte",
        false,
        [0xeff1f5, 0x4c4f69, 0xdc8a78, 0xccd0da],
        [
            0x5c5f77, 0xd20f39, 0x40a02b, 0xdf8e1d, 0x1e66f5, 0xea76cb, 0x179299, 0xacb0be,
            0x6c6f85, 0xd20f39, 0x40a02b, 0xdf8e1d, 0x1e66f5, 0xea76cb, 0x179299, 0xbcc0cc,
        ],
    ),
    scheme_of(
        "gruvbox-light",
        "Gruvbox Light",
        false,
        [0xfbf1c7, 0x3c3836, 0x3c3836, 0xe6d8ac],
        [
            0x3c3836, 0xcc241d, 0x79740e, 0xb57614, 0x076678, 0x8f3f71, 0x427b58, 0xd5c4a1,
            0x928374, 0x9d0006, 0x79740e, 0xb57614, 0x076678, 0x8f3f71, 0x427b58, 0xebdbb2,
        ],
    ),
    scheme_of(
        "solarized-light",
        "Solarized Light",
        false,
        [0xfdf6e3, 0x586e75, 0x586e75, 0xe4dcc3],
        [
            0x073642, 0xdc322f, 0x859900, 0xb58900, 0x268bd2, 0xd33682, 0x2aa198, 0xd9d2bd,
            0x93a1a1, 0xcb4b16, 0x859900, 0xb58900, 0x268bd2, 0x6c71c4, 0x2aa198, 0xeee8d5,
        ],
    ),
];

/// The scheme saved as `id`, if this version still has it.
pub fn scheme(id: &str) -> Option<&'static Scheme> {
    SCHEMES.iter().find(|s| s.id == id)
}

impl Palette {
    /// xterm 256-colour palette entry `i`.
    pub fn indexed(&self, i: u8) -> Color32 {
        match i {
            0..=15 => self.ansi[i as usize],
            16..=231 => {
                let i = i - 16;
                let level = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
                Color32::from_rgb(level(i / 36), level((i / 6) % 6), level(i % 6))
            }
            232..=255 => {
                let v = 8 + (i - 232) * 10;
                Color32::from_rgb(v, v, v)
            }
        }
    }
}

fn luminance(c: Color32) -> f32 {
    let ch = |v: u8| {
        let v = v as f32 / 255.0;
        if v <= 0.040_45 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * ch(c.r()) + 0.7152 * ch(c.g()) + 0.0722 * ch(c.b())
}

/// WCAG 2 contrast ratio between two opaque colours (1.0 to 21.0).
pub fn contrast(a: Color32, b: Color32) -> f32 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// `fg`, moved towards black or white (whichever `bg` is not) just far
/// enough to read on `bg`. Programs pick colours for the ground they expect;
/// this keeps pale yellow legible on a light one.
pub fn readable(fg: Color32, bg: Color32, min: f32) -> Color32 {
    if contrast(fg, bg) >= min {
        return fg;
    }
    let target = if luminance(bg) > 0.18 { 0.0 } else { 255.0 };
    let mix = |k: f32| {
        let m = |v: u8| (v as f32 + (target - v as f32) * k).round() as u8;
        Color32::from_rgb(m(fg.r()), m(fg.g()), m(fg.b()))
    };
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..7 {
        let k = (lo + hi) / 2.0;
        if contrast(mix(k), bg) >= min {
            hi = k;
        } else {
            lo = k;
        }
    }
    mix(hi)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all() -> impl Iterator<Item = (&'static str, Palette)> {
        [("dark", DARK), ("light", LIGHT)]
            .into_iter()
            .chain(SCHEMES.iter().map(|s| (s.id, s.palette)))
    }

    #[test]
    fn text_reads_on_every_ground() {
        for (id, p) in all() {
            assert!(contrast(p.fg, p.bg) >= 4.5, "{id}: text on the ground");
            assert!(contrast(p.fg, p.selection) >= 3.0, "{id}: selected text");
            assert!(contrast(p.cursor, p.bg) >= 2.0, "{id}: cursor");
            assert_eq!(p.dark, luminance(p.bg) < 0.18, "{id}: dark flag");
        }
    }

    #[test]
    fn scheme_ids_are_unique_and_found() {
        for (i, s) in SCHEMES.iter().enumerate() {
            assert!(SCHEMES[..i].iter().all(|o| o.id != s.id), "{} twice", s.id);
            assert_eq!(scheme(s.id), Some(s));
        }
        assert_eq!(scheme("gone"), None);
    }

    #[test]
    fn readable_only_moves_what_does_not_read() {
        assert_eq!(readable(LIGHT.fg, LIGHT.bg, 3.0), LIGHT.fg);
        let yellow = hex(0xffff55);
        let fixed = readable(yellow, LIGHT.bg, 3.0);
        assert!(contrast(fixed, LIGHT.bg) >= 3.0);
        assert!(fixed.r() > fixed.b(), "still yellow: {fixed:?}");
        let navy = readable(hex(0x000080), DARK.bg, 3.0);
        assert!(contrast(navy, DARK.bg) >= 3.0);
        assert!(navy.b() > navy.r(), "still blue: {navy:?}");
    }

    #[test]
    fn xterm_cube_and_greys() {
        assert_eq!(DARK.indexed(196), Color32::from_rgb(255, 0, 0));
        assert_eq!(DARK.indexed(232), Color32::from_rgb(8, 8, 8));
        assert_eq!(DARK.indexed(1), DARK.ansi[1]);
    }
}
