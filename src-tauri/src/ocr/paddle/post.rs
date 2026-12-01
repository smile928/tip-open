//! Detection-box geometry and CTC decode. No ONNX Runtime required.

#[derive(Debug, Clone, PartialEq)]
pub struct TextBox {
    pub quad: [(f32, f32); 4],
    pub score: f32,
}

pub fn upscale_factor(width: u32, height: u32) -> u32 {
    let short = width.min(height);
    if short == 0 || short >= 48 {
        return 1;
    }
    ((48.0 / short as f32).ceil() as u32).clamp(2, 3)
}

/// Longest side limited to 960, both sides rounded to a multiple of 32.
pub fn det_target_size(width: u32, height: u32) -> (u32, u32) {
    if width == 0 || height == 0 {
        return (32, 32);
    }
    let long = width.max(height) as f32;
    let ratio = if long > 960.0 { 960.0 / long } else { 1.0 };
    let tw = snap32((width as f32 * ratio).round());
    let th = snap32((height as f32 * ratio).round());
    (tw, th)
}

fn snap32(value: f32) -> u32 {
    let snapped = (value / 32.0).round() as u32 * 32;
    snapped.max(32)
}

pub fn rec_width(crop_w: u32, crop_h: u32) -> u32 {
    let height = crop_h.max(1) as f32;
    let natural = (48.0 * crop_w as f32 / height).round() as u32;
    natural.clamp(8, 1280).div_ceil(8) * 8
}

pub fn ctc_decode(
    probs: &[f32],
    steps: usize,
    classes: usize,
    charset: &[String],
) -> (String, f32) {
    if steps == 0 || classes == 0 || probs.len() < steps * classes {
        return (String::new(), 0.0);
    }
    let mut text = String::new();
    let mut last = 0usize;
    let mut score = 0.0;
    let mut count = 0u32;
    for step in 0..steps {
        let row = &probs[step * classes..(step + 1) * classes];
        let mut index = 0usize;
        let mut best = f32::MIN;
        for (item, value) in row.iter().enumerate() {
            if *value > best {
                best = *value;
                index = item;
            }
        }
        if index != 0 && index != last {
            if let Some(symbol) = charset.get(index - 1) {
                text.push_str(symbol);
                score += best;
                count += 1;
            }
        }
        last = index;
    }
    let mean = if count == 0 {
        0.0
    } else {
        score / count as f32
    };
    (text.trim().to_string(), mean)
}

pub fn db_boxes(pred: &[f32], map_w: u32, map_h: u32, scale_x: f32, scale_y: f32) -> Vec<TextBox> {
    let width = map_w as usize;
    let height = map_h as usize;
    if width == 0 || height == 0 || pred.len() < width * height {
        return Vec::new();
    }
    let probs = probability(pred, width * height);
    let mut seen = vec![false; width * height];
    let mut boxes = Vec::new();
    for y in 0..height {
        for x in 0..width {
            let start = y * width + x;
            if seen[start] || probs[start] < 0.3 {
                continue;
            }
            let mut stack = vec![(x, y)];
            seen[start] = true;
            let mut boundary = Vec::new();
            let mut score = 0.0;
            let mut count = 0u32;
            while let Some((cx, cy)) = stack.pop() {
                let index = cy * width + cx;
                score += probs[index];
                count += 1;
                let edge = cx == 0
                    || cy == 0
                    || cx + 1 == width
                    || cy + 1 == height
                    || neighbor_is_background(&probs, width, height, cx, cy);
                if edge {
                    boundary.push((cx as f32, cy as f32));
                }
                for (nx, ny) in [
                    (cx.wrapping_sub(1), cy),
                    (cx + 1, cy),
                    (cx, cy.wrapping_sub(1)),
                    (cx, cy + 1),
                ] {
                    if nx >= width || ny >= height {
                        continue;
                    }
                    let next = ny * width + nx;
                    if !seen[next] && probs[next] >= 0.3 {
                        seen[next] = true;
                        stack.push((nx, ny));
                    }
                }
            }
            if count < 12 || boundary.len() < 3 {
                continue;
            }
            let mean = score / count as f32;
            if mean < 0.6 {
                continue;
            }
            let hull = convex_hull(&boundary);
            let Some(rect) = min_area_rect(&hull) else {
                continue;
            };
            let expanded = unclip(rect, 1.5);
            let Some(rect) = min_area_rect(&expanded) else {
                continue;
            };
            let quad = order_quad(scale_quad(rect, scale_x, scale_y));
            let (bw, bh) = box_size(quad);
            if bw < 3.0 || bh < 3.0 {
                continue;
            }
            boxes.push(TextBox { quad, score: mean });
            if boxes.len() >= 1000 {
                return sort_boxes(boxes);
            }
        }
    }
    sort_boxes(boxes)
}

fn probability(pred: &[f32], n: usize) -> Vec<f32> {
    let sample = &pred[..n];
    let needs_sigmoid = sample.iter().any(|value| *value < -0.05 || *value > 1.05);
    if !needs_sigmoid {
        return sample.to_vec();
    }
    sample
        .iter()
        .map(|value| 1.0 / (1.0 + (-value).exp()))
        .collect()
}

