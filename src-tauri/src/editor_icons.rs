#![cfg_attr(not(any(windows, test)), allow(dead_code))]

//! The screenshot toolbar's icons: a 24 grid with a 1.75 stroke and round
//! caps, the same set `views/icons.tsx` uses for the drawing and recording
//! bars.
//!
//! `currentColor` is substituted at raster time, and an `xmlns` is added so
//! usvg accepts the markup. There are no gradients or ids, so the macOS editor
//! page can inline them as they are. Rasterization is at the device-pixel size
//! (resvg) and cached per glyph, pixel size, and colour.

use std::sync::Mutex;

use resvg::tiny_skia::{self, Pixmap};
use resvg::usvg::{self, Tree};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Glyph {
    Rect = 0,
    Ellipse,
    Arrow,
    Line,
    Pen,
    Marker,
    Mosaic,
    Text,
    Badge,
    Undo,
    Redo,
    Confirm,
    Save,
    Pin,
    Ocr,
    Translate,
    Cancel,
    Picker,
    SizeThin,
    SizeMedium,
    SizeThick,
    Long,
    Note,
}

const COUNT: usize = Glyph::Note as usize + 1;

#[cfg_attr(not(test), allow(dead_code))]
pub const ALL: [Glyph; COUNT] = [
    Glyph::Rect,
    Glyph::Ellipse,
    Glyph::Arrow,
    Glyph::Line,
    Glyph::Pen,
    Glyph::Marker,
    Glyph::Mosaic,
    Glyph::Text,
    Glyph::Badge,
    Glyph::Undo,
    Glyph::Redo,
    Glyph::Confirm,
    Glyph::Save,
    Glyph::Pin,
    Glyph::Ocr,
    Glyph::Translate,
    Glyph::Cancel,
    Glyph::Picker,
    Glyph::SizeThin,
    Glyph::SizeMedium,
    Glyph::SizeThick,
    Glyph::Long,
    Glyph::Note,
];

