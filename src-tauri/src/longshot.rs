//! 长截图 (scrolling capture) for the Windows screenshot editor.
//!
//! The editor hides and the selection is re-captured live every few frames
//! while the user scrolls the window underneath with the wheel. A
//! click-through frame marks the region, and a small panel beside it shows the
//! stitched preview with 复制 / 保存 / 置顶 / 取消. Both windows are excluded
//! from capture, so they never end up in the image.
//!
//! Stitching is in [`crate::stitch`].

use std::sync::Mutex;
use std::time::Instant;

use crate::palette;
use crate::stitch::{Step, Stitcher};

use windows_sys::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC,
    CreateFontW, CreateRoundRectRgn, CreateSolidBrush, DEFAULT_CHARSET, DIB_RGB_COLORS, DT_CENTER, DT_END_ELLIPSIS,
    DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, DeleteDC, DeleteObject, DrawTextW, EndPaint, FillRect,
    GetMonitorInfoW, HDC, HGDIOBJ, InvalidateRect, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromRect,
    PAINTSTRUCT, RGBQUAD, RoundRect, SRCCOPY, SelectObject, SetBkMode, SetStretchBltMode, SetTextColor,
    SetWindowRgn, StretchDIBits, TRANSPARENT, GetStockObject, NULL_PEN,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    MOD_NOREPEAT, RegisterHotKey, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, UnregisterHotKey, VK_ESCAPE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, HWND_TOPMOST, IDC_ARROW, IDC_HAND, KillTimer, LWA_COLORKEY,
    LoadCursorW, MA_NOACTIVATE, RegisterClassW, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SetCursor,
    SetLayeredWindowAttributes, SetTimer, SetWindowDisplayAffinity, SetWindowPos, ShowWindow, WDA_EXCLUDEFROMCAPTURE,
    WM_ERASEBKGND, WM_HOTKEY, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_PAINT, WM_SETCURSOR, WM_TIMER,
    WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

const WM_MOUSELEAVE: u32 = 0x02A3;

// ---------------------------------------------------------------- windows

struct Long {
    frame: HWND,
    panel: HWND,
    x: i32,
    y: i32,
    w: u32,
    h: u32,
    scale: f64,
    started: Instant,
    stitcher: Stitcher,
    status: Step,
    hover: Option<usize>,
    tracking: bool,
}

unsafe impl Send for Long {}

static LONG: Mutex<Option<Long>> = Mutex::new(None);

fn long() -> std::sync::MutexGuard<'static, Option<Long>> {
    LONG.lock().unwrap_or_else(|err| err.into_inner())
}

const FRAME_CLASS: &str = "TipLongFrame";
const PANEL_CLASS: &str = "TipLongPanel";
const KEY: COLORREF = 0x00FF_00FF;
const TIMER_GRAB: usize = 1;
const HOTKEY_ESC: i32 = 0x7401;
const GRAB_MS: u32 = 70;
/// The editor overlay needs a frame or two to leave the screen.
const SETTLE_MS: u128 = 160;

const PANEL_W: f64 = 232.0;
const PANEL_H: f64 = 420.0;
const PAD: f64 = 12.0;
const HEAD: f64 = 46.0;
const BTN_H: f64 = 30.0;
const BTN_GAP: f64 = 6.0;
const BUTTONS: [&str; 4] = ["复制", "保存", "置顶", "取消"];