fn neighbor_is_background(probs: &[f32], width: usize, height: usize, x: usize, y: usize) -> bool {
    [
        (x.wrapping_sub(1), y),
        (x + 1, y),
        (x, y.wrapping_sub(1)),
        (x, y + 1),
    ]
    .into_iter()
    .any(|(nx, ny)| nx >= width || ny >= height || probs[ny * width + nx] < 0.3)
}

fn scale_quad(quad: [(f32, f32); 4], scale_x: f32, scale_y: f32) -> [(f32, f32); 4] {
    quad.map(|(x, y)| (x * scale_x, y * scale_y))
}

fn box_size(quad: [(f32, f32); 4]) -> (f32, f32) {
    let width = dist(quad[0], quad[1]).max(dist(quad[3], quad[2]));
    let height = dist(quad[0], quad[3]).max(dist(quad[1], quad[2]));
    (width, height)
}

fn dist(a: (f32, f32), b: (f32, f32)) -> f32 {
    let dx = a.0 - b.0;
    let dy = a.1 - b.1;
    (dx * dx + dy * dy).sqrt()
}

fn sort_boxes(mut boxes: Vec<TextBox>) -> Vec<TextBox> {
    boxes.sort_by(|a, b| {
        a.quad[0]
            .1
            .total_cmp(&b.quad[0].1)
            .then(a.quad[0].0.total_cmp(&b.quad[0].0))
    });
    boxes
}

pub fn order_quad(mut pts: [(f32, f32); 4]) -> [(f32, f32); 4] {
    pts.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.total_cmp(&b.0)));
    let (tl, tr) = if pts[0].0 <= pts[1].0 {
        (pts[0], pts[1])
    } else {
        (pts[1], pts[0])
    };
    let (bl, br) = if pts[2].0 <= pts[3].0 {
        (pts[2], pts[3])
    } else {
        (pts[3], pts[2])
    };
    [tl, tr, br, bl]
}

fn convex_hull(points: &[(f32, f32)]) -> Vec<(f32, f32)> {
    let mut pts = points.to_vec();
    pts.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    pts.dedup_by(|a, b| (*a).0 == b.0 && (*a).1 == b.1);
    if pts.len() <= 2 {
        return pts;
    }
    let mut lower = Vec::new();
    for point in &pts {
        while lower.len() >= 2
            && cross(lower[lower.len() - 2], lower[lower.len() - 1], *point) <= 0.0
        {
            lower.pop();
        }
        lower.push(*point);
    }
    let mut upper = Vec::new();
    for point in pts.iter().rev() {
        while upper.len() >= 2
            && cross(upper[upper.len() - 2], upper[upper.len() - 1], *point) <= 0.0
        {
            upper.pop();
        }
        upper.push(*point);
    }
    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
}

fn cross(origin: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    (a.0 - origin.0) * (b.1 - origin.1) - (a.1 - origin.1) * (b.0 - origin.0)
}

fn min_area_rect(hull: &[(f32, f32)]) -> Option<[(f32, f32); 4]> {
    if hull.len() < 2 {
        return None;
    }
    if hull.len() == 2 {
        let a = hull[0];
        let b = hull[1];
        let dx = b.0 - a.0;
        let dy = b.1 - a.1;
        let len = (dx * dx + dy * dy).sqrt().max(1.0);
        let nx = -dy / len;
        let ny = dx / len;
        return Some(order_quad([
            (a.0 + nx, a.1 + ny),
            (b.0 + nx, b.1 + ny),
            (b.0 - nx, b.1 - ny),
            (a.0 - nx, a.1 - ny),
        ]));
    }
    let mut best_area = f32::MAX;
    let mut best = [(0.0, 0.0); 4];
    let n = hull.len();
    for index in 0..n {
        let (x0, y0) = hull[index];
        let (x1, y1) = hull[(index + 1) % n];
        let dx = x1 - x0;
        let dy = y1 - y0;
        let len = (dx * dx + dy * dy).sqrt().max(1e-3);
        let ux = dx / len;
        let uy = dy / len;
        let vx = -uy;
        let vy = ux;
        let mut min_u = f32::MAX;
        let mut max_u = f32::MIN;
        let mut min_v = f32::MAX;
        let mut max_v = f32::MIN;
        for (px, py) in hull {
            let u = px * ux + py * uy;
            let v = px * vx + py * vy;
            min_u = min_u.min(u);
            max_u = max_u.max(u);
            min_v = min_v.min(v);
            max_v = max_v.max(v);
        }
        let area = (max_u - min_u) * (max_v - min_v);
        if area < best_area {
            best_area = area;
            let corner = |u: f32, v: f32| (u * ux + v * vx, u * uy + v * vy);
            best = [
                corner(min_u, min_v),
                corner(max_u, min_v),
                corner(max_u, max_v),
                corner(min_u, max_v),
            ];
        }
    }
    Some(order_quad(best))
}

