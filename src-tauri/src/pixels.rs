//! RGBA crop and PNG encode. Shared by the overlay preview and both OCR backends.

use crate::geom::PxRect;

pub fn crop_rgba(src: &[u8], src_w: u32, src_h: u32, rect: PxRect) -> Result<Vec<u8>, String> {
    let need = (src_w as usize)
        .saturating_mul(src_h as usize)
        .saturating_mul(4);
    if src_w == 0 || src_h == 0 || src.len() < need {
        return Err("截图数据无效".into());
    }
    if rect.width == 0
        || rect.height == 0
        || rect.x.saturating_add(rect.width) > src_w
        || rect.y.saturating_add(rect.height) > src_h
    {
        return Err("选区超出画面".into());
    }
    let mut out = vec![0u8; rect.width as usize * rect.height as usize * 4];
    for row in 0..rect.height as usize {
        let src_off = ((rect.y as usize + row) * src_w as usize + rect.x as usize) * 4;
        let dst_off = row * rect.width as usize * 4;
        let n = rect.width as usize * 4;
        out[dst_off..dst_off + n].copy_from_slice(&src[src_off..src_off + n]);
    }
    Ok(out)
}

/// Crop a top-down BGRA buffer and hand OCR an RGBA image.
pub fn crop_bgra_as_rgba(
    src: &[u8],
    src_w: u32,
    src_h: u32,
    rect: PxRect,
) -> Result<Vec<u8>, String> {
    let cropped = crop_rgba(src, src_w, src_h, rect)?;
    let mut rgba = cropped;
    for pixel in rgba.chunks_exact_mut(4) {
        pixel.swap(0, 2);
        pixel[3] = 255;
    }
    Ok(rgba)
}

/// Turn an unrotated Desktop Duplication frame into desktop orientation.
///
/// `rotation` is `DXGI_MODE_ROTATION`: 0 and 1 leave the image alone, 2 rotates
/// 90° clockwise, 3 rotates 180°, 4 rotates 270° clockwise. `pitch` is the
/// source row stride in bytes and may be wider than `width * 4`.
pub fn orient_bgra(
    src: &[u8],
    width: u32,
    height: u32,
    pitch: usize,
    rotation: i32,
) -> Option<(Vec<u8>, u32, u32)> {
    if width == 0 || height == 0 {
        return None;
    }
    let tight = width as usize * 4;
    if pitch < tight {
        return None;
    }
    let rows = height as usize;
    if src.len() < pitch.saturating_mul(rows) {
        return None;
    }
    match rotation {
        0 | 1 => {
            if pitch == tight {
                return Some((src[..tight * rows].to_vec(), width, height));
            }
            let mut out = vec![0u8; tight * rows];
            for y in 0..rows {
                let from = y * pitch;
                let to = y * tight;
                out[to..to + tight].copy_from_slice(&src[from..from + tight]);
            }
            Some((out, width, height))
        }
        3 => {
            let mut out = vec![0u8; tight * rows];
            for y in 0..rows {
                for x in 0..width as usize {
                    let from = y * pitch + x * 4;
                    let to = ((rows - 1 - y) * width as usize + (width as usize - 1 - x)) * 4;
                    out[to..to + 4].copy_from_slice(&src[from..from + 4]);
                }
            }
            Some((out, width, height))
        }
        2 | 4 => {
            let dest_w = height;
            let dest_h = width;
            let mut out = vec![0u8; dest_w as usize * dest_h as usize * 4];
            for y in 0..rows {
                for x in 0..width as usize {
                    let from = y * pitch + x * 4;
                    let (dx, dy) = if rotation == 2 {
                        (height as usize - 1 - y, x)
                    } else {
                        (y, width as usize - 1 - x)
                    };
                    let to = (dy * dest_w as usize + dx) * 4;
                    out[to..to + 4].copy_from_slice(&src[from..from + 4]);
                }
            }
            Some((out, dest_w, dest_h))
        }
        _ => None,
    }
}

/// 32-bit bottom-up BMP. Pixels stay BGRA, which is what a browser's BMP
/// decoder expects, so the overlay does not inflate a PNG.
pub fn encode_bmp_bgra(bgra: &[u8], width: u32, height: u32) -> Result<Vec<u8>, String> {
    let row = width as usize * 4;
    let pixels = row.saturating_mul(height as usize);
    let need = (width as usize)
        .saturating_mul(height as usize)
        .saturating_mul(4);
    if width == 0 || height == 0 || bgra.len() < need || pixels != need {
        return Err("截图数据无效".into());
    }
    let file_size = 54usize + pixels;
    let mut out = vec![0u8; file_size];
    out[0] = b'B';
    out[1] = b'M';
    out[2..6].copy_from_slice(&(file_size as u32).to_le_bytes());
    out[10..14].copy_from_slice(&54u32.to_le_bytes());
    out[14..18].copy_from_slice(&40u32.to_le_bytes());
    out[18..22].copy_from_slice(&width.to_le_bytes());
    out[22..26].copy_from_slice(&(height as i32).to_le_bytes());
    out[26..28].copy_from_slice(&1u16.to_le_bytes());
    out[28..30].copy_from_slice(&32u16.to_le_bytes());
    for y in 0..height as usize {
        let src = (height as usize - 1 - y) * row;
        let dst = 54 + y * row;
        out[dst..dst + row].copy_from_slice(&bgra[src..src + row]);
    }
    Ok(out)
}

