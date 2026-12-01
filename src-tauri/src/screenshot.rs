//! Screen capture at physical pixel resolution.
//!
//! Windows bit-blits each monitor from the virtual screen, including monitors
//! whose origin is negative. macOS uses `CGDisplayCreateImage`, which is
//! already in physical pixels. The overlay then crops one monitor's buffer.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptureRegion {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    /// Stable monitor id. `None` means "the monitor that contains the region".
    pub monitor_id: Option<String>,
}

#[derive(Debug, Clone)]
#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
pub struct MonitorInput {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub scale: f64,
    pub name: String,
}

#[derive(Debug)]
pub struct FrozenScreen {
    #[allow(dead_code)]
    pub name: String,
    pub origin_x: i32,
    pub origin_y: i32,
    pub width: u32,
    pub height: u32,
    pub scale: f64,
    /// Top-down BGRA. Alpha is forced to 255 so a BMP stays opaque.
    pub bgra: Vec<u8>,
}

pub fn capture(region: &CaptureRegion) -> Result<Vec<u8>, String> {
    #[cfg(windows)]
    {
        return capture_windows(region);
    }
    #[cfg(target_os = "macos")]
    {
        return capture_macos(region);
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = region;
        Err("screenshot capture is not implemented on this platform".into())
    }
}

#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
pub struct ScreenGrab {
    pub screens: Vec<FrozenScreen>,
    pub method: &'static str,
}

/// DXGI when a warm output matches the monitor, otherwise BitBlt without
/// `CAPTUREBLT`. macOS stays on `CGDisplayCreateImage`.
#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
pub fn capture_fast(monitors: &[MonitorInput]) -> Result<ScreenGrab, String> {
    #[cfg(windows)]
    {
        return capture_fast_windows(monitors);
    }
    #[cfg(target_os = "macos")]
    {
        let _ = monitors;
        return Ok(ScreenGrab {
            screens: capture_screens_macos()?,
            method: "cg",
        });
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = monitors;
        Err("screenshot capture is not implemented on this platform".into())
    }
}

pub fn capture_screens(monitors: &[MonitorInput]) -> Result<Vec<FrozenScreen>, String> {
    #[cfg(windows)]
    {
        return capture_screens_windows(monitors);
    }
    #[cfg(target_os = "macos")]
    {
        let _ = monitors;
        return capture_screens_macos();
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = monitors;
        Err("screenshot capture is not implemented on this platform".into())
    }
}

#[cfg(windows)]
fn capture_windows(_region: &CaptureRegion) -> Result<Vec<u8>, String> {
    Err("screenshot capture is not implemented".into())
}

#[cfg(target_os = "macos")]
fn capture_macos(_region: &CaptureRegion) -> Result<Vec<u8>, String> {
    Err("macOS screenshot capture is not implemented".into())
}

#[cfg(any(windows, target_os = "macos"))]
const MAX_PIXELS: u64 = 32_000_000;

#[cfg(any(windows, target_os = "macos"))]
fn pixel_budget(width: u32, height: u32) -> Result<(), String> {
    let pixels = width as u64 * height as u64;
    if width == 0
        || height == 0
        || pixels > MAX_PIXELS
        || width > i32::MAX as u32
        || height > i32::MAX as u32
    {
        return Err("屏幕分辨率过大，无法截图".into());
    }
    Ok(())
}

#[cfg(windows)]
fn capture_fast_windows(monitors: &[MonitorInput]) -> Result<ScreenGrab, String> {
    if monitors.is_empty() {
        return Err("没有找到显示器".into());
    }
    let mut method = "dxgi";
    let mut screens = Vec::with_capacity(monitors.len());
    for monitor in monitors {
        pixel_budget(monitor.width, monitor.height)?;
        let bgra = if let Some(frame) =
            crate::dxgi::try_grab(monitor.x, monitor.y, monitor.width, monitor.height)
        {
            frame
        } else {
            method = "bitblt";
            // The warm duplication was missed or lost: rebuild it now so the
            // next capture is the fast one again, not another 300 ms BitBlt.
            std::thread::spawn(crate::dxgi::warm);
            blit_monitor(monitor.x, monitor.y, monitor.width, monitor.height)?
        };
        screens.push(FrozenScreen {
            name: monitor.name.clone(),
            origin_x: monitor.x,
            origin_y: monitor.y,
            width: monitor.width,
            height: monitor.height,
            scale: crate::geom::sane_scale(monitor.scale),
            bgra,
        });
    }
    Ok(ScreenGrab { screens, method })
}

#[cfg(windows)]
fn capture_screens_windows(monitors: &[MonitorInput]) -> Result<Vec<FrozenScreen>, String> {
    if monitors.is_empty() {
        return Err("没有找到显示器".into());
    }
    let mut screens = Vec::with_capacity(monitors.len());
    for monitor in monitors {
        pixel_budget(monitor.width, monitor.height)?;
        let rgba = blit_monitor(monitor.x, monitor.y, monitor.width, monitor.height)?;
        screens.push(FrozenScreen {
            name: monitor.name.clone(),
            origin_x: monitor.x,
            origin_y: monitor.y,
            width: monitor.width,
            height: monitor.height,
            scale: crate::geom::sane_scale(monitor.scale),
            bgra: rgba,
        });
    }
    Ok(screens)
}

