//! The colours every native surface paints with (screenshot toolbar, chips,
//! loupe, pin controls and menu, long-shot panel, recording countdown), one
//! set per theme. Each set mirrors its theme in styles.css, so the small tools
//! match the windows; [`crate::theme`] switches between them.

use std::sync::atomic::{AtomicBool, Ordering};

pub type Rgb = (u8, u8, u8);
/// A tone blended over a panel at an opacity out of 255.
pub type Plate = (Rgb, u8);

pub struct Palette {
    /// Panels and chips, as `--card`.
    pub base: Rgb,
    /// A button on a panel, at rest and under the pointer.
    pub raised: Rgb,
    pub hover: Rgb,
    /// `ink` at 14% over `base`, for edges drawn solid.
    pub edge: Rgb,
    /// `ink` at 8% over `base`, between groups.
    pub sep: Rgb,
    /// The well an image sits in, as `--fill-sink`.
    pub sink: Rgb,
    pub ink: Rgb,
    pub muted: Rgb,
    pub faint: Rgb,
    /// The current tool and an option that is on, as `--accent`.
    pub accent: Rgb,
    pub on_accent: Rgb,
    /// The one primary button, as `--primary`, and as `--primary-press` under the pointer.
    pub primary: Rgb,
    pub primary_hover: Rgb,
    pub on_primary: Rgb,
    pub amber: Rgb,
    pub danger: Rgb,
    /// Plates over a panel: a button under the pointer, an option that is on,
    /// the current tool, 取消 under the pointer, a rule between groups, and the
    /// well under the sizes.
    pub hover_plate: Plate,
    pub on_plate: Plate,
    pub tool_plate: Plate,
    pub cancel_plate: Plate,
    pub rule: Plate,
    pub well: Plate,
    /// Opacity of the black shadow under a floating bar.
    pub shadow: u8,
}

const WHITE: Rgb = (0xff, 0xff, 0xff);

pub const DARK: Palette = Palette {
    base: (0x1c, 0x1a, 0x17),
    raised: (0x27, 0x24, 0x20),
    hover: (0x31, 0x2d, 0x29),
    edge: (0x3a, 0x37, 0x34),
    sep: (0x2e, 0x2b, 0x27),
    sink: (0x10, 0x0f, 0x0d),
    ink: (0xef, 0xeb, 0xe6),
    muted: (0xaa, 0xa3, 0x9b),
    faint: (0x8b, 0x84, 0x7c),
    accent: (0xf5, 0x9e, 0x42),
    on_accent: (0x1c, 0x12, 0x05),
    primary: (0xf5, 0x9e, 0x42),
    primary_hover: (0xf8, 0xb4, 0x6d),
    on_primary: (0x1c, 0x12, 0x05),
    amber: (0xfa, 0xcc, 0x15),
    danger: (0xe5, 0x48, 0x4d),
    hover_plate: (WHITE, 34),
    on_plate: (WHITE, 46),
    tool_plate: ((0xf5, 0x9e, 0x42), 46),
    cancel_plate: ((0xe5, 0x48, 0x4d), 60),
    rule: (WHITE, 46),
    well: ((0x00, 0x00, 0x00), 64),
    shadow: 64,
};

pub const LIGHT: Palette = Palette {
    base: WHITE,
    raised: (0xf3, 0xf0, 0xeb),
    hover: (0xe6, 0xe3, 0xde),
    edge: (0xdf, 0xdf, 0xde),
    sep: (0xed, 0xed, 0xec),
    sink: (0xf3, 0xf0, 0xeb),
    ink: (0x1c, 0x19, 0x17),
    muted: (0x57, 0x53, 0x4e),
    faint: (0x78, 0x71, 0x6c),
    accent: (0xc4, 0x51, 0x0c),
    on_accent: WHITE,
    primary: (0xd2, 0x56, 0x0e),
    primary_hover: (0xb4, 0x47, 0x0a),
    on_primary: WHITE,
    // The dark theme's yellow is unreadable on white; this one is 5:1.
    amber: (0xb4, 0x53, 0x09),
    danger: (0xdc, 0x26, 0x26),
    hover_plate: ((0x1c, 0x19, 0x17), 14),
    on_plate: ((0x1c, 0x19, 0x17), 22),
    tool_plate: ((0xc4, 0x51, 0x0c), 30),
    cancel_plate: ((0xdc, 0x26, 0x26), 28),
    rule: ((0x1c, 0x19, 0x17), 30),
    well: ((0x1c, 0x19, 0x17), 12),
    shadow: 28,
};