pub fn start(x: i32, y: i32, w: u32, h: u32, scale: f64) -> Result<(), String> {
    if w < 16 || h < 48 {
        return Err("选区太小，无法长截图".into());
    }
    if long().is_some() {
        return Err("长截图正在进行".into());
    }
    let scale = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
    register(FRAME_CLASS, frame_proc, IDC_ARROW)?;
    register(PANEL_CLASS, panel_proc, IDC_ARROW)?;
    let bw = dp(2.0, scale).max(2);
    let instance = unsafe { GetModuleHandleW(std::ptr::null()) };
    let frame = unsafe {
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            wide(FRAME_CLASS).as_ptr(),
            wide("Tip 长截图").as_ptr(),
            WS_POPUP,
            x - bw,
            y - bw,
            w as i32 + bw * 2,
            h as i32 + bw * 2,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            instance,
            std::ptr::null(),
        )
    };
    if frame.is_null() {
        return Err("无法开始长截图".into());
    }
    let (pw, ph) = (dp(PANEL_W, scale), dp(PANEL_H, scale));
    let (px, py) = panel_origin(x, y, w as i32, h as i32, pw, ph, dp(12.0, scale));
    let panel = unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            wide(PANEL_CLASS).as_ptr(),
            wide("Tip 长截图").as_ptr(),
            WS_POPUP,
            px,
            py,
            pw,
            ph,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            instance,
            std::ptr::null(),
        )
    };
    if panel.is_null() {
        unsafe { DestroyWindow(frame) };
        return Err("无法开始长截图".into());
    }
    unsafe {
        SetLayeredWindowAttributes(frame, KEY, 0, LWA_COLORKEY);
        SetWindowDisplayAffinity(frame, WDA_EXCLUDEFROMCAPTURE);
        SetWindowDisplayAffinity(panel, WDA_EXCLUDEFROMCAPTURE);
        let radius = dp(12.0, scale);
        SetWindowRgn(panel, CreateRoundRectRgn(0, 0, pw + 1, ph + 1, radius, radius), 1);
    }
    *long() = Some(Long {
        frame,
        panel,
        x,
        y,
        w,
        h,
        scale,
        started: Instant::now(),
        stitcher: Stitcher::new(w, h, scale),
        status: Step::Lost,
        hover: None,
        tracking: false,
    });
    unsafe {
        ShowWindow(frame, SW_SHOWNOACTIVATE);
        ShowWindow(panel, SW_SHOWNOACTIVATE);
        SetWindowPos(frame, HWND_TOPMOST, 0, 0, 0, 0, 0x0001 | 0x0002 | SWP_NOACTIVATE);
        SetWindowPos(panel, HWND_TOPMOST, 0, 0, 0, 0, 0x0001 | 0x0002 | SWP_NOACTIVATE);
        RegisterHotKey(panel, HOTKEY_ESC, MOD_NOREPEAT, VK_ESCAPE as u32);
        SetTimer(panel, TIMER_GRAB, GRAB_MS, None);
    }
    crate::shot::log_note(&format!("long start {w}x{h}"));
    Ok(())
}

/// Right of the region when it fits on that monitor, else left, else inside
/// the region's bottom-right corner (the panel is excluded from capture).
fn panel_origin(x: i32, y: i32, w: i32, h: i32, pw: i32, ph: i32, gap: i32) -> (i32, i32) {
    let work = unsafe {
        let rect = RECT { left: x, top: y, right: x + w, bottom: y + h };
        let monitor = MonitorFromRect(&rect, MONITOR_DEFAULTTONEAREST);
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if monitor.is_null() || GetMonitorInfoW(monitor, &mut info) == 0 {
            rect
        } else {
            info.rcWork
        }
    };
    let px = if x + w + gap + pw <= work.right {
        x + w + gap
    } else if x - gap - pw >= work.left {
        x - gap - pw
    } else {
        (x + w - pw - gap).max(work.left)
    };
    let py = y.min(work.bottom - ph).max(work.top);
    (px, py)
}

fn register(name: &str, proc_: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT, cursor: *const u16) -> Result<(), String> {
    let class_name = wide(name);
    unsafe {
        let mut class: WNDCLASSW = std::mem::zeroed();
        class.lpfnWndProc = Some(proc_);
        class.hInstance = GetModuleHandleW(std::ptr::null());
        class.hCursor = LoadCursorW(std::ptr::null_mut(), cursor);
        class.lpszClassName = class_name.as_ptr();
        // ERROR_CLASS_ALREADY_EXISTS on the second run is fine.
        if RegisterClassW(&class) == 0 && windows_sys::Win32::Foundation::GetLastError() != 1410 {
            return Err("无法开始长截图".into());
        }
    }
    Ok(())
}

