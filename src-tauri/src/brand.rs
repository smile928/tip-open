//! Tip's icons, from two sources and nowhere else:
//!
//! - `icons/icon-source.png`: the app icon. `npx tauri icon
//!   src-tauri/icons/icon-source.png` writes every bundle size (`32x32.png`,
//!   `128x128@2x.png`, `.icns`, `.ico`, ...) from it. The pages import those
//!   files through `src/brand.tsx`; the core reads them here.
//! - `icons/tray-template.svg`: the one-colour pelican glyph. It is drawn at
//!   the pixel size each place needs (menu-bar template, MyDockFinder tray),
//!   so there are no hand-made bitmaps to fall out of date.

use resvg::tiny_skia::Pixmap;
use resvg::usvg::{self, Tree};

/// The app icon at 32 px, for the Windows tray tile.
pub const APP_32: &[u8] = include_bytes!("../icons/32x32.png");

const GLYPH_SVG: &str = include_str!("../icons/tray-template.svg");

/// The pouch, the round lower half of the beak, in red: a newer version is
/// waiting. The pouch path of `tray-template.svg` with its beak-line cut,
/// same canvas and group transform.
const GLYPH_POUCH_SVG: &str = r##"<svg width="22" height="22" viewBox="0 0 24 24" xmlns="http://www.w3.org/2000/svg">
  <defs>
    <mask id="m" maskUnits="userSpaceOnUse" x="0" y="0" width="24" height="24">
      <g transform="translate(12 12) scale(.86) translate(-12.1 -13.3)">
        <path d="M11.4 10.5 L20.6 10 Q18.2 18.6 11.6 16.6 Q9.4 15.8 8.9 13 Z" fill="#fff"/>
        <path d="M12 10.55 L20.3 10.05" stroke="#000" stroke-width=".8" stroke-linecap="round"/>
      </g>
    </mask>
  </defs>
  <rect width="24" height="24" fill="#ff453a" mask="url(#m)"/>
</svg>"##;

/// Where the pouch is on the app icon (`icon-source.png`, 1024 units): under
/// the beak line, right of a curve from the corner of the mouth to the chin.
/// The icon has no outline there, so [`paint_app_pouch`] keeps only the light
/// body inside it; the beak line and the dark tile stay as they are.
const APP_POUCH_SVG: &str = r##"<svg width="1024" height="1024" viewBox="0 0 1024 1024" xmlns="http://www.w3.org/2000/svg">
  <path d="M578 483 Q750 513 1024 474 L1024 1024 L556 1024 L552 836 C522 740 526 590 578 483 Z" fill="#fff"/>
</svg>"##;

const POUCH_RED: [f32; 3] = [255.0, 69.0, 58.0];

/// The glyph in white on transparency, `px` × `px`, as straight RGBA.
pub fn glyph_rgba(px: u32) -> Result<(Vec<u8>, u32, u32), String> {
    let px = px.clamp(8, 512);
    let tree = Tree::from_str(GLYPH_SVG, &usvg::Options::default()).map_err(|err| err.to_string())?;
    let size = tree.size();
    let transform = resvg::tiny_skia::Transform::from_scale(
        px as f32 / size.width(),
        px as f32 / size.height(),
    );
    render_straight(&tree, px, transform)
}

/// The glyph scaled up until its drawn shape, not its padded canvas, fills
/// `px`. The menu-bar template keeps the canvas margin macOS expects; a
/// Windows tray cell has none, so the same bitmap reads small next to the
/// neighbouring app icons.
pub fn glyph_rgba_filled(px: u32) -> Result<(Vec<u8>, u32, u32), String> {
    let px = px.clamp(8, 512);
    let tree = Tree::from_str(GLYPH_SVG, &usvg::Options::default()).map_err(|err| err.to_string())?;
    match filled_transform(&tree, px)? {
        Some(transform) => render_straight(&tree, px, transform),
        None => glyph_rgba(px),
    }
}