const SVG: [&str; COUNT] = [
    r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><rect x="3.75" y="5.25" width="16.5" height="13.5" rx="2.5"/></svg>"#,
    r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><ellipse cx="12" cy="12" rx="9" ry="7.5"/></svg>"#,
    r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="M4 20 16.75 7.25"/><path d="M20.75 3.25 16.65 14.15 15.55 8.45 9.85 7.35Z" fill="currentColor" stroke-width="1.25"/></svg>"#,
    r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="M5 19 19 5"/></svg>"#,
    r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="M20.5 7.5a2.83 2.83 0 0 0-4-4L4.6 15.4a2 2 0 0 0-.5.85L3 20.1a.75.75 0 0 0 .9.9l3.85-1.1a2 2 0 0 0 .85-.5Z"/><path d="m14.5 5.5 4 4"/></svg>"#,
    r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="m8 12 7.75-7.75a2.47 2.47 0 0 1 3.5 3.5L11.5 15.5"/><path d="m8 12 3.5 3.5-2.25 2.25h-3l-.75-.75v-2.5Z"/><path d="M3.5 20.75h17"/></svg>"#,
    r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><rect x="4" y="4" width="16" height="16" rx="3"/><path fill="currentColor" stroke="none" d="M8 4h4v4H8zM16 4h1a3 3 0 0 1 3 3v1h-4zM4 8h4v4H4zM12 8h4v4h-4zM8 12h4v4H8zM16 12h4v4h-4zM4 16h4v4H7a3 3 0 0 1-3-3zM12 16h4v4h-4z"/></svg>"#,
    r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="M5.5 7.25V5.5h13v1.75"/><path d="M12 5.5v13"/><path d="M9.5 18.5h5"/></svg>"#,
    r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="8.75"/><path d="M10 9.5 12.5 7.75v8.5"/></svg>"#,
    r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="M8.5 14 3.75 9.25 8.5 4.5"/><path d="M3.75 9.25h11a5.5 5.5 0 0 1 0 11H11"/></svg>"#,
    r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="m15.5 14 4.75-4.75L15.5 4.5"/><path d="M20.25 9.25h-11a5.5 5.5 0 0 0 0 11H13"/></svg>"#,
    r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.25" stroke-linecap="round" stroke-linejoin="round"><path d="M5 12.5 9.75 17.25 19 7.5"/></svg>"#,
    r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="M12 4v10.5"/><path d="m7.5 10 4.5 4.5 4.5-4.5"/><path d="M4.5 15v2.5A2.5 2.5 0 0 0 7 20h10a2.5 2.5 0 0 0 2.5-2.5V15"/></svg>"#,
    r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="M12 16v5"/><path d="M8.5 3.75h7"/><path d="M9.75 3.75v5L6.5 12.25V16h11v-3.75l-3.25-3.5v-5"/></svg>"#,
    r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="M4 8.5V6.25A2.25 2.25 0 0 1 6.25 4H8.5"/><path d="M15.5 4h2.25A2.25 2.25 0 0 1 20 6.25V8.5"/><path d="M20 15.5v2.25A2.25 2.25 0 0 1 17.75 20H15.5"/><path d="M8.5 20H6.25A2.25 2.25 0 0 1 4 17.75V15.5"/><path d="M8.5 8.75h7"/><path d="M12 8.75v6.5"/></svg>"#,
    r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="M3.75 5.5h8.5"/><path d="M8 3.75V5.5"/><path d="M10.5 5.5c-.8 4-3.1 6.9-6.25 8.5"/><path d="M5.75 9c1.1 2 2.9 3.6 5.25 4.75"/><path d="m12.75 20.25 3.75-9 3.75 9"/><path d="M14.1 17.25h4.8"/></svg>"#,
    r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="M6.5 6.5 17.5 17.5"/><path d="M17.5 6.5 6.5 17.5"/></svg>"#,
    r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="M12 3.5a8.5 8.5 0 0 0 0 17c1.05 0 1.75-.8 1.75-1.75 0-.45-.15-.85-.45-1.15-.3-.3-.45-.7-.45-1.15 0-.95.75-1.7 1.7-1.7h2.2a3.75 3.75 0 0 0 3.75-3.75C20.5 7 16.7 3.5 12 3.5Z"/><circle cx="7.75" cy="11.25" r="1.25" fill="currentColor" stroke="none"/><circle cx="10.25" cy="7.5" r="1.25" fill="currentColor" stroke="none"/><circle cx="14.5" cy="7.5" r="1.25" fill="currentColor" stroke="none"/></svg>"#,
    r#"<svg viewBox="0 0 24 24" fill="currentColor"><circle cx="12" cy="12" r="2.5"/></svg>"#,
    r#"<svg viewBox="0 0 24 24" fill="currentColor"><circle cx="12" cy="12" r="4.5"/></svg>"#,
    r#"<svg viewBox="0 0 24 24" fill="currentColor"><circle cx="12" cy="12" r="7"/></svg>"#,
    r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><rect x="6" y="3.5" width="12" height="17" rx="2.5"/><path d="M12 7.75v7.5"/><path d="m9 12.5 3 3 3-3"/></svg>"#,
    r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"><path d="M14.5 20H6.25A2.25 2.25 0 0 1 4 17.75V6.25A2.25 2.25 0 0 1 6.25 4h11.5A2.25 2.25 0 0 1 20 6.25v8.25Z"/><path d="M14.5 20v-3.25a2.25 2.25 0 0 1 2.25-2.25H20"/><path d="M8 9h8"/><path d="M8 12.5h4"/></svg>"#,
];

struct Cached {
    glyph: u8,
    px: u16,
    rgb: u32,
    /// Premultiplied straight-from-resvg RGBA.
    rgba: Vec<u8>,
}

static CACHE: Mutex<Vec<Cached>> = Mutex::new(Vec::new());

pub fn source(glyph: Glyph) -> &'static str {
    SVG[glyph as usize]
}

/// Every glyph's markup, indexed by `Glyph as usize`. The macOS editor page
/// draws these itself.
pub fn sources() -> &'static [&'static str; COUNT] {
    &SVG
}

/// The glyph a toolbar button shows. Colour swatches have none.
pub fn for_button(id: crate::annotate::Btn) -> Option<Glyph> {
    use crate::annotate::{Btn, Tool};
    Some(match id {
        Btn::Tool(Tool::Rect) => Glyph::Rect,
        Btn::Tool(Tool::Ellipse) => Glyph::Ellipse,
        Btn::Tool(Tool::Arrow) => Glyph::Arrow,
        Btn::Tool(Tool::Line) => Glyph::Line,
        Btn::Tool(Tool::Pen) => Glyph::Pen,
        Btn::Tool(Tool::Marker) => Glyph::Marker,
        Btn::Tool(Tool::Mosaic) => Glyph::Mosaic,
        Btn::Tool(Tool::Text) => Glyph::Text,
        Btn::Tool(Tool::Badge) => Glyph::Badge,
        Btn::Undo => Glyph::Undo,
        Btn::Redo => Glyph::Redo,
        Btn::Copy => Glyph::Confirm,
        Btn::Save => Glyph::Save,
        Btn::Pin => Glyph::Pin,
        Btn::Long => Glyph::Long,
        Btn::Ocr => Glyph::Ocr,
        Btn::Translate => Glyph::Translate,
        Btn::Note => Glyph::Note,
        Btn::Apply => Glyph::Confirm,
        Btn::Cancel => Glyph::Cancel,
        Btn::Picker => Glyph::Picker,
        Btn::Size(0) => Glyph::SizeThin,
        Btn::Size(1) => Glyph::SizeMedium,
        Btn::Size(_) => Glyph::SizeThick,
        Btn::Color(_) => return None,
    })
}

