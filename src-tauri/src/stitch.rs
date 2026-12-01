//! Stitching for 长截图 (scrolling capture), shared by both platforms.
//!
//! Stitching compares row hashes of consecutive frames. Rows that stay put at
//! the top and bottom (sticky headers, footers) are kept once; the middle band
//! is matched at every downward offset and only the newly revealed rows are
//! appended. The right edge is left out of the hash so a moving scrollbar
//! thumb does not break the match. Frames are BGRA.

/// Hard cap on the stitched height. A GDI DIB this tall is still fine, and it
/// bounds memory for a wide region.
const MAX_ROWS: usize = 30_000;
const MAX_BYTES: usize = 320 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// The first frame was stored.
    First,
    /// Nothing scrolled.
    Same,
    /// This many new rows were appended.
    Added(usize),
    /// No offset matched (scrolled up, or too far between two frames).
    Lost,
    /// The height cap was reached; further frames are ignored.
    Full,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Row {
    hash: u64,
    /// Every hashed pixel is the same colour. Such rows match anywhere, so
    /// they do not count as evidence for an offset.
    flat: bool,
}

pub struct Stitcher {
    width: usize,
    height: usize,
    /// Leading columns that are hashed. The rest is the scrollbar margin.
    cols: usize,
    out: Vec<u8>,
    prev: Vec<Row>,
    max_rows: usize,
    full: bool,
}

impl Stitcher {
    pub fn new(width: u32, height: u32, scale: f64) -> Self {
        let width = width as usize;
        let margin = if width >= 96 { (width / 8).min((20.0 * scale.max(1.0)).ceil() as usize) } else { 0 };
        let stride = width.max(1) * 4;
        Self {
            width,
            height: height as usize,
            cols: (width - margin).max(1).min(width.max(1)),
            out: Vec::new(),
            prev: Vec::new(),
            max_rows: MAX_ROWS.min(MAX_BYTES / stride).max(height as usize),
            full: false,
        }
    }

    pub fn width(&self) -> u32 {
        self.width as u32
    }

    pub fn rows(&self) -> usize {
        if self.width == 0 { 0 } else { self.out.len() / (self.width * 4) }
    }

    pub fn image(&self) -> &[u8] {
        &self.out
    }

    pub fn push(&mut self, frame: &[u8]) -> Step {
        let stride = self.width * 4;
        let h = self.height;
        if self.width == 0 || h == 0 || frame.len() < stride * h {
            return Step::Lost;
        }
        let frame = &frame[..stride * h];
        let rows = self.signatures(frame);
        if self.prev.is_empty() {
            self.out = frame.to_vec();
            self.prev = rows;
            return Step::First;
        }
        if self.full {
            return Step::Full;
        }
        if rows == self.prev {
            return Step::Same;
        }
        let cap = h / 3;
        let top = rows.iter().zip(&self.prev).take_while(|(a, b)| a == b).count().min(cap);
        let bottom = rows.iter().rev().zip(self.prev.iter().rev()).take_while(|(a, b)| a == b).count().min(cap);
        let band = h.saturating_sub(top + bottom);
        if band < 24 {
            // Only a thin strip changed (a caret, a hover): not a scroll.
            self.prev = rows;
            return Step::Same;
        }
        let Some(dy) = best_offset(&rows[top..h - bottom], &self.prev[top..h - bottom]) else {
            return Step::Lost;
        };
        if dy == 0 {
            self.prev = rows;
            return Step::Same;
        }
        let have = self.rows();
        if have + dy > self.max_rows {
            self.full = true;
            return Step::Full;
        }
        // The stitched image ends with the previous frame, whose last `bottom`
        // rows are the footer. Drop it, then append the revealed rows and the
        // footer again from this frame.
        self.out.truncate((have - bottom) * stride);
        self.out.extend_from_slice(&frame[(h - bottom - dy) * stride..]);
        self.prev = rows;
        Step::Added(dy)
    }

    fn signatures(&self, frame: &[u8]) -> Vec<Row> {
        let stride = self.width * 4;
        frame
            .chunks_exact(stride)
            .map(|line| {
                let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
                let mut flat = true;
                let first = u32::from_le_bytes([line[0], line[1], line[2], 0]);
                for px in line[..self.cols * 4].chunks_exact(4) {
                    let value = u32::from_le_bytes([px[0], px[1], px[2], 0]);
                    flat &= value == first;
                    hash = (hash ^ value as u64).wrapping_mul(0x0000_0100_0000_01b3);
                }
                Row { hash, flat }
            })
            .collect()
    }
}

