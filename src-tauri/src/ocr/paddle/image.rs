//! RGBA resize, quad warp, and CHW normalization for the OCR models.

#[derive(Clone, Copy)]
pub struct Norm {
    pub scale: f32,
    pub mean: [f32; 3],
    pub std: [f32; 3],
}

pub const DET_NORM: Norm = Norm {
    scale: 1.0 / 255.0,
    mean: [0.485, 0.456, 0.406],
    std: [0.229, 0.224, 0.225],
};

pub const REC_NORM: Norm = Norm {
    scale: 1.0 / 255.0,
    mean: [0.5, 0.5, 0.5],
    std: [0.5, 0.5, 0.5],
};

pub fn resize_rgba(src: &[u8], sw: u32, sh: u32, dw: u32, dh: u32) -> Vec<u8> {
    if sw == 0 || sh == 0 || dw == 0 || dh == 0 {
        return Vec::new();
    }
    if sw == dw && sh == dh {
        return src[..(sw as usize * sh as usize * 4).min(src.len())].to_vec();
    }
    let mut out = vec![0u8; dw as usize * dh as usize * 4];
    for y in 0..dh {
        let fy = (y as f32 + 0.5) * sh as f32 / dh as f32 - 0.5;
        let y0 = fy.floor().clamp(0.0, sh as f32 - 1.0) as u32;
        let y1 = (y0 + 1).min(sh - 1);
        let ty = (fy - y0 as f32).clamp(0.0, 1.0);
        for x in 0..dw {
            let fx = (x as f32 + 0.5) * sw as f32 / dw as f32 - 0.5;
            let x0 = fx.floor().clamp(0.0, sw as f32 - 1.0) as u32;
            let x1 = (x0 + 1).min(sw - 1);
            let tx = (fx - x0 as f32).clamp(0.0, 1.0);
            let mut pixel = [0u8; 4];
            for channel in 0..4 {
                let p00 = sample(src, sw, x0, y0, channel);
                let p10 = sample(src, sw, x1, y0, channel);
                let p01 = sample(src, sw, x0, y1, channel);
                let p11 = sample(src, sw, x1, y1, channel);
                let top = p00 + (p10 - p00) * tx;
                let bot = p01 + (p11 - p01) * tx;
                pixel[channel] = (top + (bot - top) * ty).round().clamp(0.0, 255.0) as u8;
            }
            let offset = (y as usize * dw as usize + x as usize) * 4;
            out[offset..offset + 4].copy_from_slice(&pixel);
        }
    }
    out
}

fn sample(src: &[u8], width: u32, x: u32, y: u32, channel: usize) -> f32 {
    let offset = (y as usize * width as usize + x as usize) * 4 + channel;
    src.get(offset).copied().unwrap_or(0) as f32
}

pub fn to_chw(rgba: &[u8], width: u32, height: u32, norm: Norm) -> Vec<f32> {
    let n = width as usize * height as usize;
    let mut out = vec![0f32; n * 3];
    for index in 0..n {
        let pixel = index * 4;
        for channel in 0..3 {
            let value = rgba.get(pixel + channel).copied().unwrap_or(0) as f32 * norm.scale;
            out[channel * n + index] = (value - norm.mean[channel]) / norm.std[channel];
        }
    }
    out
}

pub fn rot180(rgba: &[u8], width: u32, height: u32) -> Vec<u8> {
    let n = width as usize * height as usize;
    let mut out = vec![0u8; n * 4];
    for index in 0..n {
        let from = (n - 1 - index) * 4;
        let to = index * 4;
        if from + 4 <= rgba.len() {
            out[to..to + 4].copy_from_slice(&rgba[from..from + 4]);
        }
    }
    out
}

/// Counterclockwise, matching NumPy `rot90`.
pub fn rot90_ccw(rgba: &[u8], width: u32, height: u32) -> (Vec<u8>, u32, u32) {
    let dw = height;
    let dh = width;
    let mut out = vec![0u8; dw as usize * dh as usize * 4];
    for y in 0..height {
        for x in 0..width {
            let nx = y;
            let ny = width - 1 - x;
            let from = (y as usize * width as usize + x as usize) * 4;
            let to = (ny as usize * dw as usize + nx as usize) * 4;
            if from + 4 <= rgba.len() && to + 4 <= out.len() {
                out[to..to + 4].copy_from_slice(&rgba[from..from + 4]);
            }
        }
    }
    (out, dw, dh)
}

pub fn warp_quad(src: &[u8], sw: u32, sh: u32, quad: [(f32, f32); 4]) -> (Vec<u8>, u32, u32) {
    let width = dist(quad[0], quad[1])
        .max(dist(quad[3], quad[2]))
        .round()
        .clamp(2.0, 4000.0) as u32;
    let height = dist(quad[0], quad[3])
        .max(dist(quad[1], quad[2]))
        .round()
        .clamp(2.0, 4000.0) as u32;
    let mut out = vec![0u8; width as usize * height as usize * 4];
    if sw == 0 || sh == 0 || src.len() < 4 {
        return (out, width, height);
    }
    for y in 0..height {
        let v = (y as f32 + 0.5) / height as f32;
        for x in 0..width {
            let u = (x as f32 + 0.5) / width as f32;
            let top = lerp(quad[0], quad[1], u);
            let bot = lerp(quad[3], quad[2], u);
            let (sx, sy) = lerp(top, bot, v);
            let pixel = bilinear(src, sw, sh, sx, sy);
            let offset = (y as usize * width as usize + x as usize) * 4;
            out[offset..offset + 4].copy_from_slice(&pixel);
        }
    }
    if height as f32 >= width as f32 * 1.5 {
        let (turned, tw, th) = rot90_ccw(&out, width, height);
        return (turned, tw, th);
    }
    (out, width, height)
}

fn dist(a: (f32, f32), b: (f32, f32)) -> f32 {
    let dx = a.0 - b.0;
    let dy = a.1 - b.1;
    (dx * dx + dy * dy).sqrt()
}

fn lerp(a: (f32, f32), b: (f32, f32), t: f32) -> (f32, f32) {
    (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t)
}

fn bilinear(src: &[u8], sw: u32, sh: u32, x: f32, y: f32) -> [u8; 4] {
    let x = x.clamp(0.0, sw as f32 - 1.0);
    let y = y.clamp(0.0, sh as f32 - 1.0);
    let x0 = x.floor() as u32;
    let y0 = y.floor() as u32;
    let x1 = (x0 + 1).min(sw - 1);
    let y1 = (y0 + 1).min(sh - 1);
    let tx = x - x0 as f32;
    let ty = y - y0 as f32;
    let mut pixel = [0u8; 4];
    for channel in 0..4 {
        let p00 = sample(src, sw, x0, y0, channel);
        let p10 = sample(src, sw, x1, y0, channel);
        let p01 = sample(src, sw, x0, y1, channel);
        let p11 = sample(src, sw, x1, y1, channel);
        let top = p00 + (p10 - p00) * tx;
        let bot = p01 + (p11 - p01) * tx;
        pixel[channel] = (top + (bot - top) * ty).round().clamp(0.0, 255.0) as u8;
    }
    pixel
}
