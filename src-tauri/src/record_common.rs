//! 录屏 pieces shared by the Windows and macOS recorders: settings and the
//! audio resampler.

use std::collections::VecDeque;

use tauri::{AppHandle, Manager, Runtime};

/// 录屏 settings from `config.json`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Settings {
    /// Cap on the short side; `None` keeps the region's size.
    pub short_side: Option<u32>,
    /// Bits per pixel per frame.
    pub bpp: f64,
    pub fps: u32,
}

impl Settings {
    pub fn load<R: Runtime>(app: &AppHandle<R>) -> Self {
        let config = app
            .path()
            .app_config_dir()
            .ok()
            .and_then(|dir| crate::config::load_from(&dir.join("config.json")).ok())
            .unwrap_or_default();
        Self::from_config(&config)
    }

    pub fn from_config(config: &crate::config::AppConfig) -> Self {
        let short_side = match config.record_resolution.as_str() {
            "source" => None,
            "1440" => Some(1440),
            "720" => Some(720),
            _ => Some(1080),
        };
        let bpp = match config.record_quality.as_str() {
            "low" => 0.035,
            "high" => 0.1,
            _ => 0.06,
        };
        let fps = if matches!(config.record_fps, 24 | 30 | 60) { config.record_fps } else { 60 };
        Self { short_side, bpp, fps }
    }

    pub fn bitrate(&self, w: u32, h: u32) -> u32 {
        (w as f64 * h as f64 * self.fps as f64 * self.bpp).clamp(1.5e6, 80.0e6) as u32
    }
}

/// Scale so the short side is at most `short_side`, never up, even sizes.
pub fn output_size(w: u32, h: u32, short_side: Option<u32>) -> (u32, u32) {
    let short = w.min(h);
    let (w, h) = match short_side {
        Some(limit) if short > limit => {
            let k = limit as f64 / short as f64;
            ((w as f64 * k).round() as u32, (h as f64 * k).round() as u32)
        }
        _ => (w, h),
    };
    ((w & !1).max(2), (h & !1).max(2))
}

/// Linear resampler to the output rate. Good enough for speech and UI sound.
pub struct Resampler {
    step: f64,
    pos: f64,
    buf: Vec<[f32; 2]>,
}

impl Resampler {
    pub fn new(from: u32, to: u32) -> Self {
        Self { step: from.max(1) as f64 / to.max(1) as f64, pos: 0.0, buf: Vec::new() }
    }

    pub fn push(&mut self, input: &[[f32; 2]], out: &mut VecDeque<[f32; 2]>) {
        if (self.step - 1.0).abs() < 1e-9 {
            out.extend(input.iter().copied());
            return;
        }
        self.buf.extend_from_slice(input);
        while self.pos + 1.0 < self.buf.len() as f64 {
            let i = self.pos.floor() as usize;
            let t = (self.pos - i as f64) as f32;
            let (a, b) = (self.buf[i], self.buf[i + 1]);
            out.push_back([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]);
            self.pos += self.step;
        }
        let used = (self.pos.floor() as usize).min(self.buf.len());
        self.buf.drain(..used);
        self.pos -= used as f64;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resampler_keeps_the_rate_ratio() {
        let mut r = Resampler::new(44_100, 48_000);
        let mut out = VecDeque::new();
        let input: Vec<[f32; 2]> = (0..44_100).map(|i| [i as f32, -(i as f32)]).collect();
        for chunk in input.chunks(441) {
            r.push(chunk, &mut out);
        }
        let produced = out.len() as i64;
        assert!((produced - 48_000).abs() < 5, "{produced}");
        // Monotonic ramp stays monotonic.
        assert!(out.iter().zip(out.iter().skip(1)).all(|(a, b)| b[0] >= a[0]));
    }

    #[test]
    fn output_size_caps_the_short_side_and_never_upscales() {
        assert_eq!(output_size(3840, 2160, Some(1080)), (1920, 1080));
        assert_eq!(output_size(2438, 1270, Some(1080)), (2072, 1080));
        assert_eq!(output_size(800, 601, Some(1080)), (800, 600));
        assert_eq!(output_size(1080, 2400, Some(720)), (720, 1600));
        assert_eq!(output_size(3840, 2160, None), (3840, 2160));
    }

    #[test]
    fn settings_default_to_1080p_60_medium() {
        let settings = Settings::from_config(&crate::config::AppConfig::default());
        assert_eq!(settings.short_side, Some(1080));
        assert_eq!(settings.fps, 60);
        let rate = settings.bitrate(1920, 1080);
        assert!((6_000_000..9_000_000).contains(&rate), "{rate}");
    }

    #[test]
    fn same_rate_passes_through() {
        let mut r = Resampler::new(48_000, 48_000);
        let mut out = VecDeque::new();
        r.push(&[[0.5, -0.5]; 10], &mut out);
        assert_eq!(out.len(), 10);
    }
}