#[cfg(windows)]
pub(crate) fn blit_monitor(origin_x: i32, origin_y: i32, width: u32, height: u32) -> Result<Vec<u8>, String> {
    use windows_sys::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CreateCompatibleDC, CreateDIBSection,
        DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, RGBQUAD, ReleaseDC, SRCCOPY, SelectObject,
    };

    struct ScreenDc(windows_sys::Win32::Graphics::Gdi::HDC);
    impl Drop for ScreenDc {
        fn drop(&mut self) {
            unsafe {
                ReleaseDC(std::ptr::null_mut(), self.0);
            }
        }
    }
    struct MemoryDc(windows_sys::Win32::Graphics::Gdi::HDC);
    impl Drop for MemoryDc {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    DeleteDC(self.0);
                }
            }
        }
    }

    let screen = unsafe { GetDC(std::ptr::null_mut()) };
    if screen.is_null() {
        return Err("无法截取屏幕".into());
    }
    let screen = ScreenDc(screen);
    let memory = unsafe { CreateCompatibleDC(screen.0) };
    if memory.is_null() {
        return Err("无法截取屏幕".into());
    }
    let memory = MemoryDc(memory);

    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            biHeight: -(height as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            biSizeImage: 0,
            biXPelsPerMeter: 0,
            biYPelsPerMeter: 0,
            biClrUsed: 0,
            biClrImportant: 0,
        },
        bmiColors: [RGBQUAD {
            rgbBlue: 0,
            rgbGreen: 0,
            rgbRed: 0,
            rgbReserved: 0,
        }],
    };
    let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
    let bitmap = unsafe {
        CreateDIBSection(
            memory.0,
            &info,
            DIB_RGB_COLORS,
            &mut bits,
            std::ptr::null_mut(),
            0,
        )
    };
    if bitmap.is_null() || bits.is_null() {
        return Err("无法截取屏幕".into());
    }
    let previous = unsafe { SelectObject(memory.0, bitmap) };
    // SRCCOPY only. CAPTUREBLT walks layered windows and is much slower at 4K.
    let copied = unsafe {
        BitBlt(
            memory.0,
            0,
            0,
            width as i32,
            height as i32,
            screen.0,
            origin_x,
            origin_y,
            SRCCOPY,
        )
    };
    let stride = width as usize * 4;
    let mut rgba = vec![0u8; stride * height as usize];
    if copied != 0 {
        let src = unsafe { std::slice::from_raw_parts(bits.cast::<u8>(), rgba.len()) };
        rgba.copy_from_slice(src);
        for pixel in rgba.chunks_exact_mut(4) {
            pixel[3] = 255;
        }
    }
    if !previous.is_null() {
        unsafe {
            SelectObject(memory.0, previous);
        }
    }
    unsafe {
        DeleteObject(bitmap);
    }
    if copied == 0 {
        return Err("无法截取屏幕".into());
    }
    Ok(rgba)
}

#[cfg(windows)]
pub fn cursor_physical() -> Option<(i32, i32)> {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;

    let mut point = POINT { x: 0, y: 0 };
    if unsafe { GetCursorPos(&mut point) } == 0 {
        return None;
    }
    Some((point.x, point.y))
}

#[cfg(target_os = "macos")]
#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGPreflightScreenCaptureAccess() -> bool;
    fn CGRequestScreenCaptureAccess() -> bool;
}

/// Screen Recording permission. Without it CoreGraphics still returns an
/// image, but only the wallpaper, so the overlay would freeze an empty desktop.
#[cfg(target_os = "macos")]
pub fn has_capture_access() -> bool {
    unsafe { CGPreflightScreenCaptureAccess() }
}