/// The red pouch for [`glyph_rgba`] (the menu-bar template), same canvas, to
/// lay over it with [`paint_over`].
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn glyph_pouch_rgba(px: u32) -> Result<Vec<u8>, String> {
    let px = px.clamp(8, 512);
    let pouch = Tree::from_str(GLYPH_POUCH_SVG, &usvg::Options::default()).map_err(|err| err.to_string())?;
    Ok(render_straight(&pouch, px, scale_to(&pouch, px))?.0)
}

/// Turns the pouch of the app icon red in place: straight RGBA, `width` square.
/// The red keeps the body's shading, so the pouch still looks round.
pub fn paint_app_pouch(icon: &mut [u8], width: u32) -> Result<(), String> {
    let px = width.clamp(8, 1024);
    let area = Tree::from_str(APP_POUCH_SVG, &usvg::Options::default()).map_err(|err| err.to_string())?;
    let (area, ..) = render_straight(&area, px, scale_to(&area, px))?;
    for (pixel, inside) in icon.chunks_exact_mut(4).zip(area.chunks_exact(4)) {
        let luma = (0.299 * f32::from(pixel[0]) + 0.587 * f32::from(pixel[1]) + 0.114 * f32::from(pixel[2])) / 255.0;
        // The body is light grey, the tile and the beak line near black.
        let body = ((luma - 0.32) / 0.28).clamp(0.0, 1.0);
        let amount = body * f32::from(inside[3]) / 255.0;
        if amount <= 0.0 {
            continue;
        }
        let shade = (luma / 0.82).clamp(0.6, 1.08);
        for (channel, red) in pixel[..3].iter_mut().zip(POUCH_RED) {
            let target = (red * shade).min(255.0);
            *channel = (f32::from(*channel) * (1.0 - amount) + target * amount).round() as u8;
        }
    }
    Ok(())
}

fn scale_to(tree: &Tree, px: u32) -> resvg::tiny_skia::Transform {
    resvg::tiny_skia::Transform::from_scale(px as f32 / tree.size().width(), px as f32 / tree.size().height())
}

/// `top` over `base`, both straight RGBA of the same size.
pub fn paint_over(base: &mut [u8], top: &[u8]) {
    for (dst, src) in base.chunks_exact_mut(4).zip(top.chunks_exact(4)) {
        let ta = f32::from(src[3]) / 255.0;
        if ta <= 0.0 {
            continue;
        }
        let ba = f32::from(dst[3]) / 255.0;
        let out = ta + ba * (1.0 - ta);
        for channel in 0..3 {
            let mixed = (f32::from(src[channel]) * ta + f32::from(dst[channel]) * ba * (1.0 - ta)) / out;
            dst[channel] = mixed.round().clamp(0.0, 255.0) as u8;
        }
        dst[3] = (out * 255.0).round().clamp(0.0, 255.0) as u8;
    }
}

/// Scale and offset that make the glyph's drawn shape fill `px`. `None` when
/// the glyph draws nothing.
fn filled_transform(tree: &Tree, px: u32) -> Result<Option<resvg::tiny_skia::Transform>, String> {
    use resvg::tiny_skia::Transform;
    let size = tree.size();
    // Measure the shape on a 4× canvas, then fit its box into the final one.
    let probe_px = px * 4;
    let k = probe_px as f32 / size.width();
    let mut probe = Pixmap::new(probe_px, probe_px).ok_or("无法分配图标")?;
    resvg::render(tree, Transform::from_scale(k, size.height().recip() * probe_px as f32), &mut probe.as_mut());
    let (mut x0, mut y0, mut x1, mut y1) = (probe_px, probe_px, 0, 0);
    for (index, pixel) in probe.data().chunks_exact(4).enumerate() {
        if pixel[3] > 8 {
            let (x, y) = (index as u32 % probe_px, index as u32 / probe_px);
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x + 1);
            y1 = y1.max(y + 1);
        }
    }
    if x1 <= x0 || y1 <= y0 {
        return Ok(None);
    }
    // Box and centre in SVG units.
    let to_svg = |value: u32| value as f32 / k;
    let (cx, cy) = (to_svg(x0 + x1) / 2.0, to_svg(y0 + y1) / 2.0);
    let extent = to_svg((x1 - x0).max(y1 - y0));
    let scale = px as f32 * 0.96 / extent;
    Ok(Some(Transform::from_row(
        scale,
        0.0,
        0.0,
        scale,
        px as f32 / 2.0 - scale * cx,
        px as f32 / 2.0 - scale * cy,
    )))
}

