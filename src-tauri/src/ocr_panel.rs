//! 识别结果: the window 截图 OCR opens instead of copying straight away.
//!
//! One reused window (`ocr`, declared in `tauri.conf.json` with `create:
//! false`). The page owns the text and its options; the core keeps 窗口置顶
//! and the last region read, for 重新识别当前区域. The window is left out of
//! screen captures, so re-reading a region it covers reads what is under it.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, Runtime};

use crate::geom::PxRect;
use crate::screenshot::FrozenScreen;

pub const LABEL: &str = "ocr";
const SHOW_EVENT: &str = "tip:ocr-show";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrShow {
    /// Tells a repeat (pending read and event both) from a new result.
    pub nonce: u64,
    pub text: String,
}

/// The last region read, on the monitor it was read from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Region {
    pub origin_x: i32,
    pub origin_y: i32,
    pub width: u32,
    pub height: u32,
    pub rect: PxRect,
}

impl Region {
    /// Whether `screen` is the monitor this region was read from.
    pub fn on(&self, screen: &FrozenScreen) -> bool {
        screen.origin_x == self.origin_x
            && screen.origin_y == self.origin_y
            && screen.width == self.width
            && screen.height == self.height
    }
}

static PENDING: Mutex<Option<OcrShow>> = Mutex::new(None);
static REGION: Mutex<Option<Region>> = Mutex::new(None);
static NEXT: AtomicU64 = AtomicU64::new(1);

pub fn remember_region(screen: &FrozenScreen, rect: PxRect) {
    *REGION.lock().unwrap_or_else(|err| err.into_inner()) = Some(Region {
        origin_x: screen.origin_x,
        origin_y: screen.origin_y,
        width: screen.width,
        height: screen.height,
        rect,
    });
}

/// The region the last 截图 OCR read.
pub fn last_region() -> Option<Region> {
    *REGION.lock().unwrap_or_else(|err| err.into_inner())
}

/// Show the result. A hidden window is placed at `at` first; a visible one
/// stays where the user put it.
pub fn show<R: Runtime>(app: &AppHandle<R>, text: String, at: Option<(i32, i32)>) -> Result<(), String> {
    let payload = OcrShow {
        nonce: NEXT.fetch_add(1, Ordering::SeqCst),
        text,
    };
    *PENDING.lock().unwrap_or_else(|err| err.into_inner()) = Some(payload.clone());
    let window = crate::window::ensure_known(app, LABEL)?;
    crate::window::suppress_window_transitions(&window);
    // Out of screen captures (NSWindowSharingNone / WDA_EXCLUDEFROMCAPTURE).
    let _ = window.set_content_protected(true);
    let visible = window.is_visible().unwrap_or(false);
    if !visible {
        if let Some((x, y)) = at {
            let _ = window.set_position(PhysicalPosition::new(x, y));
        }
    }
    // The page swaps in the text before it shows, so no older result flashes.
    if let Err(err) = window.emit(SHOW_EVENT, &payload) {
        eprintln!("[tip] emit {SHOW_EVENT}: {err}");
    }
    window.show().map_err(|err| err.to_string())?;
    // A menu-bar app's new window does not come forward by itself.
    window.set_focus().map_err(|err| err.to_string())?;
    Ok(())
}

/// The latest result, for a page that mounts after it was sent. Read, not
/// taken: the window is created by the first 截图 OCR, and a setup that runs
/// twice (React StrictMode in dev) would otherwise take it on a run it then
/// drops, leaving the window blank. The page skips a nonce it has shown.
#[tauri::command]
pub fn ocr_pending() -> Option<OcrShow> {
    PENDING.lock().unwrap_or_else(|err| err.into_inner()).clone()
}

#[tauri::command]
pub fn ocr_pin(app: AppHandle, pinned: bool) -> Result<(), String> {
    if let Some(window) = app.get_webview_window(LABEL) {
        window.set_always_on_top(pinned).map_err(|err| err.to_string())?;
    }
    Ok(())
}