unsafe extern "system" fn frame_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_ERASEBKGND => 1,
            WM_PAINT => {
                let mut paint: PAINTSTRUCT = std::mem::zeroed();
                let dc = BeginPaint(hwnd, &mut paint);
                let mut client: RECT = std::mem::zeroed();
                windows_sys::Win32::UI::WindowsAndMessaging::GetClientRect(hwnd, &mut client);
                let scale = long().as_ref().map(|state| state.scale).unwrap_or(1.0);
                let bw = dp(2.0, scale).max(2);
                fill(dc, 0, 0, client.right, client.bottom, KEY);
                let capture = palette::cref(palette::CAPTURE);
                fill(dc, 0, 0, client.right, bw, capture);
                fill(dc, 0, client.bottom - bw, client.right, bw, capture);
                fill(dc, 0, 0, bw, client.bottom, capture);
                fill(dc, client.right - bw, 0, bw, client.bottom, capture);
                EndPaint(hwnd, &paint);
                0
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

unsafe extern "system" fn panel_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_ERASEBKGND => 1,
            WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
            WM_PAINT => {
                paint_panel(hwnd);
                0
            }
            WM_TIMER if wparam == TIMER_GRAB => {
                grab(hwnd);
                0
            }
            WM_HOTKEY if wparam as i32 == HOTKEY_ESC => {
                finish(None);
                0
            }
            WM_SETCURSOR => {
                let hover = long().as_ref().and_then(|state| state.hover);
                let cursor = if hover.is_some() { IDC_HAND } else { IDC_ARROW };
                SetCursor(LoadCursorW(std::ptr::null_mut(), cursor));
                1
            }
            WM_MOUSEMOVE => {
                let (x, y) = point(lparam);
                let mut repaint = false;
                if let Some(state) = long().as_mut() {
                    let hover = button_at(state, x, y);
                    repaint = hover != state.hover;
                    state.hover = hover;
                    if !state.tracking {
                        let mut track = TRACKMOUSEEVENT {
                            cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: hwnd,
                            dwHoverTime: 0,
                        };
                        TrackMouseEvent(&mut track);
                        state.tracking = true;
                    }
                }
                if repaint {
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                }
                0
            }
            WM_MOUSELEAVE => {
                if let Some(state) = long().as_mut() {
                    state.hover = None;
                    state.tracking = false;
                }
                InvalidateRect(hwnd, std::ptr::null(), 0);
                0
            }
            WM_LBUTTONUP => {
                let (x, y) = point(lparam);
                let hit = long().as_ref().and_then(|state| button_at(state, x, y));
                if let Some(index) = hit {
                    finish(Some(index));
                }
                0
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

fn grab(panel: HWND) {
    let region = {
        let guard = long();
        let Some(state) = guard.as_ref() else {
            return;
        };
        if state.started.elapsed().as_millis() < SETTLE_MS {
            return;
        }
        (state.x, state.y, state.w, state.h)
    };
    let Ok(frame) = crate::screenshot::blit_monitor(region.0, region.1, region.2, region.3) else {
        return;
    };
    let changed = {
        let mut guard = long();
        let Some(state) = guard.as_mut() else {
            return;
        };
        let step = state.stitcher.push(&frame);
        let changed = step != Step::Same && (step != state.status || matches!(step, Step::Added(_) | Step::First));
        if step != Step::Same {
            state.status = step;
        }
        changed
    };
    if changed {
        unsafe { InvalidateRect(panel, std::ptr::null(), 0) };
    }
}

/// `None` cancels. Otherwise the index into `BUTTONS`.
fn finish(action: Option<usize>) {
    let Some(state) = long().take() else {
        return;
    };
    unsafe {
        KillTimer(state.panel, TIMER_GRAB);
        UnregisterHotKey(state.panel, HOTKEY_ESC);
        ShowWindow(state.frame, SW_HIDE);
        ShowWindow(state.panel, SW_HIDE);
    }
    let width = state.stitcher.width();
    let rows = state.stitcher.rows() as u32;
    let image = state.stitcher.image();
    let action = action.filter(|_| rows > 0 && !image.is_empty());
    match action {
        Some(0) => match crate::annotate_win::copy_image(image, width, rows) {
            Ok(()) => crate::native_overlay::toast(format!("长截图已复制 {width}×{rows}")),
            Err(err) => crate::native_overlay::toast(err),
        },
        Some(1) => {
            if crate::annotate_win::save_dialog(state.panel, image, width, rows) {
                crate::native_overlay::toast(format!("长截图已保存 {width}×{rows}"));
            }
        }
        Some(2) => {
            if let Err(err) = crate::annotate_win::pin(image, width, rows, state.x, state.y, state.scale) {
                crate::native_overlay::toast(err);
            }
        }
        _ => {}
    }
    crate::shot::log_note(&format!("long end action={action:?} size={width}x{rows}"));
    unsafe {
        DestroyWindow(state.frame);
        DestroyWindow(state.panel);
    }
}

struct Layout {
    preview: RECT,
    buttons: [RECT; 4],
}

fn layout(state: &Long) -> Layout {
    let s = state.scale;
    let (w, h) = (dp(PANEL_W, s), dp(PANEL_H, s));
    let pad = dp(PAD, s);
    let btn_h = dp(BTN_H, s);
    let gap = dp(BTN_GAP, s);
    let btn_w = (w - pad * 2 - gap * 3) / 4;
    let by = h - pad - btn_h;
    let mut buttons = [RECT { left: 0, top: 0, right: 0, bottom: 0 }; 4];
    for (index, rect) in buttons.iter_mut().enumerate() {
        let left = pad + index as i32 * (btn_w + gap);
        *rect = RECT { left, top: by, right: left + btn_w, bottom: by + btn_h };
    }
    Layout {
        preview: RECT { left: pad, top: dp(HEAD, s), right: w - pad, bottom: by - pad },
        buttons,
    }
}

fn button_at(state: &Long, x: i32, y: i32) -> Option<usize> {
    layout(state)
        .buttons
        .iter()
        .position(|r| x >= r.left && x < r.right && y >= r.top && y < r.bottom)
}

fn paint_panel(hwnd: HWND) {
    let mut paint: PAINTSTRUCT = unsafe { std::mem::zeroed() };
    let target = unsafe { BeginPaint(hwnd, &mut paint) };
    let guard = long();
    if let Some(state) = guard.as_ref() {
        let s = state.scale;
        let (w, h) = (dp(PANEL_W, s), dp(PANEL_H, s));
        unsafe {
            let dc = CreateCompatibleDC(target);
            let bmp = CreateCompatibleBitmap(target, w, h);
            let old = SelectObject(dc, bmp);
            draw_panel(dc, state, w, h);
            BitBlt(target, 0, 0, w, h, dc, 0, 0, SRCCOPY);
            SelectObject(dc, old);
            DeleteObject(bmp);
            DeleteDC(dc);
        }
    }
    drop(guard);
    unsafe { EndPaint(hwnd, &paint) };
}

fn draw_panel(dc: HDC, state: &Long, w: i32, h: i32) {
    let s = state.scale;
    let lay = layout(state);
    crate::annotate_win::panel_round(dc, 0, 0, w, h, 0, 255);
    let pad = dp(PAD, s);
    let title_font = font(14.0, s, 600);
    let small_font = font(12.0, s, 400);
    let key_font = crate::annotate_win::mono_font(11.0, s);
    let rows = state.stitcher.rows();
    let colors = palette::current();
    // The scrolling hint ends in an Esc keycap; the other states are plain lines.
    let (status, color, key) = match state.status {
        Step::Lost if rows > 0 => ("没对上，请往回滚一点", palette::cref(colors.amber), None),
        Step::Lost => ("准备中…", palette::cref(colors.faint), None),
        Step::Full => ("已到最大高度", palette::cref(colors.amber), None),
        _ => ("向下滚动鼠标滚轮，", palette::cref(colors.faint), Some(("Esc", "取消"))),
    };
    let title = if rows > 0 { format!("长截图  {}×{}", state.stitcher.width(), rows) } else { "长截图".to_string() };
    text(dc, &title, RECT { left: pad, top: dp(8.0, s), right: w - pad, bottom: dp(26.0, s) }, title_font, palette::cref(colors.ink), DT_LEFT);
    let status_row = RECT { left: pad, top: dp(26.0, s), right: w - pad, bottom: dp(42.0, s) };
    text(dc, status, status_row, small_font, color, DT_LEFT);
    if let Some((combo, after)) = key {
        let gap = dp(4.0, s);
        let mid = (status_row.top + status_row.bottom) / 2;
        let mut x = pad + crate::annotate_win::text_width(dc, status, small_font) + gap;
        crate::annotate_win::keycaps(dc, combo, x, mid, key_font, s);
        x += crate::annotate_win::keycaps_width(dc, combo, key_font, s) + gap;
        text(dc, after, RECT { left: x, ..status_row }, small_font, color, DT_LEFT);
    }

    let p = lay.preview;
    fill(dc, p.left, p.top, p.right - p.left, p.bottom - p.top, palette::cref(colors.sink));
    if rows > 0 {
        let img_w = state.stitcher.width() as i32;
        let avail_w = p.right - p.left;
        let avail_h = p.bottom - p.top;
        let zoom = (avail_w as f64 / img_w as f64).min(1.0);
        // Show the newest rows when the whole strip is taller than the box.
        let shown = ((avail_h as f64 / zoom).floor() as usize).min(rows).max(1);
        let dest_w = (img_w as f64 * zoom).round() as i32;
        let dest_h = (shown as f64 * zoom).round() as i32;
        let dx = p.left + (avail_w - dest_w) / 2;
        let dy = if shown < rows { p.bottom - dest_h } else { p.top };
        let stride = img_w as usize * 4;
        let start = (rows - shown) * stride;
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: img_w,
                biHeight: -(shown as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                biSizeImage: 0,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            },
            bmiColors: [RGBQUAD { rgbBlue: 0, rgbGreen: 0, rgbRed: 0, rgbReserved: 0 }],
        };
        unsafe {
            SetStretchBltMode(dc, 4);
            StretchDIBits(
                dc,
                dx,
                dy,
                dest_w,
                dest_h,
                0,
                0,
                img_w,
                shown as i32,
                state.stitcher.image()[start..].as_ptr().cast(),
                &info,
                DIB_RGB_COLORS,
                SRCCOPY,
            );
        }
    }

    for (index, r) in lay.buttons.iter().enumerate() {
        let hovered = state.hover == Some(index);
        let primary = index == 0;
        let (bw, bh, radius) = (r.right - r.left, r.bottom - r.top, dp(7.0, s));
        if primary {
            crate::annotate_win::primary_button(dc, r.left, r.top, bw, bh, radius, hovered);
        } else {
            round(dc, r.left, r.top, bw, bh, radius, palette::cref(if hovered { colors.hover } else { colors.raised }));
        }
        let fg = if primary {
            palette::cref(colors.on_primary)
        } else if index == 3 && hovered {
            palette::cref(colors.danger)
        } else {
            palette::cref(colors.ink)
        };
        text(dc, BUTTONS[index], *r, small_font, fg, DT_CENTER);
    }
    unsafe {
        DeleteObject(title_font);
        DeleteObject(small_font);
        DeleteObject(key_font);
    }
}

fn font(css: f64, scale: f64, weight: i32) -> HGDIOBJ {
    let size = (css * scale).round() as i32;
    // 微软雅黑
    let face: [u16; 5] = [0x5FAE, 0x8F6F, 0x96C5, 0x9ED1, 0];
    unsafe { CreateFontW(-size.max(9), 0, 0, 0, weight, 0, 0, 0, DEFAULT_CHARSET as u32, 0, 0, 5, 0, face.as_ptr()) }
}

fn text(dc: HDC, value: &str, mut rect: RECT, font: HGDIOBJ, color: COLORREF, align: u32) {
    let value: Vec<u16> = value.encode_utf16().collect();
    unsafe {
        let previous = SelectObject(dc, font);
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, color);
        DrawTextW(dc, value.as_ptr(), value.len() as i32, &mut rect, align | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS);
        SelectObject(dc, previous);
    }
}