/// Premultiplied RGBA at exactly `px` × `px` device pixels. `rgb` is `0xRRGGBB`.
pub fn raster(glyph: Glyph, px: u32, rgb: u32) -> Option<Vec<u8>> {
    let px = px.clamp(1, 256);
    let rgb = rgb & 0x00FF_FFFF;
    let key_px = px as u16;
    if let Ok(cache) = CACHE.lock() {
        if let Some(hit) = cache.iter().find(|item| item.glyph == glyph as u8 && item.px == key_px && item.rgb == rgb) {
            return Some(hit.rgba.clone());
        }
    }
    let rgba = render(glyph, px, rgb)?;
    if let Ok(mut cache) = CACHE.lock() {
        if cache.len() > 128 {
            cache.clear();
        }
        cache.push(Cached { glyph: glyph as u8, px: key_px, rgb, rgba: rgba.clone() });
    }
    Some(rgba)
}

fn render(glyph: Glyph, px: u32, rgb: u32) -> Option<Vec<u8>> {
    let hex = format!("#{rgb:06x}");
    let colored = source(glyph).replace("currentColor", &hex);
    let svg = colored.replacen("<svg ", r#"<svg xmlns="http://www.w3.org/2000/svg" "#, 1);
    let tree = Tree::from_str(&svg, &usvg::Options::default()).ok()?;
    let width = tree.size().width();
    let height = tree.size().height();
    if width <= 0.0 || height <= 0.0 {
        return None;
    }
    let mut pixmap = Pixmap::new(px, px)?;
    let transform = tiny_skia::Transform::from_scale(px as f32 / width, px as f32 / height);
    resvg::render(&tree, transform, &mut pixmap.as_mut());
    Some(pixmap.data().to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sources_share_one_grid_and_stroke() {
        for glyph in ALL {
            let svg = source(glyph);
            assert!(svg.starts_with(r#"<svg viewBox="0 0 24 24""#), "{glyph:?} is off the 24 grid");
            assert!(!svg.contains("<defs") && !svg.contains("id="), "{glyph:?} has ids the macOS page would share");
            if svg.contains(r#"stroke="currentColor""#) {
                let width = if glyph == Glyph::Confirm { r#"stroke-width="2.25""# } else { r#"stroke-width="1.75""# };
                assert!(svg.contains(width), "{glyph:?} stroke");
            }
        }
        assert!(source(Glyph::SizeThin).contains(r#"r="2.5""#));
        assert!(source(Glyph::SizeMedium).contains(r#"r="4.5""#));
        assert!(source(Glyph::SizeThick).contains(r#"r="7""#));
    }

    #[test]
    fn designer_svgs_rasterize_at_device_pixels() {
        for glyph in ALL {
            for px in [18u32, 36] {
                let rgba = raster(glyph, px, 0x00cb_d5e1).unwrap_or_else(|| panic!("raster {glyph:?}"));
                assert_eq!(rgba.len(), (px * px * 4) as usize);
                assert!(rgba.chunks(4).any(|px| px[3] > 0), "{glyph:?} produced an empty bitmap");
            }
        }
        let again = raster(Glyph::Rect, 18, 0x00cb_d5e1).unwrap();
        let first = raster(Glyph::Rect, 18, 0x00cb_d5e1).unwrap();
        assert_eq!(again, first);
        let green = raster(Glyph::Confirm, 36, 0x0022_c55e).unwrap();
        assert!(green.chunks(4).any(|px| px[3] > 200 && px[1] > px[0] && px[1] > px[2]));
        let thick = raster(Glyph::SizeThick, 32, 0x00ff_ffff).unwrap();
        let mid = thick[(16 * 32 + 16) * 4 + 3];
        assert!(mid > 200, "size dot centre alpha {mid}");
    }
}