fn unclip(quad: [(f32, f32); 4], ratio: f32) -> [(f32, f32); 4] {
    let mut peri = 0.0;
    for index in 0..4 {
        peri += dist(quad[index], quad[(index + 1) % 4]);
    }
    let area = polygon_area(&quad).abs();
    let distance = if peri < 1.0 { 1.0 } else { area * ratio / peri };
    offset_quad(quad, distance)
}

fn polygon_area(pts: &[(f32, f32); 4]) -> f32 {
    let mut area = 0.0;
    for index in 0..4 {
        let next = (index + 1) % 4;
        area += pts[index].0 * pts[next].1 - pts[next].0 * pts[index].1;
    }
    area * 0.5
}

fn offset_quad(quad: [(f32, f32); 4], distance: f32) -> [(f32, f32); 4] {
    let cx = quad.iter().map(|point| point.0).sum::<f32>() / 4.0;
    let cy = quad.iter().map(|point| point.1).sum::<f32>() / 4.0;
    let mut origins = [(0.0, 0.0); 4];
    let mut dirs = [(0.0, 0.0); 4];
    for index in 0..4 {
        let a = quad[index];
        let b = quad[(index + 1) % 4];
        let dx = b.0 - a.0;
        let dy = b.1 - a.1;
        let len = (dx * dx + dy * dy).sqrt().max(1e-3);
        let mut nx = -dy / len;
        let mut ny = dx / len;
        let mx = (a.0 + b.0) * 0.5;
        let my = (a.1 + b.1) * 0.5;
        if (mx - cx) * nx + (my - cy) * ny < 0.0 {
            nx = -nx;
            ny = -ny;
        }
        origins[index] = (a.0 + nx * distance, a.1 + ny * distance);
        dirs[index] = (dx, dy);
    }
    let mut out = [(0.0, 0.0); 4];
    for index in 0..4 {
        let prev = (index + 3) % 4;
        out[index] = line_intersect(origins[prev], dirs[prev], origins[index], dirs[index]);
    }
    order_quad(out)
}

fn line_intersect(p: (f32, f32), d: (f32, f32), q: (f32, f32), e: (f32, f32)) -> (f32, f32) {
    let det = d.0 * e.1 - d.1 * e.0;
    if det.abs() < 1e-4 {
        return p;
    }
    let t = ((q.0 - p.0) * e.1 - (q.1 - p.1) * e.0) / det;
    (p.0 + t * d.0, p.1 + t * d.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_crops_are_upscaled_before_detection() {
        assert_eq!(upscale_factor(200, 40), 2);
        assert_eq!(upscale_factor(20, 80), 3);
        assert_eq!(upscale_factor(320, 48), 1);
        assert_eq!(upscale_factor(0, 10), 1);
    }

    #[test]
    fn detection_size_respects_limit_and_stride() {
        assert_eq!(det_target_size(100, 40), (96, 32));
        let (w, h) = det_target_size(2000, 1000);
        assert!(w <= 960 && h <= 960);
        assert_eq!(w % 32, 0);
        assert_eq!(h % 32, 0);
        let ratio = w as f32 / h as f32;
        assert!(ratio > 1.8 && ratio < 2.2);
    }

    #[test]
    fn ctc_merges_repeats_and_skips_blank() {
        let charset = vec!["你".into(), "好".into(), "A".into(), " ".into()];
        let classes = charset.len() + 1;
        let mut probs = vec![0.0; 5 * classes];
        probs[0] = 1.0;
        probs[classes + 1] = 0.9;
        probs[classes * 2 + 1] = 0.8;
        probs[classes * 3 + 2] = 0.7;
        probs[classes * 4] = 1.0;
        let (text, score) = ctc_decode(&probs, 5, classes, &charset);
        assert_eq!(text, "你好");
        assert!(score > 0.7 && score < 0.9);
    }

    #[test]
    fn a_bright_rectangle_becomes_one_box() {
        let width = 80u32;
        let height = 40u32;
        let mut pred = vec![0.0; (width * height) as usize];
        for y in 10..26 {
            for x in 12..60 {
                pred[(y * width + x) as usize] = 0.95;
            }
        }
        let boxes = db_boxes(&pred, width, height, 2.0, 2.0);
        assert_eq!(boxes.len(), 1, "{boxes:?}");
        let xs: Vec<f32> = boxes[0].quad.iter().map(|point| point.0).collect();
        let ys: Vec<f32> = boxes[0].quad.iter().map(|point| point.1).collect();
        let min_x = xs.iter().copied().fold(f32::MAX, f32::min);
        let max_x = xs.iter().copied().fold(f32::MIN, f32::max);
        let min_y = ys.iter().copied().fold(f32::MAX, f32::min);
        let max_y = ys.iter().copied().fold(f32::MIN, f32::max);
        assert!(min_x < 30.0 && max_x > 100.0, "{min_x}..{max_x}");
        assert!(min_y < 24.0 && max_y > 40.0, "{min_y}..{max_y}");
        assert!(boxes[0].score > 0.9);
    }
}