pub fn encode_png(rgba: &[u8], width: u32, height: u32) -> Result<Vec<u8>, String> {
    let need = (width as usize)
        .saturating_mul(height as usize)
        .saturating_mul(4);
    if width == 0 || height == 0 || rgba.len() < need {
        return Err("截图数据无效".into());
    }
    let mut cursor = std::io::Cursor::new(Vec::new());
    let mut encoder = png::Encoder::new(&mut cursor, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    let mut writer = encoder
        .write_header()
        .map_err(|err| format!("无法编码截图：{err}"))?;
    writer
        .write_image_data(&rgba[..need])
        .map_err(|err| format!("无法编码截图：{err}"))?;
    drop(writer);
    Ok(cursor.into_inner())
}

/// Any 8- or 16-bit PNG as straight RGBA.
pub fn decode_png_rgba(bytes: &[u8]) -> Result<(Vec<u8>, u32, u32), String> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().map_err(|err| format!("无法读取图片：{err}"))?;
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).map_err(|err| format!("无法读取图片：{err}"))?;
    let (width, height) = (info.width, info.height);
    let pixels = width as usize * height as usize;
    let data = &buf[..info.buffer_size()];
    let rgba = match info.color_type {
        png::ColorType::Rgba => data.to_vec(),
        png::ColorType::Rgb => data.chunks_exact(3).flat_map(|px| [px[0], px[1], px[2], 255]).collect(),
        png::ColorType::GrayscaleAlpha => data.chunks_exact(2).flat_map(|px| [px[0], px[0], px[0], px[1]]).collect(),
        png::ColorType::Grayscale => data.iter().flat_map(|&v| [v, v, v, 255]).collect(),
        png::ColorType::Indexed => return Err("无法读取图片：调色板没有展开".into()),
    };
    if width == 0 || height == 0 || rgba.len() < pixels * 4 {
        return Err("图片数据无效".into());
    }
    Ok((rgba, width, height))
}