/// Downward offset `dy` such that `now[i] == before[i + dy]` over the overlap.
/// `Some(0)` means the band did not move. Among offsets that match at least
/// 90% of rows, the one with the most matching non-flat rows wins, so the
/// smallest plausible step is preferred over a repeat of the same pattern.
fn best_offset(now: &[Row], before: &[Row]) -> Option<usize> {
    let m = now.len().min(before.len());
    let min_overlap = (m / 10).max(12);
    if m <= min_overlap {
        return None;
    }
    let mut best: Option<(usize, usize, f64)> = None;
    for dy in 0..=(m - min_overlap) {
        let overlap = m - dy;
        let allowed = overlap / 10;
        let mut missed = 0;
        let mut info = 0;
        for i in 0..overlap {
            let a = now[i];
            if a == before[i + dy] {
                if !a.flat {
                    info += 1;
                }
            } else {
                missed += 1;
                if missed > allowed {
                    break;
                }
            }
        }
        if missed > allowed || info < 2 {
            continue;
        }
        let score = 1.0 - missed as f64 / overlap as f64;
        let better = match best {
            None => true,
            Some((_, best_info, best_score)) => info > best_info || (info == best_info && score > best_score),
        };
        if better {
            best = Some((dy, info, score));
        }
    }
    best.map(|(dy, _, _)| dy)
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: usize = 200;

    fn noise(seed: &mut u64) -> u8 {
        *seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (*seed >> 33) as u8
    }

    fn rows(count: usize, seed: &mut u64) -> Vec<u8> {
        (0..count * W * 4).map(|_| noise(seed)).collect()
    }

    /// Viewport of `h` rows: fixed header, content from `offset`, fixed footer.
    /// The rightmost 10 columns are a "scrollbar" that changes every frame.
    fn viewport(header: &[u8], content: &[u8], footer: &[u8], offset: usize, h: usize, seed: &mut u64) -> Vec<u8> {
        let stride = W * 4;
        let middle = h - header.len() / stride - footer.len() / stride;
        let mut frame = Vec::new();
        frame.extend_from_slice(header);
        frame.extend_from_slice(&content[offset * stride..(offset + middle) * stride]);
        frame.extend_from_slice(footer);
        for row in frame.chunks_exact_mut(stride) {
            for byte in &mut row[(W - 10) * 4..] {
                *byte = noise(seed);
            }
        }
        frame
    }

    fn left_columns(image: &[u8]) -> Vec<u8> {
        image.chunks_exact(W * 4).flat_map(|row| row[..(W - 10) * 4].to_vec()).collect()
    }

    #[test]
    fn stitches_scrolled_frames_and_keeps_header_and_footer_once() {
        let mut seed = 7;
        let stride = W * 4;
        let (h, head, foot) = (200, 15, 10);
        let header = rows(head, &mut seed);
        let footer = rows(foot, &mut seed);
        let content = rows(900, &mut seed);
        let mut stitcher = Stitcher::new(W as u32, h as u32, 1.0);
        let offsets = [0, 30, 31, 90, 90, 150, 240, 390];
        let mut steps = Vec::new();
        for offset in offsets {
            steps.push(stitcher.push(&viewport(&header, &content, &footer, offset, h, &mut seed)));
        }
        assert_eq!(steps[0], Step::First);
        assert_eq!(steps[1], Step::Added(30));
        assert_eq!(steps[2], Step::Added(1));
        assert_eq!(steps[4], Step::Same);
        assert_eq!(steps[7], Step::Added(150));
        let middle = h - head - foot;
        let mut expected = Vec::new();
        expected.extend_from_slice(&header);
        expected.extend_from_slice(&content[..(390 + middle) * stride]);
        expected.extend_from_slice(&footer);
        assert_eq!(stitcher.rows(), head + 390 + middle + foot);
        assert_eq!(left_columns(stitcher.image()), left_columns(&expected));
    }

    #[test]
    fn scrolling_up_or_too_far_is_lost_and_later_frames_still_match() {
        let mut seed = 11;
        let h = 120;
        let content = rows(1000, &mut seed);
        let mut stitcher = Stitcher::new(W as u32, h as u32, 1.0);
        assert_eq!(stitcher.push(&viewport(&[], &content, &[], 100, h, &mut seed)), Step::First);
        assert_eq!(stitcher.push(&viewport(&[], &content, &[], 60, h, &mut seed)), Step::Lost);
        assert_eq!(stitcher.push(&viewport(&[], &content, &[], 400, h, &mut seed)), Step::Lost);
        assert_eq!(stitcher.push(&viewport(&[], &content, &[], 140, h, &mut seed)), Step::Added(40));
        assert_eq!(stitcher.rows(), h + 40);
    }

    #[test]
    fn blank_frames_do_not_stitch() {
        let h = 100;
        let white = vec![255u8; W * 4 * h];
        let mut stitcher = Stitcher::new(W as u32, h as u32, 1.0);
        assert_eq!(stitcher.push(&white), Step::First);
        assert_eq!(stitcher.push(&white), Step::Same);
        assert_eq!(stitcher.rows(), h);
    }
}