fn render_straight(tree: &Tree, px: u32, transform: resvg::tiny_skia::Transform) -> Result<(Vec<u8>, u32, u32), String> {
    let mut pixmap = Pixmap::new(px, px).ok_or("无法分配图标")?;
    resvg::render(tree, transform, &mut pixmap.as_mut());
    // tiny-skia is premultiplied; tray icons want straight alpha.
    let mut rgba = pixmap.take();
    for pixel in rgba.chunks_exact_mut(4) {
        let alpha = u32::from(pixel[3]);
        if alpha == 0 || alpha == 255 {
            continue;
        }
        for channel in &mut pixel[..3] {
            *channel = ((u32::from(*channel) * 255 + alpha / 2) / alpha).min(255) as u8;
        }
    }
    Ok((rgba, px, px))
}

#[cfg(test)]
mod tests {
    use super::{glyph_pouch_rgba, glyph_rgba, glyph_rgba_filled, paint_app_pouch, paint_over};

    fn red(pixel: &[u8]) -> bool {
        pixel[3] > 200 && pixel[0] > 180 && pixel[1] < 120 && pixel[2] < 120
    }

    /// Rows that hold any red pixel, top and bottom.
    fn red_rows(rgba: &[u8], px: u32) -> (u32, u32) {
        let rows: Vec<u32> = (0..px)
            .filter(|y| (0..px).any(|x| red(&rgba[((y * px + x) * 4) as usize..][..4])))
            .collect();
        (rows[0], *rows.last().unwrap())
    }

    #[test]
    fn the_pouch_below_the_beak_turns_red_and_nothing_else() {
        for px in [16, 22, 32, 44] {
            let (mut glyph, ..) = glyph_rgba(px).unwrap();
            let pouch = glyph_pouch_rgba(px).unwrap();
            let outside = pouch
                .chunks_exact(4)
                .zip(glyph.chunks_exact(4))
                .filter(|(p, g)| p[3] > 128 && g[3] == 0)
                .count();
            assert_eq!(outside, 0, "{px}px: red off the glyph");
            paint_over(&mut glyph, &pouch);
            let count = glyph.chunks_exact(4).filter(|p| red(p)).count() as u32;
            // A round pouch, not a slit: a real share of the glyph and several rows tall.
            assert!(count >= px * px / 30, "{px}px pouch has {count} red pixels");
            let (top, bottom) = red_rows(&glyph, px);
            if px >= 22 {
                assert!(bottom - top >= px / 6, "{px}px pouch is only {} rows tall", bottom - top + 1);
            }
        }
        let (plain, width, _) = crate::tray::colored_rgba(false).unwrap();
        let (marked, ..) = crate::tray::colored_rgba(true).unwrap();
        let changed: Vec<usize> = (0..plain.len() / 4).filter(|&i| plain[i * 4..i * 4 + 4] != marked[i * 4..i * 4 + 4]).collect();
        assert!(changed.iter().all(|&i| plain[i * 4 + 3] > 0), "red outside the icon");
        assert!(changed.iter().all(|&i| (i as u32 % width) >= width / 2), "red reached the head");
        assert!(marked.chunks_exact(4).filter(|p| red(p)).count() as u32 >= width * width / 16);
        let mut copy = plain.clone();
        paint_app_pouch(&mut copy, width).unwrap();
        assert_eq!(copy, marked);
    }