/// Bilinear resize of a 4-channel image; the channel order is kept.
pub fn resample(src: &[u8], src_w: u32, src_h: u32, dst_w: u32, dst_h: u32) -> Vec<u8> {
    let (sw, sh) = (src_w.max(1) as usize, src_h.max(1) as usize);
    let (dw, dh) = (dst_w.max(1) as usize, dst_h.max(1) as usize);
    if (sw, sh) == (dw, dh) && src.len() >= sw * sh * 4 {
        return src[..sw * sh * 4].to_vec();
    }
    let mut out = vec![0u8; dw * dh * 4];
    let fx = sw as f64 / dw as f64;
    let fy = sh as f64 / dh as f64;
    for y in 0..dh {
        let sy = ((y as f64 + 0.5) * fy - 0.5).clamp(0.0, (sh - 1) as f64);
        let (y0, ty) = (sy.floor() as usize, sy.fract());
        let y1 = (y0 + 1).min(sh - 1);
        for x in 0..dw {
            let sx = ((x as f64 + 0.5) * fx - 0.5).clamp(0.0, (sw - 1) as f64);
            let (x0, tx) = (sx.floor() as usize, sx.fract());
            let x1 = (x0 + 1).min(sw - 1);
            let at = |px: usize, py: usize, c: usize| f64::from(src.get((py * sw + px) * 4 + c).copied().unwrap_or(0));
            for c in 0..4 {
                let top = at(x0, y0, c) * (1.0 - tx) + at(x1, y0, c) * tx;
                let bottom = at(x0, y1, c) * (1.0 - tx) + at(x1, y1, c) * tx;
                out[(y * dw + x) * 4 + c] = (top * (1.0 - ty) + bottom * ty).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    out
}

#[cfg_attr(not(test), allow(dead_code))]
pub fn encode_base64(data: &[u8]) -> String {
    const TABLE: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    let mut i = 0;
    while i + 3 <= data.len() {
        let n = ((data[i] as u32) << 16) | ((data[i + 1] as u32) << 8) | data[i + 2] as u32;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(TABLE[((n >> 6) & 63) as usize] as char);
        out.push(TABLE[(n & 63) as usize] as char);
        i += 3;
    }
    let rest = data.len() - i;
    if rest == 1 {
        let n = (data[i] as u32) << 16;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push('=');
        out.push('=');
    } else if rest == 2 {
        let n = ((data[i] as u32) << 16) | ((data[i + 1] as u32) << 8);
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(TABLE[((n >> 6) & 63) as usize] as char);
        out.push('=');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crop_keeps_the_pixel_the_scaled_drag_lands_on() {
        let mut rgba = vec![0u8; 4 * 2 * 4];
        let i = (0 * 4 + 2) * 4;
        rgba[i] = 255;
        rgba[i + 3] = 255;
        let rect = crate::geom::map_css_rect(
            crate::geom::LogicalRect {
                x: 1.0,
                y: 0.0,
                width: 1.0,
                height: 1.0,
            },
            2.0,
            1.0,
            4,
            2,
        )
        .unwrap();
        assert_eq!((rect.x, rect.y, rect.width, rect.height), (2, 0, 2, 2));
        let cropped = crop_rgba(&rgba, 4, 2, rect).unwrap();
        assert_eq!(cropped[0], 255);
        assert_eq!(cropped[3], 255);
        let png = encode_png(&cropped, rect.width, rect.height).unwrap();
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    }

    #[test]
    fn bmp_keeps_bgra_and_stores_the_bottom_row_first() {
        let bgra = [
            1, 2, 3, 255, // top-left
            4, 5, 6, 255, // top-right
            7, 8, 9, 255, // bottom-left
            10, 11, 12, 255, // bottom-right
        ];
        let bmp = encode_bmp_bgra(&bgra, 2, 2).unwrap();
        assert_eq!(&bmp[0..2], b"BM");
        assert_eq!(u32::from_le_bytes(bmp[10..14].try_into().unwrap()), 54);
        assert_eq!(i32::from_le_bytes(bmp[22..26].try_into().unwrap()), 2);
        assert_eq!(&bmp[54..62], &bgra[8..16]);
        assert_eq!(&bmp[62..70], &bgra[0..8]);
        let cropped = crop_bgra_as_rgba(
            &bgra,
            2,
            2,
            PxRect {
                x: 1,
                y: 0,
                width: 1,
                height: 1,
            },
        )
        .unwrap();
        assert_eq!(cropped, vec![6, 5, 4, 255]);
    }

    #[test]
    fn bmp_of_a_1080p_frame_is_a_copy_not_a_deflate() {
        let pixels = 1920usize * 1080 * 4;
        let bgra = vec![0u8; pixels];
        let started = std::time::Instant::now();
        let bmp = encode_bmp_bgra(&bgra, 1920, 1080).unwrap();
        let ms = started.elapsed().as_millis();
        assert_eq!(bmp.len(), 54 + pixels);
        assert!(ms < 80, "bmp 1080p took {ms} ms");
        eprintln!("[tip-bench] bmp 1920x1080 {ms} ms");
        let wide = vec![0u8; 2560 * 1440 * 4];
        let started = std::time::Instant::now();
        let bmp = encode_bmp_bgra(&wide, 2560, 1440).unwrap();
        let ms = started.elapsed().as_millis();
        assert_eq!(bmp.len(), 54 + wide.len());
        assert!(ms < 120, "bmp 1440p took {ms} ms");
        eprintln!("[tip-bench] bmp 2560x1440 {ms} ms");
    }

    #[test]
    fn orient_bgra_rotates_a_desktop_frame() {
        // 2×2 BGRA, row-major: A B / C D
        let src = [1, 0, 0, 255, 2, 0, 0, 255, 3, 0, 0, 255, 4, 0, 0, 255];
        let (same, w, h) = orient_bgra(&src, 2, 2, 8, 1).unwrap();
        assert_eq!((w, h), (2, 2));
        assert_eq!(same, src);
        let (turned, w, h) = orient_bgra(&src, 2, 2, 8, 2).unwrap();
        assert_eq!((w, h), (2, 2));
        // 90° clockwise: C A / D B
        assert_eq!(turned[0], 3);
        assert_eq!(turned[4], 1);
        assert_eq!(turned[8], 4);
        assert_eq!(turned[12], 2);
        let padded = [
            1, 0, 0, 255, 2, 0, 0, 255, 9, 9, 3, 0, 0, 255, 4, 0, 0, 255, 9, 9,
        ];
        let (tight, _, _) = orient_bgra(&padded, 2, 2, 10, 0).unwrap();
        assert_eq!(tight, src);
    }

    #[test]
    fn png_round_trips_and_resample_keeps_flat_colour() {
        let rgba = [10, 20, 30, 255, 40, 50, 60, 255, 70, 80, 90, 255, 100, 110, 120, 255];
        let png = encode_png(&rgba, 2, 2).unwrap();
        let (back, w, h) = decode_png_rgba(&png).unwrap();
        assert_eq!((w, h), (2, 2));
        assert_eq!(back, rgba);
        assert_eq!(resample(&rgba, 2, 2, 2, 2), rgba);
        let flat = [9u8, 8, 7, 255].repeat(16);
        let grown = resample(&flat, 4, 4, 7, 3);
        assert_eq!(grown.len(), 7 * 3 * 4);
        assert!(grown.chunks(4).all(|px| px == [9, 8, 7, 255]));
        assert!(decode_png_rgba(b"not a png").is_err());
    }

    #[test]
    fn base64_matches_the_standard_alphabet() {
        assert_eq!(encode_base64(b""), "");
        assert_eq!(encode_base64(b"f"), "Zg==");
        assert_eq!(encode_base64(b"fo"), "Zm8=");
        assert_eq!(encode_base64(b"foo"), "Zm9v");
    }
}
