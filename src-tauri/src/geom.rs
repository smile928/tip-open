//! Monitor geometry in physical pixels.
//!
//! Window hit tests use virtual-desktop coordinates, which may be negative.
//! Origins may be negative when a monitor sits left of or above the primary.
//! Crop rectangles are local to one monitor's bitmap: they do not add that
//! origin back in.

use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MonitorPx {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub scale: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LogicalRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PxRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

pub fn sane_scale(scale: f64) -> f64 {
    if scale.is_finite() && scale > 0.05 {
        scale
    } else {
        1.0
    }
}

/// CSS pixels on a monitor whose window matches `scale`, as local physical pixels.
/// The monitor origin is not added. Negative CSS coordinates are clipped.
/// The live overlay uses [`map_css_rect`]; this is the scale-only form the tests pin.
#[cfg_attr(not(test), allow(dead_code))]
pub fn logical_selection_to_physical(scale: f64, rect: LogicalRect) -> Option<PxRect> {
    if !rect.x.is_finite()
        || !rect.y.is_finite()
        || !rect.width.is_finite()
        || !rect.height.is_finite()
    {
        return None;
    }
    let scale = sane_scale(scale);
    let mut x = (rect.x * scale).round() as i64;
    let mut y = (rect.y * scale).round() as i64;
    let mut w = (rect.width * scale).round() as i64;
    let mut h = (rect.height * scale).round() as i64;
    if x < 0 {
        w += x;
        x = 0;
    }
    if y < 0 {
        h += y;
        y = 0;
    }
    if w <= 0 || h <= 0 {
        return None;
    }
    Some(PxRect {
        x: x as u32,
        y: y as u32,
        width: w as u32,
        height: h as u32,
    })
}

/// Map a drag on the overlay element onto the frozen bitmap.
///
/// `view_width` / `view_height` are the element's CSS size. The bitmap is the
/// physical capture. The ratio handles a webview whose device pixel ratio does
/// not match the monitor scale.
pub fn map_css_rect(
    rect: LogicalRect,
    view_width: f64,
    view_height: f64,
    bitmap_w: u32,
    bitmap_h: u32,
) -> Option<PxRect> {
    if bitmap_w == 0
        || bitmap_h == 0
        || !view_width.is_finite()
        || !view_height.is_finite()
        || view_width <= 0.0
        || view_height <= 0.0
        || !rect.x.is_finite()
        || !rect.y.is_finite()
        || !rect.width.is_finite()
        || !rect.height.is_finite()
        || rect.width <= 0.0
        || rect.height <= 0.0
    {
        return None;
    }
    let x0 = (rect.x * bitmap_w as f64 / view_width).round() as i64;
    let y0 = (rect.y * bitmap_h as f64 / view_height).round() as i64;
    let x1 = ((rect.x + rect.width) * bitmap_w as f64 / view_width).round() as i64;
    let y1 = ((rect.y + rect.height) * bitmap_h as f64 / view_height).round() as i64;
    let max_x = bitmap_w as i64;
    let max_y = bitmap_h as i64;
    let x0 = x0.clamp(0, max_x);
    let y0 = y0.clamp(0, max_y);
    let x1 = x1.clamp(0, max_x);
    let y1 = y1.clamp(0, max_y);
    let w = x1 - x0;
    let h = y1 - y0;
    if w <= 0 || h <= 0 {
        return None;
    }
    Some(PxRect {
        x: x0 as u32,
        y: y0 as u32,
        width: w as u32,
        height: h as u32,
    })
}

pub fn selection_is_usable(rect: PxRect) -> bool {
    rect.width >= 4 && rect.height >= 4
}

/// A top-level window on the virtual desktop, in physical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[cfg_attr(not(test), allow(dead_code))]
pub fn contains_desktop(rect: DesktopRect, x: i32, y: i32) -> bool {
    let right = rect.x.saturating_add(rect.width);
    let bottom = rect.y.saturating_add(rect.height);
    rect.width > 0 && rect.height > 0 && x >= rect.x && y >= rect.y && x < right && y < bottom
}

/// Front-to-back. The first rect that contains the cursor wins.
#[cfg_attr(not(test), allow(dead_code))]
pub fn top_window_at(x: i32, y: i32, windows: &[DesktopRect]) -> Option<DesktopRect> {
    windows
        .iter()
        .copied()
        .find(|rect| contains_desktop(*rect, x, y))
}

/// Clip a virtual-desktop rect to one monitor and express it in that overlay's CSS pixels.
///
/// `view_width` / `view_height` are the overlay element's CSS size. The monitor
/// bitmap is physical, so a 1.5x monitor maps a different ratio than scale alone
/// when the webview's CSS size does not match `physical / scale`.
#[cfg_attr(not(test), allow(dead_code))]
pub fn desktop_rect_to_view(
    rect: DesktopRect,
    monitor: MonitorPx,
    view_width: f64,
    view_height: f64,
) -> Option<LogicalRect> {
    if monitor.width == 0
        || monitor.height == 0
        || !view_width.is_finite()
        || !view_height.is_finite()
        || view_width <= 0.0
        || view_height <= 0.0
        || rect.width <= 0
        || rect.height <= 0
    {
        return None;
    }
    let mon_right = monitor.x.saturating_add(monitor.width as i32);
    let mon_bottom = monitor.y.saturating_add(monitor.height as i32);
    let x0 = rect.x.max(monitor.x);
    let y0 = rect.y.max(monitor.y);
    let x1 = rect.x.saturating_add(rect.width).min(mon_right);
    let y1 = rect.y.saturating_add(rect.height).min(mon_bottom);
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let sx = view_width / monitor.width as f64;
    let sy = view_height / monitor.height as f64;
    Some(LogicalRect {
        x: (x0 - monitor.x) as f64 * sx,
        y: (y0 - monitor.y) as f64 * sy,
        width: (x1 - x0) as f64 * sx,
        height: (y1 - y0) as f64 * sy,
    })
}

pub fn contains_physical(monitor: MonitorPx, x: i32, y: i32) -> bool {
    let right = monitor.x.saturating_add(monitor.width as i32);
    let bottom = monitor.y.saturating_add(monitor.height as i32);
    x >= monitor.x && y >= monitor.y && x < right && y < bottom
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkArea {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// Physical top-left for a popup anchored at the cursor.
///
/// Opens downward and to the right. Flips up when the bottom would leave the
/// work area, and left when the right edge would. Clamps into the work area
/// afterwards, so a cursor sitting on the taskbar still lands inside it.
/// Origins may be negative. A popup larger than the work area pins to the
/// origin instead of panicking.
pub fn place_popup(
    cursor_x: i32,
    cursor_y: i32,
    width: i32,
    height: i32,
    work: WorkArea,
) -> (i32, i32) {
    let width = width.max(1);
    let height = height.max(1);
    let right = work.x.saturating_add(work.width as i32);
    let bottom = work.y.saturating_add(work.height as i32);
    let mut x = cursor_x;
    let mut y = cursor_y;
    if x.saturating_add(width) > right {
        x = cursor_x.saturating_sub(width);
    }
    if y.saturating_add(height) > bottom {
        y = cursor_y.saturating_sub(height);
    }
    let mut max_x = right.saturating_sub(width);
    let mut max_y = bottom.saturating_sub(height);
    if max_x < work.x {
        max_x = work.x;
    }
    if max_y < work.y {
        max_y = work.y;
    }
    if x < work.x {
        x = work.x;
    } else if x > max_x {
        x = max_x;
    }
    if y < work.y {
        y = work.y;
    } else if y > max_y {
        y = max_y;
    }
    (x, y)
}

/// Logical top-left for the translate panel, in virtual-desktop CSS pixels.
/// Prefers the right of the selection, then the left, then below, then clamps
/// inside the monitor that owns the selection.
pub fn place_panel_near(
    monitor: MonitorPx,
    selection: PxRect,
    panel_w: f64,
    panel_h: f64,
    margin: f64,
) -> (f64, f64) {
    let scale = sane_scale(monitor.scale);
    let mon_x = monitor.x as f64 / scale;
    let mon_y = monitor.y as f64 / scale;
    let mon_w = monitor.width as f64 / scale;
    let mon_h = monitor.height as f64 / scale;
    let sel_x = mon_x + selection.x as f64 / scale;
    let sel_y = mon_y + selection.y as f64 / scale;
    let sel_w = selection.width as f64 / scale;
    let sel_h = selection.height as f64 / scale;

    let mut x = sel_x + sel_w + margin;
    let mut y = sel_y;
    if x + panel_w > mon_x + mon_w {
        x = sel_x - margin - panel_w;
    }
    if x < mon_x {
        x = sel_x;
        y = sel_y + sel_h + margin;
    }
    if y + panel_h > mon_y + mon_h {
        y = sel_y - margin - panel_h;
    }
    let max_x = (mon_x + mon_w - panel_w).max(mon_x);
    let max_y = (mon_y + mon_h - panel_h).max(mon_y);
    (x.clamp(mon_x, max_x), y.clamp(mon_y, max_y))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn side_monitor() -> MonitorPx {
        MonitorPx {
            x: -1920,
            y: -1080,
            width: 1920,
            height: 1080,
            scale: 1.5,
        }
    }

    #[test]
    fn logical_drag_on_a_scaled_monitor_is_local_physical_pixels() {
        let rect = logical_selection_to_physical(
            1.5,
            LogicalRect {
                x: 10.0,
                y: 20.0,
                width: 100.0,
                height: 40.0,
            },
        )
        .unwrap();
        assert_eq!((rect.x, rect.y, rect.width, rect.height), (15, 30, 150, 60));
        let monitor = side_monitor();
        assert_eq!(monitor.x + rect.x as i32, -1920 + 15);
        assert_eq!(monitor.y + rect.y as i32, -1080 + 30);
    }

    #[test]
    fn css_viewport_ratio_matches_scale_and_ignores_monitor_origin() {
        let rect = map_css_rect(
            LogicalRect {
                x: 10.0,
                y: 20.0,
                width: 100.0,
                height: 40.0,
            },
            1280.0,
            720.0,
            1920,
            1080,
        )
        .unwrap();
        assert_eq!((rect.x, rect.y, rect.width, rect.height), (15, 30, 150, 60));
    }

    #[test]
    fn drag_past_the_edge_is_clamped_and_a_click_is_too_small() {
        let clamped = map_css_rect(
            LogicalRect {
                x: -10.0,
                y: 0.0,
                width: 20.0,
                height: 10.0,
            },
            100.0,
            100.0,
            100,
            100,
        )
        .unwrap();
        assert_eq!(clamped.x, 0);
        assert_eq!(clamped.width, 10);
        let click = map_css_rect(
            LogicalRect {
                x: 1.0,
                y: 1.0,
                width: 2.0,
                height: 2.0,
            },
            100.0,
            100.0,
            100,
            100,
        )
        .unwrap();
        assert!(!selection_is_usable(click));
        assert!(selection_is_usable(clamped));
    }

    #[test]
    fn hit_test_includes_a_monitor_left_and_above_the_primary() {
        let monitor = MonitorPx {
            x: -1920,
            y: -1080,
            width: 1920,
            height: 1080,
            scale: 1.0,
        };
        assert!(contains_physical(monitor, -1920, -1080));
        assert!(contains_physical(monitor, -1, -1));
        assert!(!contains_physical(monitor, 0, 0));
        assert!(!contains_physical(monitor, -1921, -1080));
    }

    fn assert_inside(x: i32, y: i32, width: i32, height: i32, work: WorkArea) {
        let right = work.x.saturating_add(work.width as i32);
        let bottom = work.y.saturating_add(work.height as i32);
        assert!(
            x >= work.x && y >= work.y,
            "origin {x},{y} outside {work:?}"
        );
        assert!(
            x.saturating_add(width) <= right && y.saturating_add(height) <= bottom,
            "popup {x},{y} {width}x{height} leaves {work:?}"
        );
    }

    #[test]
    fn popup_flips_up_at_the_bottom_edge_and_stays_down_at_the_top() {
        let work = WorkArea {
            x: 0,
            y: 0,
            width: 1920,
            height: 1040,
        };
        let (x, y) = place_popup(100, 1000, 268, 268, work);
        assert_eq!((x, y), (100, 1000 - 268));
        assert_inside(x, y, 268, 268, work);
        let (x, y) = place_popup(100, 10, 268, 268, work);
        assert_eq!((x, y), (100, 10));
        assert_inside(x, y, 268, 268, work);
    }

    #[test]
    fn popup_flips_left_at_the_right_edge() {
        let work = WorkArea {
            x: 0,
            y: 0,
            width: 1920,
            height: 1040,
        };
        let (x, y) = place_popup(1800, 100, 268, 268, work);
        assert_eq!((x, y), (1800 - 268, 100));
        assert_inside(x, y, 268, 268, work);
    }

    #[test]
    fn popup_on_the_taskbar_flips_into_the_work_area() {
        let work = WorkArea {
            x: 0,
            y: 40,
            width: 1920,
            height: 1000,
        };
        let (x, y) = place_popup(400, 10, 268, 268, work);
        assert_eq!(y, 40);
        assert_inside(x, y, 268, 268, work);
        let (x, y) = place_popup(400, 1070, 268, 268, work);
        assert_inside(x, y, 268, 268, work);
        assert_eq!(y + 268, 40 + 1000);
    }

    #[test]
    fn popup_on_a_negative_monitor_uses_physical_size() {
        let work = WorkArea {
            x: -1920,
            y: -1080,
            width: 1920,
            height: 1000,
        };
        let width = (268.0_f64 * 1.5).round() as i32;
        let height = (268.0_f64 * 1.5).round() as i32;
        assert_eq!((width, height), (402, 402));
        let (x, y) = place_popup(-50, -40, width, height, work);
        assert_inside(x, y, width, height, work);
        let (x, y) = place_popup(-1900, -1000, width, height, work);
        assert_eq!((x, y), (-1900, -1000));
        assert_inside(x, y, width, height, work);
    }

    #[test]
    fn oversized_popup_pins_to_the_work_origin_without_panicking() {
        let work = WorkArea {
            x: -100,
            y: -50,
            width: 80,
            height: 40,
        };
        let (x, y) = place_popup(0, 0, 200, 200, work);
        assert_eq!((x, y), (-100, -50));
    }

    #[test]
    fn panel_sits_beside_a_selection_on_a_negative_monitor() {
        let monitor = side_monitor();
        let selection = PxRect {
            x: 15,
            y: 30,
            width: 150,
            height: 60,
        };
        let (x, y) = place_panel_near(monitor, selection, 440.0, 420.0, 12.0);
        assert!((x - (-1158.0)).abs() < 0.01);
        assert!((y - (-700.0)).abs() < 0.01);
        let (clamped_x, clamped_y) = place_panel_near(monitor, selection, 2000.0, 2000.0, 12.0);
        assert!((clamped_x - (-1280.0)).abs() < 0.01);
        assert!((clamped_y - (-720.0)).abs() < 0.01);
    }

    #[test]
    fn hover_rect_on_a_negative_scaled_monitor_maps_into_the_view() {
        let monitor = side_monitor();
        let window = DesktopRect {
            x: -1800,
            y: -900,
            width: 300,
            height: 200,
        };
        let view = desktop_rect_to_view(window, monitor, 1280.0, 720.0).unwrap();
        assert!((view.x - 80.0).abs() < 0.01);
        assert!((view.y - 120.0).abs() < 0.01);
        assert!((view.width - 200.0).abs() < 0.01);
        assert!((view.height - 133.34).abs() < 0.02);
        let primary = MonitorPx {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
            scale: 1.0,
        };
        assert!(desktop_rect_to_view(window, primary, 1920.0, 1080.0).is_none());
    }

    #[test]
    fn hover_rect_on_a_mixed_dpi_monitor_uses_the_bitmap_ratio() {
        let monitor = MonitorPx {
            x: 1920,
            y: 0,
            width: 2560,
            height: 1440,
            scale: 1.5,
        };
        let window = DesktopRect {
            x: 2000,
            y: 100,
            width: 300,
            height: 200,
        };
        let view = desktop_rect_to_view(window, monitor, 2560.0 / 1.5, 1440.0 / 1.5).unwrap();
        assert!((view.x - 80.0 / 1.5).abs() < 0.01);
        assert!((view.y - 100.0 / 1.5).abs() < 0.01);
        assert!((view.width - 200.0).abs() < 0.01);
        assert!((view.height - 200.0 / 1.5).abs() < 0.01);
    }

    #[test]
    fn topmost_window_wins_and_a_miss_is_empty() {
        let back = DesktopRect {
            x: -1920,
            y: -1080,
            width: 1920,
            height: 1080,
        };
        let front = DesktopRect {
            x: -400,
            y: -300,
            width: 200,
            height: 120,
        };
        let hit = top_window_at(-300, -250, &[front, back]).unwrap();
        assert_eq!(hit, front);
        let behind = top_window_at(-1800, -900, &[front, back]).unwrap();
        assert_eq!(behind, back);
        assert!(top_window_at(10, 10, &[front, back]).is_none());
    }
}