/// A modal alert that stays until answered, with a button to the Screen
/// Recording pane. Main thread only. A second request while one is open is
/// dropped.
#[cfg(target_os = "macos")]
pub fn prompt_capture_access() {
    use std::sync::atomic::{AtomicBool, Ordering};

    use cocoa::base::{YES, id, nil};
    use cocoa::foundation::NSString;
    use objc::{class, msg_send, sel, sel_impl};

    /// `NSAlertFirstButtonReturn`.
    const FIRST_BUTTON: isize = 1000;
    static OPEN: AtomicBool = AtomicBool::new(false);

    if OPEN.swap(true, Ordering::SeqCst) {
        return;
    }
    let open_settings = unsafe {
        let alert: id = msg_send![class!(NSAlert), new];
        let texts = [
            NSString::alloc(nil).init_str("需要屏幕录制权限"),
            NSString::alloc(nil).init_str(
                "截图需要读取屏幕画面。请在「系统设置 → 隐私与安全性 → 屏幕录制」中允许本应用，然后再截图。\n\n如果系统提示需要重新打开应用，请照做后再试。",
            ),
            NSString::alloc(nil).init_str("打开系统设置"),
            NSString::alloc(nil).init_str("取消"),
        ];
        let _: () = msg_send![alert, setMessageText: texts[0]];
        let _: () = msg_send![alert, setInformativeText: texts[1]];
        let _: id = msg_send![alert, addButtonWithTitle: texts[2]];
        let _: id = msg_send![alert, addButtonWithTitle: texts[3]];
        let app: id = msg_send![class!(NSApplication), sharedApplication];
        let _: () = msg_send![app, activateIgnoringOtherApps: YES];
        let response: isize = msg_send![alert, runModal];
        for text in texts {
            let _: () = msg_send![text, release];
        }
        let _: () = msg_send![alert, release];
        response == FIRST_BUTTON
    };
    OPEN.store(false, Ordering::SeqCst);
    if open_settings {
        // Puts the app in the Screen Recording list, so there is a switch to
        // turn on. The pane itself is opened directly either way.
        unsafe { CGRequestScreenCaptureAccess() };
        let _ = std::process::Command::new("open")
            .arg("x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture")
            .spawn();
    }
}

#[cfg(target_os = "macos")]
fn capture_screens_macos() -> Result<Vec<FrozenScreen>, String> {
    use core_graphics::display::CGDisplay;

    let ids = CGDisplay::active_displays().map_err(|err| format!("没有找到显示器（{err}）"))?;
    if ids.is_empty() {
        return Err("没有找到显示器".into());
    }
    let mut screens = Vec::with_capacity(ids.len());
    for id in ids {
        let display = CGDisplay::new(id);
        let bounds = display.bounds();
        let Some(image) = display.image() else {
            return Err(
                "无法截取屏幕。请在「系统设置 → 隐私与安全性 → 屏幕录制」中允许 Tip。".into(),
            );
        };
        let width = image.width() as u32;
        let height = image.height() as u32;
        pixel_budget(width, height)?;
        let logical_w = bounds.size.width;
        let scale = if logical_w > 1.0 {
            width as f64 / logical_w
        } else {
            1.0
        };
        let scale = crate::geom::sane_scale(scale);
        let bgra = cg_image_bgra(&image)?;
        screens.push(FrozenScreen {
            name: format!("display-{id}"),
            origin_x: (bounds.origin.x * scale).round() as i32,
            origin_y: (bounds.origin.y * scale).round() as i32,
            width,
            height,
            scale,
            bgra,
        });
    }
    if screens.is_empty() {
        return Err("没有找到显示器".into());
    }
    Ok(screens)
}

/// Display images are 32-bit little-endian with the alpha byte first, so the
/// bytes are already BGRA in memory. Rows are copied whole and alpha forced
/// opaque; a per-pixel swizzle here cost a visible pause on Retina screens.
#[cfg(target_os = "macos")]
fn cg_image_bgra(image: &core_graphics::image::CGImage) -> Result<Vec<u8>, String> {
    let width = image.width();
    let height = image.height();
    let stride = image.bytes_per_row();
    let data = image.data();
    let bytes = data.bytes();
    let row = width * 4;
    if width == 0 || height == 0 || stride < row || bytes.len() < stride * (height - 1) + row {
        return Err("无法截取屏幕".into());
    }
    let mut bgra = vec![0u8; row * height];
    for (y, out) in bgra.chunks_exact_mut(row).enumerate() {
        out.copy_from_slice(&bytes[y * stride..y * stride + row]);
    }
    for pixel in bgra.chunks_exact_mut(4) {
        pixel[3] = 255;
    }
    Ok(bgra)
}

#[cfg(target_os = "macos")]
pub fn cursor_point() -> Option<(f64, f64)> {
    #[repr(C)]
    struct Point {
        x: f64,
        y: f64,
    }
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventCreate(source: *mut core::ffi::c_void) -> *mut core::ffi::c_void;
        fn CGEventGetLocation(event: *mut core::ffi::c_void) -> Point;
        fn CFRelease(value: *mut core::ffi::c_void);
    }
    unsafe {
        let event = CGEventCreate(std::ptr::null_mut());
        if event.is_null() {
            return None;
        }
        let point = CGEventGetLocation(event);
        CFRelease(event);
        Some((point.x, point.y))
    }
}

#[cfg(all(test, not(any(windows, target_os = "macos"))))]
mod tests {
    use super::*;

    #[test]
    fn non_windows_capture_is_an_error() {
        let err = capture(&CaptureRegion {
            x: 0,
            y: 0,
            width: 10,
            height: 10,
            monitor_id: Some("display-2".into()),
        })
        .unwrap_err();
        assert!(err.contains("not implemented"));
        let err = capture_screens(&[]).unwrap_err();
        assert!(err.contains("not implemented"));
    }
}
