//! Top-level windows on screen when a capture freezes, front to back. 截图
//! highlights the one under the cursor, as WeChat does, and a click without a
//! drag selects it.
//!
//! Rects are global: physical pixels on Windows, points on macOS (the space
//! `CGDisplayBounds` uses, so `origin * scale` lines up with a frozen screen).

use crate::geom::PxRect;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Global {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// The windows over one frozen screen, front to back, as rects local to its
/// bitmap and clipped to it.
pub fn for_screen(windows: &[Global], origin_x: i32, origin_y: i32, width: u32, height: u32, scale: f64) -> Vec<PxRect> {
    let unit = if cfg!(target_os = "macos") { crate::geom::sane_scale(scale) } else { 1.0 };
    windows
        .iter()
        .filter_map(|window| {
            let left = ((window.x * unit).round() as i64 - origin_x as i64).max(0);
            let top = ((window.y * unit).round() as i64 - origin_y as i64).max(0);
            let right = (((window.x + window.width) * unit).round() as i64 - origin_x as i64).min(width as i64);
            let bottom = (((window.y + window.height) * unit).round() as i64 - origin_y as i64).min(height as i64);
            (right - left >= 8 && bottom - top >= 8).then(|| PxRect {
                x: left as u32,
                y: top as u32,
                width: (right - left) as u32,
                height: (bottom - top) as u32,
            })
        })
        .collect()
}

/// The frontmost window under a local point, or the whole screen when only
/// the desktop is there.
pub fn hit(windows: &[PxRect], width: u32, height: u32, x: i32, y: i32) -> PxRect {
    windows
        .iter()
        .copied()
        .find(|rect| {
            x >= rect.x as i32
                && y >= rect.y as i32
                && x < (rect.x + rect.width) as i32
                && y < (rect.y + rect.height) as i32
        })
        .unwrap_or(PxRect { x: 0, y: 0, width, height })
}

#[cfg(windows)]
pub fn visible() -> Vec<Global> {
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM, RECT};
    use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GWL_EXSTYLE, GetWindowLongW, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
        WS_EX_TRANSPARENT,
    };

    unsafe extern "system" fn each(hwnd: HWND, data: LPARAM) -> BOOL {
        unsafe {
            let found = &mut *(data as *mut Vec<Global>);
            if IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 {
                return 1;
            }
            // Click-through layers (game overlays, recorders) are not windows to pick.
            if GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TRANSPARENT != 0 {
                return 1;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, &mut pid);
            if pid == GetCurrentProcessId() {
                return 1;
            }
            // Suspended UWP apps and windows on other virtual desktops are cloaked.
            let mut cloaked = 0u32;
            DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED as u32, (&mut cloaked as *mut u32).cast(), 4);
            if cloaked != 0 {
                return 1;
            }
            // The visible frame, without the invisible resize borders.
            let mut rect: RECT = std::mem::zeroed();
            let size = std::mem::size_of::<RECT>() as u32;
            if DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS as u32, (&mut rect as *mut RECT).cast(), size) != 0 {
                return 1;
            }
            if rect.right > rect.left && rect.bottom > rect.top {
                found.push(Global {
                    x: rect.left as f64,
                    y: rect.top as f64,
                    width: (rect.right - rect.left) as f64,
                    height: (rect.bottom - rect.top) as f64,
                });
            }
            1
        }
    }

    let mut found = Vec::new();
    unsafe { EnumWindows(Some(each), &mut found as *mut Vec<Global> as LPARAM) };
    found
}

#[cfg(target_os = "macos")]
pub fn visible() -> Vec<Global> {
    use core_foundation::array::CFArray;
    use core_foundation::base::{CFType, TCFType};
    use core_foundation::dictionary::CFDictionary;
    use core_foundation::number::CFNumber;
    use core_foundation::string::CFString;
    use core_graphics::window::{
        copy_window_info, kCGNullWindowID, kCGWindowAlpha, kCGWindowBounds, kCGWindowLayer,
        kCGWindowListExcludeDesktopElements, kCGWindowListOptionOnScreenOnly, kCGWindowOwnerPID,
    };

    fn number(dict: &CFDictionary<CFString, CFType>, key: &CFString) -> Option<f64> {
        dict.find(key)?.downcast::<CFNumber>()?.to_f64()
    }

    let Some(list) = copy_window_info(kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements, kCGNullWindowID) else {
        return Vec::new();
    };
    let list: CFArray<CFDictionary<CFString, CFType>> = unsafe { CFArray::wrap_under_get_rule(list.as_concrete_TypeRef()) };
    let (layer_key, bounds_key, alpha_key, pid_key) = unsafe {
        (
            CFString::wrap_under_get_rule(kCGWindowLayer),
            CFString::wrap_under_get_rule(kCGWindowBounds),
            CFString::wrap_under_get_rule(kCGWindowAlpha),
            CFString::wrap_under_get_rule(kCGWindowOwnerPID),
        )
    };
    let (x_key, y_key, w_key, h_key) =
        (CFString::new("X"), CFString::new("Y"), CFString::new("Width"), CFString::new("Height"));
    let own = std::process::id() as f64;
    let mut found = Vec::new();
    for info in list.iter() {
        // Ordinary app windows only: the menu bar, Dock and our own overlay
        // sit on higher layers.
        if number(&info, &layer_key) != Some(0.0) {
            continue;
        }
        if number(&info, &alpha_key).is_some_and(|alpha| alpha <= 0.01) || number(&info, &pid_key) == Some(own) {
            continue;
        }
        let Some(bounds) = info.find(&bounds_key).and_then(|value| value.downcast::<CFDictionary>()) else {
            continue;
        };
        let bounds: CFDictionary<CFString, CFType> = unsafe { CFDictionary::wrap_under_get_rule(bounds.as_concrete_TypeRef()) };
        let (Some(x), Some(y), Some(width), Some(height)) =
            (number(&bounds, &x_key), number(&bounds, &y_key), number(&bounds, &w_key), number(&bounds, &h_key))
        else {
            continue;
        };
        if width > 0.0 && height > 0.0 {
            found.push(Global { x, y, width, height });
        }
    }
    found
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn visible() -> Vec<Global> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_are_clipped_to_the_screen_and_the_front_one_wins() {
        let windows = [
            Global { x: 100.0, y: 100.0, width: 200.0, height: 100.0 },
            Global { x: -50.0, y: 0.0, width: 900.0, height: 600.0 },
            Global { x: 3000.0, y: 0.0, width: 400.0, height: 400.0 },
        ];
        let local = for_screen(&windows, 0, 0, 1920, 1080, 1.0);
        assert_eq!(local.len(), 2);
        assert_eq!(local[1], PxRect { x: 0, y: 0, width: 850, height: 600 });
        assert_eq!(hit(&local, 1920, 1080, 150, 150), local[0]);
        assert_eq!(hit(&local, 1920, 1080, 500, 500), local[1]);
        assert_eq!(hit(&local, 1920, 1080, 1500, 900), PxRect { x: 0, y: 0, width: 1920, height: 1080 });
    }
}