fn fill(dc: HDC, x: i32, y: i32, w: i32, h: i32, color: COLORREF) {
    if w <= 0 || h <= 0 {
        return;
    }
    unsafe {
        let brush = CreateSolidBrush(color);
        let rect = RECT { left: x, top: y, right: x + w, bottom: y + h };
        FillRect(dc, &rect, brush);
        DeleteObject(brush);
    }
}

fn round(dc: HDC, x: i32, y: i32, w: i32, h: i32, radius: i32, color: COLORREF) {
    unsafe {
        let brush = CreateSolidBrush(color);
        let old_brush = SelectObject(dc, brush);
        let old_pen = SelectObject(dc, GetStockObject(NULL_PEN));
        RoundRect(dc, x, y, x + w + 1, y + h + 1, radius, radius);
        SelectObject(dc, old_pen);
        SelectObject(dc, old_brush);
        DeleteObject(brush);
    }
}

fn point(lparam: LPARAM) -> (i32, i32) {
    let pt = POINT { x: (lparam & 0xffff) as i16 as i32, y: ((lparam >> 16) & 0xffff) as i16 as i32 };
    (pt.x, pt.y)
}

fn dp(css: f64, scale: f64) -> i32 {
    (css * scale).round() as i32
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(test)]
mod render_tests {
    use super::*;
    use crate::annotate_win::{destroy, dib, to_png};