/// 重新识别当前区域: read the last region again, with no selection.
#[tauri::command]
pub fn ocr_reread(app: AppHandle) -> Result<(), String> {
    let region = last_region().ok_or_else(|| "还没有识别过区域".to_string())?;
    crate::shot::reread(&app, region)
}

#[tauri::command]
pub fn ocr_copy(text: String) -> Result<(), String> {
    crate::clipboard::write_text(&text)
}

/// Width of the 翻译 pane that slides out on the right, in points.
const SIDE_WIDTH: f64 = 360.0;

/// How the window changed to make room for the pane: pixels added on the
/// right, and how far it moved left to stay on its monitor.
static SIDE: Mutex<Option<(u32, i32)>> = Mutex::new(None);

/// Grow the window by the pane's width to the right, or shrink it back.
/// A window near the monitor's right edge moves left so the pane fits, and
/// moves back when the pane closes.
#[tauri::command]
pub fn ocr_side(app: AppHandle, open: bool) -> Result<(), String> {
    let window = app.get_webview_window(LABEL).ok_or("识别结果窗口不存在")?;
    let mut side = SIDE.lock().unwrap_or_else(|err| err.into_inner());
    if open == side.is_some() {
        return Ok(());
    }
    let position = window.outer_position().map_err(|err| err.to_string())?;
    let size = window.inner_size().map_err(|err| err.to_string())?;
    if open {
        let scale = window.scale_factor().unwrap_or(1.0);
        let added = (SIDE_WIDTH * scale).round() as u32;
        let (left, right) = window
            .current_monitor()
            .ok()
            .flatten()
            .map(|monitor| {
                let work = monitor.work_area();
                (work.position.x, work.position.x + work.size.width as i32)
            })
            .unwrap_or((i32::MIN, i32::MAX));
        let outer = window.outer_size().map(|outer| outer.width).unwrap_or(size.width);
        let x = widened_x(position.x, outer + added, left, right);
        // Size before position: macOS resizes about the bottom-left corner.
        window
            .set_size(PhysicalSize::new(size.width + added, size.height))
            .map_err(|err| err.to_string())?;
        window
            .set_position(PhysicalPosition::new(x, position.y))
            .map_err(|err| err.to_string())?;
        *side = Some((added, position.x - x));
    } else if let Some((added, shift)) = side.take() {
        window
            .set_size(PhysicalSize::new(size.width.saturating_sub(added).max(1), size.height))
            .map_err(|err| err.to_string())?;
        window
            .set_position(PhysicalPosition::new(position.x + shift, position.y))
            .map_err(|err| err.to_string())?;
    }
    Ok(())
}

/// Left edge for a window `width` wide that starts at `x`: unchanged when it
/// fits before `right`, else moved left as far as needed but not past `left`.
fn widened_x(x: i32, width: u32, left: i32, right: i32) -> i32 {
    let end = x.saturating_add(width as i32);
    if end <= right {
        return x;
    }
    (right - width as i32).max(left)
}

#[cfg(test)]
mod tests {
    use super::{Region, widened_x};

    #[test]
    fn the_pane_grows_right_and_shifts_left_only_at_the_edge() {
        assert_eq!(widened_x(100, 880, 0, 1920), 100);
        assert_eq!(widened_x(1400, 880, 0, 1920), 1040);
        assert_eq!(widened_x(-1800, 880, -1920, 0), -1800);
        assert_eq!(widened_x(50, 2500, 0, 1920), 0);
    }

    #[test]
    fn a_region_belongs_to_the_monitor_it_was_read_on() {
        let screen = |x: i32, w: u32| crate::screenshot::FrozenScreen {
            name: String::new(),
            origin_x: x,
            origin_y: 0,
            width: w,
            height: 1080,
            scale: 1.0,
            bgra: Vec::new(),
        };
        let region = Region {
            origin_x: 1920,
            origin_y: 0,
            width: 2560,
            height: 1080,
            rect: crate::geom::PxRect { x: 10, y: 10, width: 100, height: 40 },
        };
        assert!(region.on(&screen(1920, 2560)));
        assert!(!region.on(&screen(0, 2560)));
        assert!(!region.on(&screen(1920, 1920)));
    }
}