    /// Writes the tray icons with and without the red pouch:
    /// `TIP_SHOTS=… cargo test --lib brand::tests::mouth_to_png -- --ignored`.
    #[test]
    #[ignore]
    fn mouth_to_png() {
        let dir = std::path::PathBuf::from(std::env::var("TIP_SHOTS").expect("TIP_SHOTS"));
        let save = |name: &str, rgba: &[u8], px: u32| {
            let file = std::fs::File::create(dir.join(name)).unwrap();
            let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), px, px);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder.write_header().unwrap().write_image_data(rgba).unwrap();
        };
        let (icon, width, _) = crate::tray::colored_rgba(true).unwrap();
        save("tray-color-32-update.png", &icon, width);
        for name in ["128x128.png", "icon-source.png"] {
            let source = std::fs::read(format!("{}/icons/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap();
            let mut decoder = png::Decoder::new(std::io::Cursor::new(source));
            decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::ALPHA);
            let mut reader = decoder.read_info().unwrap();
            let mut buf = vec![0; reader.output_buffer_size()];
            let info = reader.next_frame(&mut buf).unwrap();
            let mut big = buf[..info.buffer_size()].to_vec();
            paint_app_pouch(&mut big, info.width).unwrap();
            save(&format!("tray-color-{}-update.png", info.width), &big, info.width);
        }
        for px in [44, 128] {
            let (mut glyph, ..) = glyph_rgba(px).unwrap();
            for pixel in glyph.chunks_exact_mut(4) {
                pixel[..3].copy_from_slice(&[0, 0, 0]);
            }
            paint_over(&mut glyph, &glyph_pouch_rgba(px).unwrap());
            save(&format!("menubar-black-{px}-update.png"), &glyph, px);
        }
    }

    #[test]
    fn the_glyph_draws_white_at_every_tray_size() {
        for px in [16, 20, 22, 24, 32, 40, 44, 48, 66] {
            let (rgba, width, height) = glyph_rgba(px).unwrap();
            assert_eq!((width, height), (px, px));
            let solid: Vec<_> = rgba.chunks_exact(4).filter(|pixel| pixel[3] == 255).collect();
            assert!(solid.len() as u32 > px * px / 8, "{px}px glyph is nearly empty");
            assert!(solid.iter().all(|pixel| pixel[..3] == [255, 255, 255]));
            // The eye is cut out of the head, so the glyph is not a plain blob.
            assert!(rgba.chunks_exact(4).any(|pixel| pixel[3] == 0));
        }
    }

    #[test]
    fn the_filled_glyph_reaches_the_canvas_edges() {
        for px in [16, 24, 32, 48] {
            let (rgba, width, height) = glyph_rgba_filled(px).unwrap();
            assert_eq!((width, height), (px, px));
            let rows: Vec<u32> = (0..px)
                .filter(|y| (0..px).any(|x| rgba[((y * px + x) * 4 + 3) as usize] > 8))
                .collect();
            let cols: Vec<u32> = (0..px)
                .filter(|x| (0..px).any(|y| rgba[((y * px + x) * 4 + 3) as usize] > 8))
                .collect();
            let span = (rows.last().unwrap() - rows[0] + 1).max(cols.last().unwrap() - cols[0] + 1);
            assert!(span as f32 >= px as f32 * 0.9, "{px}px glyph spans only {span}");
            assert!(rgba.chunks_exact(4).filter(|p| p[3] > 0).all(|p| p[..3] == [255, 255, 255]));
        }
    }

    #[test]
    fn only_this_module_embeds_icon_files() {
        fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
            for entry in std::fs::read_dir(dir).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, out);
                } else if path.extension().is_some_and(|ext| ext == "rs") {
                    out.push(path);
                }
            }
        }
        let mut sources = Vec::new();
        walk(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src").as_path(), &mut sources);
        let offenders: Vec<_> = sources
            .iter()
            .filter(|path| !path.ends_with("brand.rs"))
            .filter(|path| {
                let text = std::fs::read_to_string(path).unwrap_or_default();
                text.contains("icons/") && (text.contains("include_bytes!") || text.contains("include_str!"))
            })
            .collect();
        assert!(offenders.is_empty(), "icons embedded outside brand.rs: {offenders:?}");
    }

    #[test]
    fn the_app_icon_is_a_32px_png() {
        let decoder = png::Decoder::new(std::io::Cursor::new(super::APP_32));
        let reader = decoder.read_info().unwrap();
        assert_eq!((reader.info().width, reader.info().height), (32, 32));
    }
}