/// The capture frame, crosshair, and handles, as `--capture`. They are drawn
/// on the screen itself, so they stay the same in both themes.
pub const CAPTURE: Rgb = (0xf5, 0x9e, 0x42);
/// The 录屏 frame, on the screen like [`CAPTURE`].
pub const RECORDING: Rgb = (0xe5, 0x48, 0x4d);

static LIGHT_THEME: AtomicBool = AtomicBool::new(false);

/// Follows the theme from settings; the next paint uses it.
pub fn set_light(light: bool) {
    LIGHT_THEME.store(light, Ordering::Relaxed);
}

pub fn current() -> &'static Palette {
    if LIGHT_THEME.load(Ordering::Relaxed) { &LIGHT } else { &DARK }
}

/// 0x00RRGGBB, the form `editor_icons::raster` takes.
pub const fn hex(c: Rgb) -> u32 {
    (c.0 as u32) << 16 | (c.1 as u32) << 8 | c.2 as u32
}

/// GDI COLORREF, 0x00BBGGRR.
pub const fn cref(c: Rgb) -> u32 {
    (c.2 as u32) << 16 | (c.1 as u32) << 8 | c.0 as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    const STYLES: &str = include_str!("../../src/styles.css");

    /// The `{ ... }` body that follows `selector` in styles.css.
    fn block(selector: &str) -> &'static str {
        let start = STYLES.find(&format!("{selector} {{")).unwrap_or_else(|| panic!("{selector} not in styles.css"));
        let body = &STYLES[start..];
        &body[..body.find("\n}").unwrap()]
    }

    fn token(block: &str, name: &str) -> Rgb {
        let line = block
            .lines()
            .find(|line| line.trim_start().starts_with(&format!("{name}:")))
            .unwrap_or_else(|| panic!("{name} missing"));
        let hex = line.split('#').nth(1).unwrap_or_else(|| panic!("{name} is not a hex colour"));
        let value = u32::from_str_radix(&hex[..6], 16).unwrap();
        ((value >> 16) as u8, (value >> 8) as u8, value as u8)
    }

    #[test]
    fn each_set_mirrors_its_theme_in_styles_css() {
        for (palette, selector) in [(&LIGHT, ":root"), (&DARK, ":root[data-theme=\"dark\"]")] {
            let css = block(selector);
            assert_eq!(palette.base, token(css, "--card"), "{selector} --card");
            assert_eq!(palette.raised, token(css, "--raised"), "{selector} --raised");
            assert_eq!(palette.ink, token(css, "--ink"), "{selector} --ink");
            assert_eq!(palette.muted, token(css, "--muted"), "{selector} --muted");
            assert_eq!(palette.faint, token(css, "--faint"), "{selector} --faint");
            assert_eq!(palette.accent, token(css, "--accent"), "{selector} --accent");
            assert_eq!(palette.on_accent, token(css, "--on-accent"), "{selector} --on-accent");
            assert_eq!(palette.primary, token(css, "--primary"), "{selector} --primary");
            assert_eq!(palette.primary_hover, token(css, "--primary-press"), "{selector} --primary-press");
            assert_eq!(palette.on_primary, token(css, "--on-primary"), "{selector} --on-primary");
            assert_eq!(palette.danger, token(css, "--danger"), "{selector} --danger");
        }
        assert_eq!(CAPTURE, token(block(":root"), "--capture"));
        assert_eq!(DARK.sink, token(block(":root[data-theme=\"dark\"]"), "--fill-sink"));
    }
}