    /// The panel in both themes as PNGs, to check by eye:
    /// `TIP_SHOTS=… cargo test --lib longshot::render_tests -- --ignored`.
    #[test]
    #[ignore]
    fn panel_to_png() {
        let dir = std::env::var("TIP_SHOTS").map(std::path::PathBuf::from).unwrap_or_else(|_| std::env::temp_dir());
        std::fs::create_dir_all(&dir).expect("out dir");
        let scale = 1.5;
        let (w, h) = (dp(PANEL_W, scale), dp(PANEL_H, scale));
        for (light, theme) in [(false, "dark"), (true, "light")] {
            crate::palette::set_light(light);
            let state = Long {
                frame: std::ptr::null_mut(),
                panel: std::ptr::null_mut(),
                x: 0,
                y: 0,
                w: 800,
                h: 600,
                scale,
                started: Instant::now(),
                stitcher: Stitcher::new(800, 600, scale),
                status: Step::First,
                hover: Some(0),
                tracking: false,
            };
            let (dc, bmp, old, bits) = dib(w as u32, h as u32).expect("dib");
            draw_panel(dc, &state, w, h);
            let bgra = unsafe { std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize) }.to_vec();
            destroy(dc, bmp, old);
            let png = to_png(&bgra, w as u32, h as u32).expect("png");
            std::fs::write(dir.join(format!("native-{theme}-longshot.png")), png).expect("write");
        }
        crate::palette::set_light(false);
    }
}
