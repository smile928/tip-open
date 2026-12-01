//! Windows paint, clipboard, save, and pin window for the screenshot editor.
//!
//! Drawing stays on the native overlay's back buffer. The frozen frame is never
//! sent to a webview, so editing does not flash or re-capture.

use std::path::PathBuf;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::Mutex;

use windows_sys::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, SYSTEMTIME, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, AlphaBlend, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    BS_SOLID, CreateCompatibleDC, CreateDIBSection, CreateFontW, CreatePen, CreateSolidBrush,
    DEFAULT_CHARSET, DIB_RGB_COLORS, DT_CALCRECT, DT_CENTER, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER,
    DeleteDC, DeleteObject, DrawTextW, Ellipse, ExtCreatePen, FillRect, GetDC, GetStockObject,
    HBITMAP, HDC, HFONT, HGDIOBJ, HPEN, IntersectClipRect, LOGBRUSH, LineTo, MoveToEx, NULL_BRUSH, PS_ENDCAP_ROUND,
    PS_GEOMETRIC, PS_JOIN_ROUND, PS_SOLID, Polyline, RGBQUAD, Rectangle, ReleaseDC, RoundRect,
    RestoreDC, SRCCOPY, SaveDC, SelectObject, SetBkMode, SetTextColor, StretchBlt, TRANSPARENT, BeginPaint, EndPaint,
    PAINTSTRUCT, InvalidateRect, BitBlt, CreateCompatibleBitmap, CreateRoundRectRgn, DT_LEFT, GetMonitorInfoW,
    MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint, ScreenToClient, SetWindowRgn, GetClipBox,
    RectVisible,
};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows_sys::Win32::System::SystemInformation::GetLocalTime;
use windows_sys::Win32::UI::Controls::Dialogs::{
    ChooseColorW, GetSaveFileNameW, CC_ANYCOLOR, CC_FULLOPEN, CC_RGBINIT, CHOOSECOLORW, OFN_EXPLORER, OFN_NOCHANGEDIR,
    OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, SetFocus, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_CONTROL, VK_ESCAPE, VK_RETURN, VK_SHIFT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, CreateWindowExW, DefWindowProcW, 
    DestroyWindow, ES_AUTOVSCROLL, ES_MULTILINE, GWLP_USERDATA, GWLP_WNDPROC, GetClientRect,
    GetCursorPos, GetParent, GetWindowRect, GetWindowTextLengthW, GetWindowTextW, HWND_NOTOPMOST,
    HWND_TOPMOST, LoadCursorW, PostMessageW, RegisterClassW, SWP_NOMOVE,
    SWP_NOSIZE, SWP_NOZORDER, SW_SHOW, SetWindowLongPtrW, SetWindowPos, ShowWindow, 
    WM_DESTROY, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDBLCLK,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT, WM_RBUTTONUP, WNDCLASSW,
    WS_BORDER, WS_CHILD, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE, CS_DBLCLKS,
    CS_HREDRAW, CS_VREDRAW, IDC_SIZEALL, KillTimer,
    SetTimer, WM_TIMER, WS_EX_LAYERED, IDC_ARROW, IDC_HAND, SetCursor, SetForegroundWindow,
    WM_ACTIVATE, WM_CLOSE, WM_SETCURSOR, IDC_SIZENS, UpdateLayeredWindow, ULW_ALPHA,
};

const WM_MOUSELEAVE: u32 = 0x02A3;

use crate::annotate::{self, Btn, COLORS, Session, Shape, Tool, Toolbar, translate};
use crate::editor_icons::{self, Glyph};
use crate::palette::{self, Plate, Rgb};

const YAHEI: &[u16] = &[
    0x5FAE, 0x8F6F, 0x96C5, 0x9ED1, 0, // 微软雅黑
];

pub fn paint(dc: HDC, frame: HDC, frame_bits: usize, frame_w: u32, frame_h: u32, session: &Session, font: HFONT, small: HFONT) {
    let _ = (frame_w, frame_h);
    let mut shapes: Vec<Shape> = session.shapes.clone();
    if let Some(draft) = session.draft() {
        shapes.push(draft);
    }
    clip_to(dc, session.rect, || {
        paint_shapes(dc, frame_bits, frame_w, frame_h, &shapes, 0, 0);
        draw_shape_chrome(dc, session);
    });
    draw_selection(dc, session, font);
    if session.reshaping() {
        return;
    }
    let bar = session.toolbar();
    // A stroke repaints only round the draft. The toolbar's panels are shaded
    // per pixel, so they are skipped when none of them, nor a tip above, is in the clip.
    let reach = dpx(48.0, session.scale_factor());
    let chrome = [Some(bar.bar), bar.sub].into_iter().flatten().fold(None, |all: Option<RECT>, r| {
        let r = RECT { left: r.x - reach * 4, top: r.y - reach, right: r.right() + reach * 4, bottom: r.bottom() + reach };
        Some(all.map_or(r, |a| RECT { left: a.left.min(r.left), top: a.top.min(r.top), right: a.right.max(r.right), bottom: a.bottom.max(r.bottom) }))
    });
    if chrome.is_some_and(|rect| unsafe { RectVisible(dc, &rect) } == 0) {
        return;
    }
    paint_toolbar(dc, frame, &bar, session, small);
    if let Some(hover) = session.hover {
        if let Some(button) = bar.buttons.iter().find(|button| button.id == hover) {
            draw_tip(dc, button.rect.x, button.rect.y, button.tip, small, frame_w as i32);
        }
    }
}

pub fn composed_crop(frame: &[u8], frame_w: u32, frame_h: u32, rect: annotate::PxRect, shapes: &[Shape]) -> Result<Vec<u8>, String> {
    if rect.w <= 0 || rect.h <= 0 {
        return Err("选区太小".into());
    }
    let geom = crate::geom::PxRect {
        x: rect.x.max(0) as u32,
        y: rect.y.max(0) as u32,
        width: rect.w as u32,
        height: rect.h as u32,
    };
    let cropped = crate::pixels::crop_rgba(frame, frame_w, frame_h, geom)?;
    let shifted: Vec<Shape> = shapes.iter().map(|shape| translate(shape, -rect.x, -rect.y)).collect();
    render(&cropped, rect.w as u32, rect.h as u32, &shifted)
}

pub fn burn_full(frame: &[u8], frame_w: u32, frame_h: u32, shapes: &[Shape], clip: annotate::PxRect) -> Result<Vec<u8>, String> {
    render_clipped(frame, frame_w, frame_h, shapes, Some(clip))
}

fn render(bgra: &[u8], width: u32, height: u32, shapes: &[Shape]) -> Result<Vec<u8>, String> {
    render_clipped(bgra, width, height, shapes, None)
}

fn render_clipped(bgra: &[u8], width: u32, height: u32, shapes: &[Shape], clip: Option<annotate::PxRect>) -> Result<Vec<u8>, String> {
    let (dc, bmp, old, bits) = dib(width, height)?;
    let bytes = width as usize * height as usize * 4;
    if bgra.len() < bytes {
        destroy(dc, bmp, old);
        return Err("截图数据无效".into());
    }
    unsafe { std::ptr::copy_nonoverlapping(bgra.as_ptr(), bits as *mut u8, bytes) };
    if let Some(clip) = clip {
        clip_to(dc, clip, || paint_shapes(dc, bits, width, height, shapes, 0, 0));
    } else {
        paint_shapes(dc, bits, width, height, shapes, 0, 0);
    }
    let mut out = vec![0u8; bytes];
    unsafe { std::ptr::copy_nonoverlapping(bits as *const u8, out.as_mut_ptr(), bytes) };
    for pixel in out.chunks_exact_mut(4) {
        pixel[3] = 255;
    }
    destroy(dc, bmp, old);
    Ok(out)
}

pub fn copy_image(bgra: &[u8], width: u32, height: u32) -> Result<(), String> {
    let png = to_png(bgra, width, height)?;
    let dib = to_dib24(bgra, width, height)?;
    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return Err("剪贴板被占用".into());
        }
        EmptyClipboard();
        let png_fmt = RegisterClipboardFormatW(wide("PNG").as_ptr());
        if png_fmt != 0 {
            if let Some(handle) = global_bytes(&png) {
                SetClipboardData(png_fmt, handle);
            }
        }
        if let Some(handle) = global_bytes(&dib) {
            SetClipboardData(8, handle);
        }
        CloseClipboard();
    }
    Ok(())
}

pub fn save_png(path: &std::path::Path, bgra: &[u8], width: u32, height: u32) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|err| err.to_string())?;
    }
    let png = to_png(bgra, width, height)?;
    std::fs::write(path, png).map_err(|err| err.to_string())
}

/// Windows ChooseColor. `initial` is `0x00RRGGBB`. Cancel returns `None`.
/// TODO(macos): NSColorPanel, then remember the last custom colour the same way.
pub fn choose_color(owner: HWND, initial: u32) -> Option<u32> {
    let mut custom = [0x00FF_FFFFu32; 16];
    custom[0] = rgb_of(initial);
    for (index, (red, green, blue)) in COLORS.iter().enumerate() {
        custom[index + 1] = rgb(u32::from(*red), u32::from(*green), u32::from(*blue));
    }
    let mut info = CHOOSECOLORW {
        lStructSize: std::mem::size_of::<CHOOSECOLORW>() as u32,
        hwndOwner: owner,
        hInstance: std::ptr::null_mut(),
        rgbResult: rgb_of(initial),
        lpCustColors: custom.as_mut_ptr(),
        Flags: CC_FULLOPEN | CC_RGBINIT | CC_ANYCOLOR,
        lCustData: 0,
        lpfnHook: None,
        lpTemplateName: std::ptr::null(),
    };
    let ok = unsafe { ChooseColorW(&mut info) };
    if ok == 0 {
        return None;
    }
    Some(colorref_to_rgb(info.rgbResult))
}

fn colorref_to_rgb(color: COLORREF) -> u32 {
    let red = color & 255;
    let green = (color >> 8) & 255;
    let blue = (color >> 16) & 255;
    (red << 16) | (green << 8) | blue
}

pub fn choose_save(owner: HWND, dir: &str, name: &str) -> Option<PathBuf> {
    choose_save_as(owner, dir, name, "PNG (*.png)\0*.png\0\0", "png", "保存截图")
}

/// Save dialog with a custom filter (`"Label\0*.ext\0\0"`) and default extension.
pub fn choose_save_as(owner: HWND, dir: &str, name: &str, filter: &str, ext: &str, title: &str) -> Option<PathBuf> {
    let mut file = [0u16; 520];
    let initial = wide(name);
    let n = initial.len().min(file.len() - 1);
    file[..n].copy_from_slice(&initial[..n]);
    let filter = wide_raw(filter);
    let title = wide(title);
    let folder = wide(dir);
    let mut info: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    info.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
    info.hwndOwner = owner;
    info.lpstrFilter = filter.as_ptr();
    info.lpstrFile = file.as_mut_ptr();
    info.nMaxFile = file.len() as u32;
    info.lpstrInitialDir = if dir.is_empty() { std::ptr::null() } else { folder.as_ptr() };
    info.lpstrTitle = title.as_ptr();
    let ext = wide(ext);
    info.lpstrDefExt = ext.as_ptr();
    info.Flags = OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST | OFN_EXPLORER | OFN_NOCHANGEDIR;
    let ok = unsafe { GetSaveFileNameW(&mut info) } != 0;
    if !ok {
        return None;
    }
    let len = file.iter().position(|ch| *ch == 0).unwrap_or(file.len());
    Some(PathBuf::from(String::from_utf16_lossy(&file[..len])))
}

static SAVE_DIR: Mutex<PathBuf> = Mutex::new(PathBuf::new());
static CONFIG_FILE: Mutex<Option<PathBuf>> = Mutex::new(None);

pub fn bind_save_dir(config_file: PathBuf, dir: String) {
    *CONFIG_FILE.lock().unwrap_or_else(|err| err.into_inner()) = Some(config_file);
    let path = if dir.trim().is_empty() {
        default_dir()
    } else {
        PathBuf::from(dir.trim())
    };
    *SAVE_DIR.lock().unwrap_or_else(|err| err.into_inner()) = path;
}

pub fn current_save_dir() -> PathBuf {
    let dir = SAVE_DIR.lock().unwrap_or_else(|err| err.into_inner()).clone();
    if dir.as_os_str().is_empty() { default_dir() } else { dir }
}

pub fn remember_dir(dir: &std::path::Path) {
    if dir.as_os_str().is_empty() {
        return;
    }
    *SAVE_DIR.lock().unwrap_or_else(|err| err.into_inner()) = dir.to_path_buf();
    let file = CONFIG_FILE.lock().unwrap_or_else(|err| err.into_inner()).clone();
    let Some(file) = file else {
        return;
    };
    let Ok(mut config) = crate::config::load_from(&file) else {
        return;
    };
    config.annotate_save_dir = dir.to_string_lossy().to_string();
    let _ = crate::config::save_to(&file, &config);
}

pub fn default_dir() -> PathBuf {
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    home.join("Pictures").join("Tip")
}

pub fn stamp_name() -> String {
    let mut time: SYSTEMTIME = unsafe { std::mem::zeroed() };
    unsafe { GetLocalTime(&mut time) };
    format!(
        "Tip-{:04}{:02}{:02}-{:02}{:02}{:02}.png",
        time.wYear, time.wMonth, time.wDay, time.wHour, time.wMinute, time.wSecond
    )
}

pub fn open_text(parent: HWND, x: i32, y: i32, width: i32, height: i32, size: i32) -> HWND {
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            wide("EDIT").as_ptr(),
            std::ptr::null(),
            WS_CHILD | WS_VISIBLE | WS_BORDER | (ES_MULTILINE as u32) | (ES_AUTOVSCROLL as u32),
            x,
            y,
            width.max(80),
            height.max(size + 8),
            parent,
            std::ptr::null_mut(),
            GetModuleHandleW(std::ptr::null()),
            std::ptr::null(),
        )
    };
    if hwnd.is_null() {
        return hwnd;
    }
    unsafe {
        let font = CreateFontW(-size.max(12), 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET as u32, 0, 0, 0, 0, YAHEI.as_ptr());
        if !font.is_null() {
            let previous = SendMessageFont(hwnd, font);
            let _ = previous;
        }
        let old = SetWindowLongPtrW(hwnd, GWLP_WNDPROC, edit_proc as usize as isize);
        EDIT_OLD.store(old, Ordering::SeqCst);
        SetFocus(hwnd);
    }
    hwnd
}

pub fn read_text(hwnd: HWND) -> String {
    if hwnd.is_null() {
        return String::new();
    }
    unsafe {
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; len as usize + 1];
        GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        let end = buf.iter().position(|ch| *ch == 0).unwrap_or(buf.len());
        String::from_utf16_lossy(&buf[..end])
    }
}

pub fn close_text(hwnd: HWND) {
    if !hwnd.is_null() {
        unsafe { DestroyWindow(hwnd) };
    }
}

/// 置顶: a borderless always-on-top window holding `bgra`. The image keeps its
/// screen position; the border is drawn around it. `scale` is the monitor's
/// device-pixel ratio, used for the border width.
pub fn pin(bgra: &[u8], width: u32, height: u32, x: i32, y: i32, scale: f64) -> Result<(), String> {
    ensure_pin_class()?;
    let (dc, bmp, old, bits) = dib(width, height)?;
    let bytes = width as usize * height as usize * 4;
    if bgra.len() < bytes {
        destroy(dc, bmp, old);
        return Err("截图数据无效".into());
    }
    unsafe { std::ptr::copy_nonoverlapping(bgra.as_ptr(), bits as *mut u8, bytes) };
    let style = *PIN_STYLE.lock().unwrap_or_else(|err| err.into_inner());
    let scale = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
    let border = border_px(style.border, scale);
    let (img_w, img_h, zoom) = fit_window(width, height);
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED,
            PIN_CLASS.as_ptr(),
            wide("Tip 置顶").as_ptr(),
            WS_POPUP,
            x - border,
            y - border,
            img_w + border * 2,
            img_h + border * 2,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            GetModuleHandleW(std::ptr::null()),
            std::ptr::null(),
        )
    };
    if hwnd.is_null() {
        destroy(dc, bmp, old);
        return Err("无法置顶截图".into());
    }
    let pin = Pin {
        hwnd,
        dc,
        bmp,
        old,
        bits,
        w: width,
        h: height,
        zoom,
        scale,
        border: style.border,
        color: style.color,
        clear: 0,
        hint: None,
        drag: None,
        hover: false,
        tracking: false,
        sliding: false,
    };
    {
        let mut pins = pins();
        pins.push(pin);
        let index = pins.len() - 1;
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, index as isize) };
    }
    // Per-pixel alpha: the first frame goes up before the window shows.
    render_pin(hwnd);
    unsafe { ShowWindow(hwnd, SW_SHOW) };
    Ok(())
}

fn fit_window(width: u32, height: u32) -> (i32, i32, f64) {
    let (max_w, max_h) = work_size();
    let mut zoom = 1.0;
    if width as i32 > max_w || height as i32 > max_h {
        zoom = (max_w as f64 / width as f64).min(max_h as f64 / height as f64).max(0.05);
    }
    (((width as f64) * zoom).round().max(32.0) as i32, ((height as f64) * zoom).round().max(32.0) as i32, zoom)
}

fn work_size() -> (i32, i32) {
    let mut rect: RECT = unsafe { std::mem::zeroed() };
    unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::SystemParametersInfoW(48, 0, &mut rect as *mut RECT as *mut _, 0);
    }
    let w = (rect.right - rect.left).max(800);
    let h = (rect.bottom - rect.top).max(600);
    ((w as f64 * 0.9) as i32, (h as f64 * 0.9) as i32)
}

/// Border width in DIP and colour (0xRRGGBB). The last choice is reused for
/// the next pin.
#[derive(Clone, Copy)]
struct PinStyle {
    border: i32,
    color: u32,
}

/// Starts in the accent: a pin is something Tip caught.
static PIN_STYLE: Mutex<PinStyle> = Mutex::new(PinStyle { border: 2, color: 0x00f5_9e42 });

const BORDER_STEPS: [(i32, &str); 4] = [(0, "无"), (1, "细"), (2, "中"), (4, "粗")];
const BORDER_COLORS: [(u32, &str); 6] = [
    (0x00f5_9e42, "橙"),
    (0x003b_82f6, "蓝"),
    (0x00ef_4444, "红"),
    (0x0022_c55e, "绿"),
    (0x00ff_ffff, "白"),
    (0x0018_181b, "黑"),
];

const TIMER_HINT: usize = 1;

fn border_px(dip: i32, scale: f64) -> i32 {
    if dip <= 0 { 0 } else { ((dip as f64) * scale).round().max(1.0) as i32 }
}

struct Pin {
    hwnd: HWND,
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    bits: usize,
    w: u32,
    h: u32,
    zoom: f64,
    scale: f64,
    border: i32,
    color: u32,
    /// Transparency in percent, 0..=100. Only the image and its border fade;
    /// the close button and the bar stay solid.
    clear: u32,
    /// Short label painted over the image after a zoom or opacity change.
    hint: Option<String>,
    drag: Option<(i32, i32, i32, i32)>,
    /// The cursor is over the pin, so the close button and the bar show.
    hover: bool,
    tracking: bool,
    /// Dragging the opacity slider.
    sliding: bool,
}

unsafe impl Send for Pin {}

fn pins() -> std::sync::MutexGuard<'static, Vec<Pin>> {
    PIN.lock().unwrap_or_else(|err| err.into_inner())
}

static PIN: Mutex<Vec<Pin>> = Mutex::new(Vec::new());
static PIN_READY: Mutex<bool> = Mutex::new(false);
static EDIT_OLD: AtomicIsize = AtomicIsize::new(0);

const PIN_CLASS: &[u16] = &[b'T' as u16, b'i' as u16, b'p' as u16, b'P' as u16, b'i' as u16, b'n' as u16, 0];

fn ensure_pin_class() -> Result<(), String> {
    let mut ready = PIN_READY.lock().unwrap_or_else(|err| err.into_inner());
    if *ready {
        return Ok(());
    }
    unsafe {
        let mut class: WNDCLASSW = std::mem::zeroed();
        class.style = CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS;
        class.lpfnWndProc = Some(pin_proc);
        class.hInstance = GetModuleHandleW(std::ptr::null());
        class.hCursor = LoadCursorW(std::ptr::null_mut(), IDC_SIZEALL);
        class.lpszClassName = PIN_CLASS.as_ptr();
        if RegisterClassW(&class) == 0 {
            return Err("无法置顶截图".into());
        }
        let mut class: WNDCLASSW = std::mem::zeroed();
        class.lpfnWndProc = Some(menu_proc);
        class.hInstance = GetModuleHandleW(std::ptr::null());
        class.hCursor = LoadCursorW(std::ptr::null_mut(), IDC_ARROW);
        class.lpszClassName = MENU_CLASS.as_ptr();
        RegisterClassW(&class);
    }
    *ready = true;
    Ok(())
}

unsafe extern "system" fn pin_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_ERASEBKGND => 1,
            WM_PAINT => {
                // Drawn through UpdateLayeredWindow; only validate here.
                let mut paint: PAINTSTRUCT = std::mem::zeroed();
                BeginPaint(hwnd, &mut paint);
                EndPaint(hwnd, &paint);
                0
            }
            WM_LBUTTONDOWN => {
                let (x, y) = client_xy(lparam);
                if close_hit(hwnd, x, y) {
                    DestroyWindow(hwnd);
                    return 0;
                }
                if let Some(slider) = slider_hit(hwnd, x, y) {
                    if let Some(pin) = pins().iter_mut().find(|pin| pin.hwnd == hwnd) {
                        pin.sliding = true;
                    }
                    SetCapture(hwnd);
                    set_clear(hwnd, clear_at(&slider, y));
                    return 0;
                }
                let (sx, sy) = cursor();
                let mut window: RECT = std::mem::zeroed();
                GetWindowRect(hwnd, &mut window);
                if let Some(pin) = pins().iter_mut().find(|pin| pin.hwnd == hwnd) {
                    pin.drag = Some((sx, sy, window.left, window.top));
                }
                SetCapture(hwnd);
                0
            }
            WM_MOUSEMOVE => {
                let (drag, sliding, entered) = {
                    let mut pins = pins();
                    match pins.iter_mut().find(|pin| pin.hwnd == hwnd) {
                        Some(pin) => {
                            let entered = !pin.hover;
                            pin.hover = true;
                            if !pin.tracking {
                                pin.tracking = true;
                                track_leave(hwnd);
                            }
                            (pin.drag, pin.sliding, entered)
                        }
                        None => (None, false, false),
                    }
                };
                if sliding {
                    let (_, y) = client_xy(lparam);
                    let mut client: RECT = std::mem::zeroed();
                    GetClientRect(hwnd, &mut client);
                    let geom = pins().iter().find(|pin| pin.hwnd == hwnd).and_then(|pin| {
                        slider_geom(client.right, client.bottom, border_px(pin.border, pin.scale), pin.scale)
                    });
                    if let Some(slider) = geom {
                        set_clear(hwnd, clear_at(&slider, y));
                    }
                } else if let Some((sx, sy, ox, oy)) = drag {
                    let (cx, cy) = cursor();
                    SetWindowPos(hwnd, HWND_TOPMOST, ox + cx - sx, oy + cy - sy, 0, 0, SWP_NOZORDER | 0x0001);
                } else if entered {
                    render_pin(hwnd);
                }
                0
            }
            WM_LBUTTONUP => {
                if let Some(pin) = pins().iter_mut().find(|pin| pin.hwnd == hwnd) {
                    pin.drag = None;
                    pin.sliding = false;
                }
                ReleaseCapture();
                render_pin(hwnd);
                0
            }
            WM_MOUSELEAVE => {
                if let Some(pin) = pins().iter_mut().find(|pin| pin.hwnd == hwnd) {
                    pin.tracking = false;
                    pin.hover = pin.sliding;
                }
                render_pin(hwnd);
                0
            }
            WM_SETCURSOR if wparam as HWND == hwnd && (lparam & 0xffff) as u32 == 1 => {
                let mut pt = POINT { x: 0, y: 0 };
                GetCursorPos(&mut pt);
                ScreenToClient(hwnd, &mut pt);
                let sliding = pins().iter().any(|pin| pin.hwnd == hwnd && pin.sliding);
                let cursor = if sliding || slider_hit(hwnd, pt.x, pt.y).is_some() {
                    IDC_SIZENS
                } else if close_hit(hwnd, pt.x, pt.y) {
                    IDC_HAND
                } else {
                    IDC_SIZEALL
                };
                SetCursor(LoadCursorW(std::ptr::null_mut(), cursor));
                1
            }
            WM_LBUTTONDBLCLK => {
                DestroyWindow(hwnd);
                0
            }
            WM_MOUSEWHEEL => {
                let delta = ((wparam >> 16) as u16) as i16;
                // MK_CONTROL: Ctrl+wheel changes the transparency (up is more
                // transparent, the way the bar goes); the plain wheel zooms.
                if wparam & 0x0008 != 0 {
                    let step = if delta > 0 { 10 } else { -10 };
                    let current = pins().iter().find(|pin| pin.hwnd == hwnd).map(|pin| pin.clear as i32);
                    if let Some(current) = current {
                        set_clear(hwnd, (current + step).clamp(0, 100) as u32);
                    }
                } else {
                    zoom_pin(hwnd, delta);
                }
                0
            }
            WM_KEYDOWN if wparam == VK_ESCAPE as usize => {
                DestroyWindow(hwnd);
                0
            }
            WM_KEYDOWN if wparam == 'C' as usize && GetKeyState(VK_CONTROL as i32) < 0 => {
                if let Some((bgra, w, h)) = pin_pixels(hwnd) {
                    let _ = copy_image(&bgra, w, h);
                    show_hint(hwnd, "已复制".into());
                }
                0
            }
            WM_KEYDOWN if wparam == 'S' as usize && GetKeyState(VK_CONTROL as i32) < 0 => {
                if let Some((bgra, w, h)) = pin_pixels(hwnd) {
                    if save_dialog(hwnd, &bgra, w, h) {
                        show_hint(hwnd, "已保存".into());
                    }
                }
                0
            }
            WM_RBUTTONUP => {
                show_menu(hwnd);
                0
            }
            WM_TIMER if wparam == TIMER_HINT => {
                KillTimer(hwnd, TIMER_HINT);
                if let Some(pin) = pins().iter_mut().find(|pin| pin.hwnd == hwnd) {
                    pin.hint = None;
                }
                render_pin(hwnd);
                0
            }
            WM_DESTROY => {
                KillTimer(hwnd, TIMER_HINT);
                if menu().as_ref().is_some_and(|state| state.owner == hwnd) {
                    close_menu();
                }
                let mut pins = pins();
                if let Some(index) = pins.iter().position(|pin| pin.hwnd == hwnd) {
                    let pin = pins.remove(index);
                    destroy(pin.dc, pin.bmp, pin.old);
                    for (next, pin) in pins.iter().enumerate() {
                        SetWindowLongPtrW(pin.hwnd, GWLP_USERDATA, next as isize);
                    }
                }
                0
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

/// Colour that marks "no control here" in the controls layer.
const NO_CONTROL: COLORREF = 0x00FF_00FF;

/// Paints the pin and hands it to UpdateLayeredWindow with per-pixel alpha:
/// the image and border at the pin's opacity (never fully 0, so the window
/// still takes the mouse), the close button, bar and hint fully opaque.
fn render_pin(hwnd: HWND) {
    let mut client: RECT = unsafe { std::mem::zeroed() };
    unsafe { GetClientRect(hwnd, &mut client) };
    let (cw, ch) = (client.right, client.bottom);
    if cw <= 0 || ch <= 0 {
        return;
    }
    let Ok((dc, bmp, old, bits)) = dib(cw as u32, ch as u32) else {
        return;
    };
    let pixels = cw as usize * ch as usize;
    {
        let pins = pins();
        let Some(pin) = pins.iter().find(|pin| pin.hwnd == hwnd) else {
            destroy(dc, bmp, old);
            return;
        };
        let b = border_px(pin.border, pin.scale);
        if b > 0 {
            fill_rect(dc, 0, 0, cw, b, rgb_of(pin.color));
            fill_rect(dc, 0, ch - b, cw, b, rgb_of(pin.color));
            fill_rect(dc, 0, b, b, ch - b * 2, rgb_of(pin.color));
            fill_rect(dc, cw - b, b, b, ch - b * 2, rgb_of(pin.color));
        }
        unsafe {
            SetStretchBltMode(dc);
            StretchBlt(dc, b, b, cw - b * 2, ch - b * 2, pin.dc, 0, 0, pin.w as i32, pin.h as i32, SRCCOPY);
        }
        let out = unsafe { std::slice::from_raw_parts_mut(bits as *mut u8, pixels * 4) };
        let alpha = ((100 - pin.clear.min(100)) * 255 / 100).max(1);
        for px in out.chunks_exact_mut(4) {
            for channel in &mut px[..3] {
                *channel = (u32::from(*channel) * alpha / 255) as u8;
            }
            px[3] = alpha as u8;
        }
        let controls = pin.hover || pin.sliding;
        if controls || pin.hint.is_some() {
            if let Ok((cdc, cbmp, cold, cbits)) = dib(cw as u32, ch as u32) {
                fill_rect(cdc, 0, 0, cw, ch, NO_CONTROL);
                if controls {
                    paint_close(cdc, &close_geom(cw, b, pin.scale), pin.scale);
                    if let Some(slider) = slider_geom(cw, ch, b, pin.scale) {
                        paint_slider(cdc, &slider, pin.clear, pin.scale);
                    }
                }
                if let Some(hint) = pin.hint.as_deref() {
                    paint_hint(cdc, cw, ch, hint, pin.scale);
                }
                let layer = unsafe { std::slice::from_raw_parts(cbits as *const u8, pixels * 4) };
                let key = [0xFF, 0x00, 0xFF];
                for (px, top) in out.chunks_exact_mut(4).zip(layer.chunks_exact(4)) {
                    if top[..3] != key {
                        px[..3].copy_from_slice(&top[..3]);
                        px[3] = 255;
                    }
                }
                destroy(cdc, cbmp, cold);
            }
        }
    }
    unsafe {
        let screen = GetDC(std::ptr::null_mut());
        let size = SIZE { cx: cw, cy: ch };
        let origin = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        UpdateLayeredWindow(hwnd, screen, std::ptr::null(), &size, dc, &origin, 0, &blend, ULW_ALPHA);
        ReleaseDC(std::ptr::null_mut(), screen);
    }
    destroy(dc, bmp, old);
}

fn paint_hint(dc: HDC, width: i32, height: i32, text: &str, scale: f64) {
    let size = ((13.0 * scale).round() as i32).max(10);
    let font = unsafe {
        CreateFontW(-size, 0, 0, 0, 500, 0, 0, 0, DEFAULT_CHARSET as u32, 0, 0, 5, 0, YAHEI.as_ptr())
    };
    let wide_text = wide_raw(text);
    let mut measure = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    unsafe {
        let previous = SelectObject(dc, font);
        DrawTextW(dc, wide_text.as_ptr(), wide_text.len() as i32, &mut measure, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
        let pad_x = (10.0 * scale).round() as i32;
        let pad_y = (5.0 * scale).round() as i32;
        let chip_w = measure.right + pad_x * 2;
        let chip_h = measure.bottom + pad_y * 2;
        let x = (width - chip_w) / 2;
        let y = (height - chip_h) / 2;
        let p = palette::current();
        let (edge, radius) = (dpx(1.0, scale).max(1), dpx(6.0, scale));
        fill_round(dc, x, y, chip_w, chip_h, radius, palette::cref(p.edge));
        fill_round(dc, x + edge, y + edge, chip_w - edge * 2, chip_h - edge * 2, radius - edge, palette::cref(p.base));
        let mut rect = RECT { left: x, top: y, right: x + chip_w, bottom: y + chip_h };
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, palette::cref(p.ink));
        DrawTextW(dc, wide_text.as_ptr(), wide_text.len() as i32, &mut rect, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
        SelectObject(dc, previous);
        DeleteObject(font);
    }
}

fn show_hint(hwnd: HWND, text: String) {
    if let Some(pin) = pins().iter_mut().find(|pin| pin.hwnd == hwnd) {
        pin.hint = Some(text);
    }
    render_pin(hwnd);
    unsafe { SetTimer(hwnd, TIMER_HINT, 900, None) };
}

fn SetStretchBltMode(dc: HDC) {
    unsafe { windows_sys::Win32::Graphics::Gdi::SetStretchBltMode(dc, 4) };
}

fn zoom_pin(hwnd: HWND, delta: i16) {
    let factor = if delta > 0 { 1.12 } else { 1.0 / 1.12 };
    let zoom = pins().iter().find(|pin| pin.hwnd == hwnd).map(|pin| pin.zoom * factor);
    if let Some(zoom) = zoom {
        resize_pin(hwnd, zoom);
    }
}

/// Re-apply zoom and border to the window size, keeping its centre.
fn resize_pin(hwnd: HWND, zoom: f64) {
    let mut window: RECT = unsafe { std::mem::zeroed() };
    unsafe { GetWindowRect(hwnd, &mut window) };
    let mut pins = pins();
    let Some(pin) = pins.iter_mut().find(|pin| pin.hwnd == hwnd) else {
        return;
    };
    pin.zoom = zoom.clamp(0.05, 8.0);
    let (max_w, max_h) = work_size();
    let mut nw = ((pin.w as f64) * pin.zoom).round() as i32;
    let mut nh = ((pin.h as f64) * pin.zoom).round() as i32;
    if nw > max_w * 2 || nh > max_h * 2 {
        let fit = (max_w as f64 * 2.0 / nw as f64).min(max_h as f64 * 2.0 / nh as f64);
        nw = (nw as f64 * fit) as i32;
        nh = (nh as f64 * fit) as i32;
        pin.zoom = nw as f64 / pin.w as f64;
    }
    let b = border_px(pin.border, pin.scale);
    nw = nw.max(32) + b * 2;
    nh = nh.max(32) + b * 2;
    let percent = (pin.zoom * 100.0).round() as i32;
    drop(pins);
    let cx = (window.left + window.right) / 2;
    let cy = (window.top + window.bottom) / 2;
    unsafe {
        SetWindowPos(hwnd, HWND_TOPMOST, cx - nw / 2, cy - nh / 2, nw, nh, 0x0040);
    }
    show_hint(hwnd, format!("{percent}%"));
}

/// Transparency in percent; shows it in the middle while it changes.
fn set_clear(hwnd: HWND, clear: u32) {
    let clear = clear.min(100);
    let changed = match pins().iter_mut().find(|pin| pin.hwnd == hwnd) {
        Some(pin) => std::mem::replace(&mut pin.clear, clear) != clear,
        None => return,
    };
    if changed {
        show_hint(hwnd, format!("透明度 {clear}%"));
    }
}

fn set_border(hwnd: HWND, border: Option<i32>, color: Option<u32>) {
    let zoom = {
        let mut pins = pins();
        let Some(pin) = pins.iter_mut().find(|pin| pin.hwnd == hwnd) else {
            return;
        };
        if let Some(border) = border {
            pin.border = border;
        }
        if let Some(color) = color {
            pin.color = color;
            // Picking a colour on a borderless pin shows the border.
            if pin.border == 0 {
                pin.border = 2;
            }
        }
        *PIN_STYLE.lock().unwrap_or_else(|err| err.into_inner()) = PinStyle { border: pin.border, color: pin.color };
        pin.zoom
    };
    resize_pin(hwnd, zoom);
}

/// Transparency bar down the right edge of a hovered pin, under the close
/// button: 0 at the bottom, 100 at the top. `hit` is wider than the track.
struct Slider {
    track: RECT,
    hit: RECT,
}

fn dpx(css: f64, scale: f64) -> i32 {
    (css * scale).round() as i32
}

const CLOSE_DIP: f64 = 22.0;
const INSET_DIP: f64 = 6.0;
/// Slider knob diameter; the track ends keep half of it clear.
const KNOB_DIP: f64 = 14.0;
/// Longest the transparency track gets, however tall the pin is.
const TRACK_MAX_DIP: f64 = 120.0;

/// Close button in the top-right corner, inside the border.
fn close_geom(cw: i32, b: i32, scale: f64) -> RECT {
    let size = dpx(CLOSE_DIP, scale);
    let inset = dpx(INSET_DIP, scale);
    let right = cw - b - inset;
    RECT { left: right - size, top: b + inset, right, bottom: b + inset + size }
}

/// `None` when the pin is too small to hold the bar.
fn slider_geom(cw: i32, ch: i32, b: i32, scale: f64) -> Option<Slider> {
    if cw - b * 2 < dpx(60.0, scale) || ch - b * 2 < dpx(90.0, scale) {
        return None;
    }
    let close = close_geom(cw, b, scale);
    let cx = (close.left + close.right) / 2;
    let half = dpx(2.0, scale).max(2);
    let top = close.bottom + dpx(6.0 + KNOB_DIP / 2.0, scale);
    let bottom = (ch - b - dpx(INSET_DIP + KNOB_DIP / 2.0, scale)).min(top + dpx(TRACK_MAX_DIP, scale));
    let reach = dpx(8.0, scale);
    Some(Slider {
        track: RECT { left: cx - half, top, right: cx + half, bottom },
        // Reaches past the track ends so the knob is grabbable there too.
        hit: RECT { left: cx - reach, top: top - reach, right: cx + reach, bottom: bottom + reach },
    })
}

fn clear_at(slider: &Slider, y: i32) -> u32 {
    let len = (slider.track.bottom - slider.track.top).max(1);
    let t = ((slider.track.bottom - y) as f64 / len as f64).clamp(0.0, 1.0);
    (t * 100.0).round() as u32
}

fn in_rect(rect: &RECT, x: i32, y: i32) -> bool {
    x >= rect.left && x < rect.right && y >= rect.top && y < rect.bottom
}

/// Bar under client point (x, y) of this pin, while it is hovered.
fn slider_hit(hwnd: HWND, x: i32, y: i32) -> Option<Slider> {
    let mut client: RECT = unsafe { std::mem::zeroed() };
    unsafe { GetClientRect(hwnd, &mut client) };
    let pins = pins();
    let pin = pins.iter().find(|pin| pin.hwnd == hwnd && (pin.hover || pin.sliding))?;
    let slider = slider_geom(client.right, client.bottom, border_px(pin.border, pin.scale), pin.scale)?;
    in_rect(&slider.hit, x, y).then_some(slider)
}

/// The close button is under client point (x, y) and showing.
fn close_hit(hwnd: HWND, x: i32, y: i32) -> bool {
    let mut client: RECT = unsafe { std::mem::zeroed() };
    unsafe { GetClientRect(hwnd, &mut client) };
    let pins = pins();
    pins.iter()
        .find(|pin| pin.hwnd == hwnd && pin.hover)
        .is_some_and(|pin| in_rect(&close_geom(client.right, border_px(pin.border, pin.scale), pin.scale), x, y))
}

/// Solid fills only: the controls layer is keyed on [`NO_CONTROL`], so
/// blended edges would leave a fringe of it.
fn paint_slider(dc: HDC, slider: &Slider, clear: u32, scale: f64) {
    let t = slider.track;
    let (w, h) = (t.right - t.left, t.bottom - t.top);
    let edge = dpx(1.0, scale).max(1);
    // Grey track, orange for the slid part, a white knob ringed in orange.
    use palette::cref;
    let p = palette::current();
    fill_round(dc, t.left - edge, t.top - edge, w + edge * 2, h + edge * 2, w / 2 + edge, cref(p.base));
    fill_round(dc, t.left, t.top, w, h, w / 2, cref(p.faint));
    let filled = (f64::from(h) * f64::from(clear.min(100)) / 100.0).round() as i32;
    if filled > 0 {
        fill_round(dc, t.left, t.bottom - filled, w, filled, w / 2, cref(p.accent));
    }
    let knob = dpx(KNOB_DIP, scale).max(8);
    let ring = dpx(2.0, scale).max(1);
    let (cx, cy) = ((t.left + t.right) / 2, t.bottom - filled);
    let (x, y) = (cx - knob / 2, cy - knob / 2);
    fill_ellipse(dc, x - edge, y - edge, knob + edge * 2, knob + edge * 2, cref(p.base));
    fill_ellipse(dc, x, y, knob, knob, cref(p.accent));
    fill_ellipse(dc, x + ring, y + ring, knob - ring * 2, knob - ring * 2, rgb(255, 255, 255));
}

fn paint_close(dc: HDC, rect: &RECT, scale: f64) {
    // The same close button as the web windows: a panel-coloured disc with a hairline edge.
    let p = palette::current();
    let size = rect.right - rect.left;
    let edge = dpx(1.0, scale).max(1);
    fill_ellipse(dc, rect.left, rect.top, size, size, palette::cref(p.edge));
    fill_ellipse(dc, rect.left + edge, rect.top + edge, size - edge * 2, size - edge * 2, palette::cref(p.base));
    let arm = dpx(4.0, scale);
    let (cx, cy) = (rect.left + size / 2, rect.top + size / 2);
    unsafe {
        let pen = CreatePen(PS_SOLID, dpx(1.5, scale).max(1), palette::cref(p.ink));
        let previous = SelectObject(dc, pen as HGDIOBJ);
        MoveToEx(dc, cx - arm, cy - arm, std::ptr::null_mut());
        LineTo(dc, cx + arm + 1, cy + arm + 1);
        MoveToEx(dc, cx + arm, cy - arm, std::ptr::null_mut());
        LineTo(dc, cx - arm - 1, cy + arm + 1);
        SelectObject(dc, previous);
        DeleteObject(pen as HGDIOBJ);
    }
}

fn ui_font(css: f64, scale: f64, weight: i32) -> HFONT {
    let size = dpx(css, scale).max(9);
    unsafe { CreateFontW(-size, 0, 0, 0, weight, 0, 0, 0, DEFAULT_CHARSET as u32, 0, 0, 5, 0, YAHEI.as_ptr()) }
}

pub(crate) fn ui_text(dc: HDC, text: &str, mut rect: RECT, font: HFONT, color: COLORREF, align: u32) {
    let text = wide_raw(text);
    unsafe {
        let previous = SelectObject(dc, font);
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, color);
        DrawTextW(dc, text.as_ptr(), text.len() as i32, &mut rect, align | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
        SelectObject(dc, previous);
    }
}

/// The monospace face keycaps use, as `--mono` in styles.css.
pub(crate) fn mono_font(css: f64, scale: f64) -> HFONT {
    let size = dpx(css, scale).max(9);
    let face = wide("Consolas");
    unsafe { CreateFontW(-size, 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET as u32, 0, 0, 5, 0, face.as_ptr()) }
}

pub(crate) fn text_width(dc: HDC, text: &str, font: HFONT) -> i32 {
    let text = wide_raw(text);
    let mut rect = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    unsafe {
        let previous = SelectObject(dc, font);
        DrawTextW(dc, text.as_ptr(), text.len() as i32, &mut rect, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
        SelectObject(dc, previous);
    }
    rect.right - rect.left
}

/// Width of `combo` as [`keycaps`] draws it.
pub(crate) fn keycaps_width(dc: HDC, combo: &str, font: HFONT, scale: f64) -> i32 {
    let (pad, gap) = (dpx(5.0, scale), dpx(3.0, scale));
    let widths: Vec<i32> =
        combo.split('+').map(str::trim).filter(|key| !key.is_empty()).map(|key| text_width(dc, key, font) + pad * 2).collect();
    widths.iter().sum::<i32>() + gap * (widths.len() as i32 - 1).max(0)
}

/// The capture hint: one line centred above the bottom of a `width` ×
/// `height` surface, with `combo` as keycaps between `lead` and `tail`.
pub(crate) fn hint_line(dc: HDC, (lead, combo, tail): (&str, &str, &str), width: i32, height: i32, font: HFONT, key_font: HFONT, scale: f64) {
    let (pad_x, gap) = (dpx(14.0, scale), dpx(6.0, scale));
    let lead_w = text_width(dc, lead, font);
    let key_w = keycaps_width(dc, combo, key_font, scale);
    let tail_w = text_width(dc, tail, font);
    let box_w = lead_w + gap + key_w + gap + tail_w + pad_x * 2;
    let box_h = dpx(36.0, scale);
    let box_x = ((width - box_w) / 2).max(8);
    let box_y = height - box_h - dpx(28.0, scale);
    panel_round(dc, box_x, box_y, box_w, box_h, dpx(10.0, scale), 235);
    let row = |left: i32, w: i32| RECT { left, top: box_y, right: left + w + 1, bottom: box_y + box_h };
    let ink = palette::cref(palette::current().ink);
    let mut x = box_x + pad_x;
    ui_text(dc, lead, row(x, lead_w), font, ink, DT_LEFT);
    x += lead_w + gap;
    keycaps(dc, combo, x, box_y + box_h / 2, key_font, scale);
    x += key_w + gap;
    ui_text(dc, tail, row(x, tail_w), font, ink, DT_LEFT);
}

/// `combo` as one keycap per key, from `left` and centred on `mid`: the
/// keycap every shortcut gets in the web windows (`kbd` in styles.css).
pub(crate) fn keycaps(dc: HDC, combo: &str, left: i32, mid: i32, font: HFONT, scale: f64) {
    let (pad, gap, h, radius) = (dpx(5.0, scale), dpx(3.0, scale), dpx(18.0, scale), dpx(4.0, scale));
    let top = mid - h / 2;
    let mut x = left;
    for key in combo.split('+').map(str::trim).filter(|key| !key.is_empty()) {
        let w = text_width(dc, key, font) + pad * 2;
        keycap_round(dc, x, top, w, h, radius);
        ui_text(dc, key, RECT { left: x, top, right: x + w, bottom: top + h }, font, palette::cref(palette::current().ink), DT_CENTER);
        x += w + gap;
    }
}

// ------------------------------------------------------------ pin menu

/// Right-click menu of a pin: a rounded panel. 复制 / 保存 / 关闭 close
/// it; the border, colour, and opacity chips apply at once and keep it open.
#[derive(Clone, Copy, PartialEq)]
enum MenuCmd {
    Copy,
    Save,
    Close,
    Border(i32),
    Color(u32),
    Clear(u32),
}

struct Menu {
    hwnd: HWND,
    owner: HWND,
    scale: f64,
    hover: Option<usize>,
    tracking: bool,
}

unsafe impl Send for Menu {}

static MENU: Mutex<Option<Menu>> = Mutex::new(None);

fn menu() -> std::sync::MutexGuard<'static, Option<Menu>> {
    MENU.lock().unwrap_or_else(|err| err.into_inner())
}

const MENU_CLASS: &[u16] = &[
    b'T' as u16, b'i' as u16, b'p' as u16, b'P' as u16, b'i' as u16, b'n' as u16, b'M' as u16, b'e' as u16, b'n' as u16,
    b'u' as u16, 0,
];
const MENU_CLEARS: [u32; 4] = [0, 20, 40, 60];

struct MenuLayout {
    w: i32,
    h: i32,
    items: Vec<(RECT, MenuCmd)>,
    labels: Vec<(RECT, &'static str)>,
    seps: Vec<i32>,
}

fn menu_layout(scale: f64) -> MenuLayout {
    let d = |v: f64| dpx(v, scale);
    let w = d(228.0);
    let pad = d(6.0);
    let item_h = d(32.0);
    let row_h = d(36.0);
    let sep_h = d(9.0);
    let right = w - pad - d(10.0);
    let mut items = Vec::new();
    let mut labels = Vec::new();
    let mut seps = Vec::new();
    let mut y = pad;
    for cmd in [MenuCmd::Copy, MenuCmd::Save] {
        items.push((RECT { left: pad, top: y, right: w - pad, bottom: y + item_h }, cmd));
        y += item_h;
    }
    seps.push(y + sep_h / 2);
    y += sep_h;
    let chip_row = |y: i32, cmds: &[MenuCmd], chip_w: i32, chip_h: i32, gap: i32, items: &mut Vec<(RECT, MenuCmd)>| {
        let total = cmds.len() as i32 * chip_w + (cmds.len() as i32 - 1) * gap;
        let mut x = right - total;
        let top = y + (row_h - chip_h) / 2;
        for cmd in cmds {
            items.push((RECT { left: x, top, right: x + chip_w, bottom: top + chip_h }, *cmd));
            x += chip_w + gap;
        }
    };
    let label = |y: i32| RECT { left: pad + d(10.0), top: y, right: pad + d(80.0), bottom: y + row_h };
    labels.push((label(y), "边框"));
    let borders: Vec<MenuCmd> = BORDER_STEPS.iter().map(|(dip, _)| MenuCmd::Border(*dip)).collect();
    chip_row(y, &borders, d(30.0), d(24.0), d(4.0), &mut items);
    y += row_h;
    labels.push((label(y), "颜色"));
    let colors: Vec<MenuCmd> = BORDER_COLORS.iter().map(|(rgb, _)| MenuCmd::Color(*rgb)).collect();
    chip_row(y, &colors, d(18.0), d(18.0), d(7.0), &mut items);
    y += row_h;
    labels.push((label(y), "透明度"));
    let clears: Vec<MenuCmd> = MENU_CLEARS.iter().map(|clear| MenuCmd::Clear(*clear)).collect();
    chip_row(y, &clears, d(30.0), d(24.0), d(4.0), &mut items);
    y += row_h;
    seps.push(y + sep_h / 2);
    y += sep_h;
    items.push((RECT { left: pad, top: y, right: w - pad, bottom: y + item_h }, MenuCmd::Close));
    y += item_h + pad;
    MenuLayout { w, h: y, items, labels, seps }
}

fn show_menu(owner: HWND) {
    close_menu();
    let Some(scale) = pins().iter().find(|pin| pin.hwnd == owner).map(|pin| pin.scale) else {
        return;
    };
    let layout = menu_layout(scale);
    let (cx, cy) = cursor();
    let work = unsafe {
        let monitor = MonitorFromPoint(POINT { x: cx, y: cy }, MONITOR_DEFAULTTONEAREST);
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if monitor.is_null() || GetMonitorInfoW(monitor, &mut info) == 0 {
            RECT { left: cx - 4000, top: cy - 4000, right: cx + 4000, bottom: cy + 4000 }
        } else {
            info.rcWork
        }
    };
    let x = if cx + layout.w > work.right { cx - layout.w } else { cx }.max(work.left);
    let y = if cy + layout.h > work.bottom { cy - layout.h } else { cy }.max(work.top);
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            MENU_CLASS.as_ptr(),
            wide("Tip 置顶菜单").as_ptr(),
            WS_POPUP,
            x,
            y,
            layout.w,
            layout.h,
            owner,
            std::ptr::null_mut(),
            GetModuleHandleW(std::ptr::null()),
            std::ptr::null(),
        )
    };
    if hwnd.is_null() {
        return;
    }
    let radius = dpx(10.0, scale);
    unsafe { SetWindowRgn(hwnd, CreateRoundRectRgn(0, 0, layout.w + 1, layout.h + 1, radius * 2, radius * 2), 0) };
    *menu() = Some(Menu { hwnd, owner, scale, hover: None, tracking: false });
    unsafe {
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
    }
}

fn close_menu() {
    let hwnd = menu().take().map(|menu| menu.hwnd);
    if let Some(hwnd) = hwnd {
        unsafe { DestroyWindow(hwnd) };
    }
}

unsafe extern "system" fn menu_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_ERASEBKGND => 1,
            WM_PAINT => {
                paint_menu(hwnd);
                0
            }
            WM_MOUSEMOVE => {
                let (x, y) = client_xy(lparam);
                let mut repaint = false;
                if let Some(state) = menu().as_mut().filter(|state| state.hwnd == hwnd) {
                    let hover = menu_layout(state.scale).items.iter().position(|(rect, _)| in_rect(rect, x, y));
                    repaint = hover != state.hover;
                    state.hover = hover;
                    if !state.tracking {
                        track_leave(hwnd);
                        state.tracking = true;
                    }
                }
                if repaint {
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                }
                0
            }
            WM_MOUSELEAVE => {
                if let Some(state) = menu().as_mut().filter(|state| state.hwnd == hwnd) {
                    state.hover = None;
                    state.tracking = false;
                }
                InvalidateRect(hwnd, std::ptr::null(), 0);
                0
            }
            WM_SETCURSOR => {
                let hover = menu().as_ref().and_then(|state| state.hover);
                SetCursor(LoadCursorW(std::ptr::null_mut(), if hover.is_some() { IDC_HAND } else { IDC_ARROW }));
                1
            }
            WM_LBUTTONUP => {
                let (x, y) = client_xy(lparam);
                let hit = menu().as_ref().filter(|state| state.hwnd == hwnd).and_then(|state| {
                    menu_layout(state.scale)
                        .items
                        .into_iter()
                        .find(|(rect, _)| in_rect(rect, x, y))
                        .map(|(_, cmd)| (state.owner, cmd))
                });
                if let Some((owner, cmd)) = hit {
                    run_menu(owner, cmd);
                }
                0
            }
            WM_KEYDOWN if wparam == VK_ESCAPE as usize => {
                close_menu();
                0
            }
            WM_ACTIVATE if wparam & 0xffff == 0 => {
                // Clicked elsewhere.
                PostMessageW(hwnd, WM_CLOSE, 0, 0);
                0
            }
            WM_CLOSE => {
                let mine = menu().as_ref().is_some_and(|state| state.hwnd == hwnd);
                if mine {
                    close_menu();
                } else {
                    DestroyWindow(hwnd);
                }
                0
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

fn run_menu(owner: HWND, cmd: MenuCmd) {
    match cmd {
        MenuCmd::Copy => {
            close_menu();
            if let Some((bgra, w, h)) = pin_pixels(owner) {
                let _ = copy_image(&bgra, w, h);
                show_hint(owner, "已复制".into());
            }
        }
        MenuCmd::Save => {
            close_menu();
            if let Some((bgra, w, h)) = pin_pixels(owner) {
                if save_dialog(owner, &bgra, w, h) {
                    show_hint(owner, "已保存".into());
                }
            }
        }
        MenuCmd::Close => {
            close_menu();
            unsafe { DestroyWindow(owner) };
        }
        MenuCmd::Border(dip) => set_border(owner, Some(dip), None),
        MenuCmd::Color(rgb) => set_border(owner, None, Some(rgb)),
        MenuCmd::Clear(clear) => set_clear(owner, clear),
    }
    let open = menu().as_ref().map(|state| state.hwnd);
    if let Some(hwnd) = open {
        unsafe { InvalidateRect(hwnd, std::ptr::null(), 0) };
    }
}

fn paint_menu(hwnd: HWND) {
    let mut paint: PAINTSTRUCT = unsafe { std::mem::zeroed() };
    let target = unsafe { BeginPaint(hwnd, &mut paint) };
    let state = menu().as_ref().filter(|state| state.hwnd == hwnd).map(|state| (state.owner, state.scale, state.hover));
    let current = state.and_then(|(owner, ..)| {
        pins().iter().find(|pin| pin.hwnd == owner).map(|pin| (pin.border, pin.color, pin.clear))
    });
    if let (Some((_, scale, hover)), Some((border, color, clear))) = (state, current) {
        let layout = menu_layout(scale);
        let (w, h) = (layout.w, layout.h);
        unsafe {
            let dc = CreateCompatibleDC(target);
            let bmp = CreateCompatibleBitmap(target, w, h);
            let old = SelectObject(dc, bmp as HGDIOBJ);
            draw_menu(dc, &layout, scale, hover, border, color, clear);
            BitBlt(target, 0, 0, w, h, dc, 0, 0, SRCCOPY);
            SelectObject(dc, old);
            DeleteObject(bmp as HGDIOBJ);
            DeleteDC(dc);
        }
    }
    unsafe { EndPaint(hwnd, &paint) };
}

fn draw_menu(dc: HDC, layout: &MenuLayout, scale: f64, hover: Option<usize>, border: i32, color: u32, clear: u32) {
    let d = |v: f64| dpx(v, scale);
    use palette::cref;
    let p = palette::current();
    let radius = d(10.0);
    fill_rect(dc, 0, 0, layout.w, layout.h, cref(p.edge));
    panel_round(dc, 1, 1, layout.w - 2, layout.h - 2, radius - 1, 255);
    let item_font = ui_font(13.0, scale, 400);
    let small_font = ui_font(12.0, scale, 400);
    let chip_font = ui_font(11.5, scale, 600);
    let key_font = mono_font(11.0, scale);
    let text_main = cref(p.ink);
    let text_sub = cref(p.faint);
    for y in &layout.seps {
        fill_rect(dc, d(14.0), *y, layout.w - d(28.0), d(1.0).max(1), cref(p.sep));
    }
    for (rect, text) in &layout.labels {
        ui_text(dc, text, *rect, small_font, text_sub, DT_LEFT);
    }
    for (index, (rect, cmd)) in layout.items.iter().enumerate() {
        let hovered = hover == Some(index);
        let (rw, rh) = (rect.right - rect.left, rect.bottom - rect.top);
        match *cmd {
            MenuCmd::Copy | MenuCmd::Save | MenuCmd::Close => {
                if hovered {
                    blend_round(dc, rect.left, rect.top, rw, rh, d(6.0), p.hover_plate);
                }
                let (title, key) = match cmd {
                    MenuCmd::Copy => ("复制", "Ctrl+C"),
                    MenuCmd::Save => ("保存", "Ctrl+S"),
                    _ => ("关闭", "Esc"),
                };
                let fg = if matches!(cmd, MenuCmd::Close) && hovered { cref(p.danger) } else { text_main };
                let left = RECT { left: rect.left + d(10.0), ..*rect };
                ui_text(dc, title, left, item_font, fg, DT_LEFT);
                let key_left = rect.right - d(8.0) - keycaps_width(dc, key, key_font, scale);
                keycaps(dc, key, key_left, (rect.top + rect.bottom) / 2, key_font, scale);
            }
            MenuCmd::Border(value) => {
                let label = BORDER_STEPS.iter().find(|(step, _)| *step == value).map(|(_, label)| *label).unwrap_or("");
                menu_chip(dc, rect, label, border == value, hovered, chip_font, scale);
            }
            MenuCmd::Clear(value) => menu_chip(dc, rect, &value.to_string(), clear == value, hovered, chip_font, scale),
            MenuCmd::Color(value) => {
                let on = border > 0 && color == value;
                let grow = d(3.0);
                let size = rw.min(rh);
                let ring_w = (1.5 * scale) as f32;
                if on || hovered {
                    let tint = if on { p.ink } else { p.hover };
                    smooth_ring(dc, rect.left - grow, rect.top - grow, size + grow * 2, ring_w, tint);
                }
                // `value` is 0x00RRGGBB, as `rgb_of` reads it.
                let dot = (((value >> 16) & 0xff) as u8, ((value >> 8) & 0xff) as u8, (value & 0xff) as u8);
                // Black vanishes into the dark panel and white into the light one.
                let rim = matches!(value, 0x0018_181b | 0x00ff_ffff).then_some((scale as f32, p.edge));
                smooth_disc(dc, rect.left, rect.top, size, dot, rim);
            }
        }
    }
    unsafe {
        DeleteObject(item_font);
        DeleteObject(small_font);
        DeleteObject(chip_font);
        DeleteObject(key_font);
    }
}

fn menu_chip(dc: HDC, rect: &RECT, label: &str, on: bool, hovered: bool, font: HFONT, scale: f64) {
    use palette::cref;
    let p = palette::current();
    let (w, h, radius) = (rect.right - rect.left, rect.bottom - rect.top, dpx(6.0, scale));
    if on {
        solid_round(dc, rect.left, rect.top, w, h, radius, p.accent);
    } else {
        fill_round(dc, rect.left, rect.top, w, h, radius, cref(if hovered { p.hover } else { p.raised }));
    }
    let fg = if on {
        cref(p.on_accent)
    } else if hovered {
        cref(p.ink)
    } else {
        cref(p.muted)
    };
    ui_text(dc, label, *rect, font, fg, DT_CENTER);
}

fn client_xy(lparam: LPARAM) -> (i32, i32) {
    ((lparam & 0xffff) as i16 as i32, ((lparam >> 16) & 0xffff) as i16 as i32)
}

fn track_leave(hwnd: HWND) {
    let mut track = TRACKMOUSEEVENT {
        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
        dwFlags: TME_LEAVE,
        hwndTrack: hwnd,
        dwHoverTime: 0,
    };
    unsafe { TrackMouseEvent(&mut track) };
}

/// Save dialog owned by a topmost window. The owner drops topmost while the
/// dialog is open so the dialog is not hidden behind it. Returns whether a
/// file was written.
pub fn save_dialog(owner: HWND, bgra: &[u8], w: u32, h: u32) -> bool {
    let dir = current_save_dir();
    let _ = std::fs::create_dir_all(&dir);
    unsafe {
        SetWindowPos(owner, HWND_NOTOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
    }
    let saved = match choose_save(owner, &dir.to_string_lossy(), &stamp_name()) {
        Some(path) => {
            let ok = save_png(&path, bgra, w, h).is_ok();
            if let Some(parent) = path.parent() {
                remember_dir(parent);
            }
            ok
        }
        None => false,
    };
    unsafe {
        SetWindowPos(owner, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
    }
    saved
}

fn pin_pixels(hwnd: HWND) -> Option<(Vec<u8>, u32, u32)> {
    let pins = pins();
    let pin = pins.iter().find(|pin| pin.hwnd == hwnd)?;
    let bytes = pin.w as usize * pin.h as usize * 4;
    if pin.bits == 0 {
        return None;
    }
    let mut out = vec![0u8; bytes];
    unsafe { std::ptr::copy_nonoverlapping(pin.bits as *const u8, out.as_mut_ptr(), bytes) };
    Some((out, pin.w, pin.h))
}

fn cursor() -> (i32, i32) {
    let mut pt = POINT { x: 0, y: 0 };
    unsafe { GetCursorPos(&mut pt) };
    (pt.x, pt.y)
}

unsafe extern "system" fn edit_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        if msg == WM_KEYDOWN && wparam == VK_RETURN as usize && GetKeyState(VK_SHIFT as i32) >= 0 {
            PostMessageW(GetParent(hwnd), annotate::MSG_TEXT_COMMIT, 0, 0);
            return 0;
        }
        if msg == WM_KEYDOWN && wparam == VK_ESCAPE as usize {
            PostMessageW(GetParent(hwnd), annotate::MSG_TEXT_CANCEL, 0, 0);
            return 0;
        }
        let old = EDIT_OLD.load(Ordering::SeqCst);
        if old != 0 {
            CallWindowProcW(std::mem::transmute(old), hwnd, msg, wparam, lparam)
        } else {
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
    }
}

fn SendMessageFont(hwnd: HWND, font: HFONT) -> isize {
    unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::SendMessageW(hwnd, 0x0030, font as usize, 1)
    }
}

fn paint_shapes(dc: HDC, bits: usize, width: u32, height: u32, shapes: &[Shape], _ox: i32, _oy: i32) {
    for shape in shapes {
        match shape {
            Shape::Rect { x, y, w, h, color, width: stroke } => {
                let pen = geo_pen(*stroke, rgb_of(*color));
                let brush = unsafe { GetStockObject(NULL_BRUSH) };
                unsafe {
                    let old_p = SelectObject(dc, pen as HGDIOBJ);
                    let old_b = SelectObject(dc, brush);
                    Rectangle(dc, *x, *y, x + w, y + h);
                    SelectObject(dc, old_b);
                    SelectObject(dc, old_p);
                    DeleteObject(pen as HGDIOBJ);
                }
            }
            Shape::Ellipse { x, y, w, h, color, width: stroke } => {
                let pen = geo_pen(*stroke, rgb_of(*color));
                let brush = unsafe { GetStockObject(NULL_BRUSH) };
                unsafe {
                    let old_p = SelectObject(dc, pen as HGDIOBJ);
                    let old_b = SelectObject(dc, brush);
                    Ellipse(dc, *x, *y, x + w, y + h);
                    SelectObject(dc, old_b);
                    SelectObject(dc, old_p);
                    DeleteObject(pen as HGDIOBJ);
                }
            }
            Shape::Line { x0, y0, x1, y1, color, width: stroke } => {
                stroke_line(dc, *x0, *y0, *x1, *y1, *stroke, rgb_of(*color));
            }
            Shape::Arrow { x0, y0, x1, y1, color, width: stroke } => {
                draw_arrow(dc, *x0, *y0, *x1, *y1, *stroke, *color);
            }
            Shape::Pen { pts, color, width: stroke } => {
                stroke_poly(dc, pts, *stroke, rgb_of(*color));
            }
            Shape::Marker { pts, color, width: stroke } => {
                blend_poly(dc, pts, *stroke, *color, 110);
            }
            Shape::Mosaic { x, y, w, h, block } => {
                mosaic(dc, bits, width, height, *x, *y, *w, *h, (*block).max(4));
            }
            Shape::Text { x, y, text, color, size } => {
                draw_text(dc, *x, *y, text, *size, rgb_of(*color));
            }
            Shape::Badge { x, y, n, color, radius } => {
                draw_badge(dc, *x, *y, *n, *radius, rgb_of(*color));
            }
        }
    }
}

fn draw_selection(dc: HDC, session: &Session, font: HFONT) {
    let rect = session.rect;
    let scale = session.scale_factor();
    let border = (2.0 * scale).round().max(2.0) as i32;
    let pen = unsafe { CreatePen(PS_SOLID as i32, border, palette::cref(palette::CAPTURE)) };
    let brush = unsafe { GetStockObject(NULL_BRUSH) };
    unsafe {
        let old_p = SelectObject(dc, pen as HGDIOBJ);
        let old_b = SelectObject(dc, brush);
        Rectangle(dc, rect.x, rect.y, rect.right(), rect.bottom());
        SelectObject(dc, old_b);
        SelectObject(dc, old_p);
        DeleteObject(pen as HGDIOBJ);
    }
    if session.fixed() {
        return;
    }
    let handle = (8.0 * scale).round().clamp(6.0, 18.0) as i32;
    let points = [
        (rect.x, rect.y),
        (rect.x + rect.w / 2, rect.y),
        (rect.right(), rect.y),
        (rect.right(), rect.y + rect.h / 2),
        (rect.right(), rect.bottom()),
        (rect.x + rect.w / 2, rect.bottom()),
        (rect.x, rect.bottom()),
        (rect.x, rect.y + rect.h / 2),
    ];
    for (x, y) in points {
        fill_rect(dc, x - handle / 2, y - handle / 2, handle, handle, rgb(255, 255, 255));
        let pen = unsafe { CreatePen(PS_SOLID as i32, 1, palette::cref(palette::CAPTURE)) };
        let brush = unsafe { GetStockObject(NULL_BRUSH) };
        unsafe {
            let old_p = SelectObject(dc, pen as HGDIOBJ);
            let old_b = SelectObject(dc, brush);
            Rectangle(dc, x - handle / 2, y - handle / 2, x + handle / 2, y + handle / 2);
            SelectObject(dc, old_b);
            SelectObject(dc, old_p);
            DeleteObject(pen as HGDIOBJ);
        }
    }
    let label = wide(&format!("{} × {}", rect.w, rect.h));
    let chip_y = rect.y - (22.0 * scale).round().max(18.0) as i32;
    draw_chip(dc, rect.x, chip_y.max(4), &label, font);
    let _ = font;
}

fn paint_toolbar(dc: HDC, _frame: HDC, bar: &Toolbar, session: &Session, _font: HFONT) {
    let p = palette::current();
    let scale = session.scale_factor();
    let main_r = (8.0 * scale).round().max(6.0) as i32;
    floating(dc, bar.bar, main_r);
    if let Some(sub) = bar.sub {
        floating(dc, sub, main_r);
    }
    if let Some(well) = bar.size_well {
        let radius = (6.0 * scale).round().max(4.0) as i32;
        blend_round(dc, well.x, well.y, well.w, well.h, radius, p.well);
    }
    for line in &bar.dividers {
        blend_round(dc, line.x, line.y, line.w.max(1), line.h.max(1), 0, p.rule);
    }
    for button in &bar.buttons {
        paint_button(dc, button, session, scale);
    }
}

fn paint_button(dc: HDC, button: &annotate::ToolButton, session: &Session, scale: f64) {
    let active_tool = matches!(button.id, Btn::Tool(tool) if session.tool == Some(tool));
    let active_size = matches!(button.id, Btn::Size(index) if session.size == index);
    let active_color = matches!(button.id, Btn::Color(index) if session.color == index);
    let hovered = session.hover == Some(button.id);
    let r = button.rect;
    let chip = (6.0 * scale).round().max(4.0) as i32;
    let p = palette::current();
    let primary = button.id == session.primary();
    if primary {
        // 完成 is the one primary action: the primary fill, always on.
        primary_button(dc, r.x, r.y, r.w, r.h, chip, hovered);
    } else if active_tool {
        blend_round(dc, r.x, r.y, r.w, r.h, chip, p.tool_plate);
    } else if matches!(button.id, Btn::Cancel) && hovered {
        blend_round(dc, r.x, r.y, r.w, r.h, chip, p.cancel_plate);
    } else if active_size || (matches!(button.id, Btn::Picker) && session.using_custom()) {
        let radius = (4.0 * scale).round().max(3.0) as i32;
        blend_round(dc, r.x, r.y, r.w, r.h, radius, p.on_plate);
    } else if hovered && !matches!(button.id, Btn::Color(_) | Btn::Picker) {
        blend_round(dc, r.x, r.y, r.w, r.h, chip, p.hover_plate);
    }
    if let Btn::Color(index) = button.id {
        paint_swatch(dc, r, COLORS[index.min(COLORS.len() - 1)], active_color, scale);
        return;
    }
    let Some(glyph) = glyph_of(button.id) else {
        return;
    };
    let px = icon_px(button.id, r);
    let tint = icon_rgb(button.id, primary, active_tool, active_size, hovered, session.using_custom());
    let Some(rgba) = editor_icons::raster(glyph, px as u32, tint) else {
        return;
    };
    let x = r.x + (r.w - px) / 2;
    let y = r.y + (r.h - px) / 2;
    blit_rgba(dc, x, y, px, &rgba);
}

fn glyph_of(id: Btn) -> Option<Glyph> {
    Some(match id {
        Btn::Tool(Tool::Rect) => Glyph::Rect,
        Btn::Tool(Tool::Ellipse) => Glyph::Ellipse,
        Btn::Tool(Tool::Arrow) => Glyph::Arrow,
        Btn::Tool(Tool::Line) => Glyph::Line,
        Btn::Tool(Tool::Pen) => Glyph::Pen,
        Btn::Tool(Tool::Marker) => Glyph::Marker,
        Btn::Tool(Tool::Mosaic) => Glyph::Mosaic,
        Btn::Tool(Tool::Text) => Glyph::Text,
        Btn::Tool(Tool::Badge) => Glyph::Badge,
        Btn::Undo => Glyph::Undo,
        Btn::Redo => Glyph::Redo,
        Btn::Copy => Glyph::Confirm,
        Btn::Save => Glyph::Save,
        Btn::Pin => Glyph::Pin,
        Btn::Long => Glyph::Long,
        Btn::Ocr => Glyph::Ocr,
        Btn::Translate => Glyph::Translate,
        Btn::Note => Glyph::Note,
        Btn::Apply => Glyph::Confirm,
        Btn::Cancel => Glyph::Cancel,
        Btn::Picker => Glyph::Picker,
        Btn::Size(0) => Glyph::SizeThin,
        Btn::Size(1) => Glyph::SizeMedium,
        Btn::Size(_) => Glyph::SizeThick,
        Btn::Color(_) => return None,
    })
}

fn icon_px(id: Btn, rect: annotate::PxRect) -> i32 {
    let px = match id {
        Btn::Picker => rect.w as f64 * 14.0 / 20.0,
        Btn::Size(_) => rect.h as f64 * 16.0 / 24.0,
        _ => rect.w as f64 * 20.0 / 32.0,
    };
    px.round().clamp(8.0, 128.0) as i32
}

fn icon_rgb(id: Btn, primary: bool, active_tool: bool, active_size: bool, hovered: bool, custom: bool) -> u32 {
    let p = palette::current();
    let tone = match id {
        _ if primary => p.on_primary,
        Btn::Cancel if hovered => p.danger,
        Btn::Picker | Btn::Size(_) => {
            if active_size || hovered || (matches!(id, Btn::Picker) && custom) {
                p.ink
            } else {
                p.faint
            }
        }
        _ if active_tool => p.accent,
        _ if hovered => p.ink,
        _ => p.muted,
    };
    palette::hex(tone)
}

fn paint_swatch(dc: HDC, rect: annotate::PxRect, color: (u8, u8, u8), active: bool, scale: f64) {
    let (red, green, blue) = color;
    let size = rect.w.min(rect.h);
    let (x, y) = (rect.x + (rect.w - size) / 2, rect.y + (rect.h - size) / 2);
    // Very dark or very light dots get a hairline rim so they show on the glass.
    let p = palette::current();
    let dark = red < 40 && green < 40 && blue < 40;
    let light = red > 230 && green > 230 && blue > 230;
    let rim = if dark {
        Some((scale as f32, p.faint))
    } else if light {
        Some((scale as f32, p.edge))
    } else {
        None
    };
    smooth_disc(dc, x, y, size, color, rim);
    if active {
        let gap = (3.0 * scale).round().max(2.0) as i32;
        let width = (2.0 * scale).max(1.5) as f32;
        let outer = size + (gap + width.ceil() as i32) * 2;
        let offset = (outer - size) / 2;
        smooth_ring(dc, x - offset, y - offset, outer, width, p.ink);
    }
}

fn blit_rgba(dc: HDC, x: i32, y: i32, px: i32, rgba: &[u8]) {
    blit_rgba_rect(dc, x, y, px, px, rgba);
}

fn blit_rgba_rect(dc: HDC, x: i32, y: i32, w: i32, h: i32, rgba: &[u8]) {
    if w < 1 || h < 1 || rgba.len() < (w as usize * h as usize * 4) {
        return;
    }
    let Ok((mem, bmp, old, bits)) = dib(w as u32, h as u32) else {
        return;
    };
    let dest = bits as *mut u8;
    let count = w as usize * h as usize;
    unsafe {
        for index in 0..count {
            let src = index * 4;
            let out = dest.add(src);
            // resvg/tiny-skia is already premultiplied RGBA. GDI wants premultiplied BGRA.
            *out = rgba[src + 2];
            *out.add(1) = rgba[src + 1];
            *out.add(2) = rgba[src];
            *out.add(3) = rgba[src + 3];
        }
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        AlphaBlend(dc, x, y, w, h, mem, 0, 0, w, h, blend);
    }
    destroy(mem, bmp, old);
}

fn draw_shape_chrome(dc: HDC, session: &Session) {
    let Some(index) = session.selected else {
        return;
    };
    let Some(shape) = session.shapes.get(index) else {
        return;
    };
    if let Some(ends) = annotate::endpoints(shape) {
        let radius = annotate::end_handle_px(session.scale_factor());
        for (x, y) in ends {
            draw_end_handle(dc, x, y, radius);
        }
        return;
    }
    let b = annotate::bounds(shape);
    let pen = unsafe { CreatePen(PS_SOLID as i32, 1, palette::cref(palette::CAPTURE)) };
    let brush = unsafe { GetStockObject(NULL_BRUSH) };
    unsafe {
        let old_p = SelectObject(dc, pen as HGDIOBJ);
        let old_b = SelectObject(dc, brush);
        Rectangle(dc, b.x, b.y, b.right(), b.bottom());
        SelectObject(dc, old_b);
        SelectObject(dc, old_p);
        DeleteObject(pen as HGDIOBJ);
    }
    let handle = (7.0 * session.scale_factor()).round().clamp(5.0, 14.0) as i32;
    let points = [
        (b.x, b.y),
        (b.x + b.w / 2, b.y),
        (b.right(), b.y),
        (b.right(), b.y + b.h / 2),
        (b.right(), b.bottom()),
        (b.x + b.w / 2, b.bottom()),
        (b.x, b.bottom()),
        (b.x, b.y + b.h / 2),
    ];
    for (x, y) in points {
        fill_rect(dc, x - handle / 2, y - handle / 2, handle, handle, rgb(255, 255, 255));
        let pen = unsafe { CreatePen(PS_SOLID as i32, 1, palette::cref(palette::CAPTURE)) };
        let hollow = unsafe { GetStockObject(NULL_BRUSH) };
        unsafe {
            let old_p = SelectObject(dc, pen as HGDIOBJ);
            let old_b = SelectObject(dc, hollow);
            Rectangle(dc, x - handle / 2, y - handle / 2, x + (handle - handle / 2), y + (handle - handle / 2));
            SelectObject(dc, old_b);
            SelectObject(dc, old_p);
            DeleteObject(pen as HGDIOBJ);
        }
    }
}

fn clip_to(dc: HDC, rect: annotate::PxRect, paint: impl FnOnce()) {
    unsafe {
        let saved = SaveDC(dc);
        IntersectClipRect(dc, rect.x, rect.y, rect.right(), rect.bottom());
        paint();
        if saved != 0 {
            RestoreDC(dc, saved);
        }
    }
}

fn draw_tip(dc: HDC, x: i32, y: i32, text: &str, font: HFONT, screen_w: i32) {
    let label = wide(text);
    let mut bounds = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    unsafe {
        SelectObject(dc, font as HGDIOBJ);
        DrawTextW(dc, label.as_ptr(), -1, &mut bounds, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
    }
    let w = (bounds.right - bounds.left) + 16;
    let h = (bounds.bottom - bounds.top) + 8;
    let mut left = x;
    if left + w > screen_w {
        left = (screen_w - w).max(0);
    }
    let top = (y - h - 6).max(2);
    panel_round(dc, left, top, w, h, h / 4, 245);
    bounds.left = left;
    bounds.top = top;
    bounds.right = left + w;
    bounds.bottom = top + h;
    unsafe {
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, palette::cref(palette::current().ink));
        DrawTextW(dc, label.as_ptr(), -1, &mut bounds, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
    }
}

fn draw_chip(dc: HDC, x: i32, y: i32, text: &[u16], font: HFONT) {
    let mut bounds = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    unsafe {
        SelectObject(dc, font as HGDIOBJ);
        DrawTextW(dc, text.as_ptr(), -1, &mut bounds, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
    }
    let w = (bounds.right - bounds.left) + 20;
    let h = (bounds.bottom - bounds.top) + 6;
    panel_round(dc, x, y, w, h.max(18), h.max(18) / 4, 245);
    bounds.left = x;
    bounds.top = y;
    bounds.right = x + w;
    bounds.bottom = y + h.max(18);
    unsafe {
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, palette::cref(palette::current().ink));
        DrawTextW(dc, text.as_ptr(), -1, &mut bounds, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
    }
}

/// A floating bar: a soft shadow just below, then the panel.
fn floating(dc: HDC, rect: annotate::PxRect, radius: i32) {
    if rect.w < 4 || rect.h < 4 {
        return;
    }
    let radius = radius.max(4).min(rect.h / 2).min(rect.w / 2);
    blend_round(dc, rect.x, rect.y + 2, rect.w, rect.h, radius, ((0, 0, 0), palette::current().shadow));
    panel_round(dc, rect.x, rect.y, rect.w, rect.h, radius, 248);
}

/// A rounded panel in the theme's `base`, with a one-pixel hairline that
/// follows the curve, blended at `alpha`. Depth comes from the shadow under
/// it, not from glow.
pub(crate) fn panel_round(dc: HDC, x: i32, y: i32, w: i32, h: i32, radius: i32, alpha: u32) {
    let p = palette::current();
    let (base, ink) = (p.base, p.ink);
    shade_round(dc, x, y, w, h, radius, |_, _, d| {
        let edge = (d + 1.5).clamp(0.0, 1.0) * 0.14;
        let mix = |base: u8, ink: u8| f32::from(base) + (f32::from(ink) - f32::from(base)) * edge;
        ([mix(base.0, ink.0), mix(base.1, ink.1), mix(base.2, ink.2)], alpha as f32 / 255.0)
    });
}

/// A keycap on a panel: `ink` at 8% inside a 22% hairline.
fn keycap_round(dc: HDC, x: i32, y: i32, w: i32, h: i32, radius: i32) {
    let ink = palette::current().ink;
    let ink = [f32::from(ink.0), f32::from(ink.1), f32::from(ink.2)];
    shade_round(dc, x, y, w, h, radius, |_, _, d| {
        let edge = (d + 1.5).clamp(0.0, 1.0);
        (ink, 0.08 + 0.14 * edge)
    });
}

/// A colour sample on a panel: `tone` with an `ink` hairline at 25%, so white
/// on the light panel and black on the dark one still show an edge.
pub(crate) fn color_swatch(dc: HDC, x: i32, y: i32, w: i32, h: i32, radius: i32, tone: Rgb) {
    let ink = palette::current().ink;
    shade_round(dc, x, y, w, h, radius, |_, _, d| {
        let edge = (d + 1.5).clamp(0.0, 1.0) * 0.25;
        let mix = |tone: u8, ink: u8| f32::from(tone) + (f32::from(ink) - f32::from(tone)) * edge;
        ([mix(tone.0, ink.0), mix(tone.1, ink.1), mix(tone.2, ink.2)], 1.0)
    });
}

/// An opaque fill with anti-aliased corners.
fn solid_round(dc: HDC, x: i32, y: i32, w: i32, h: i32, radius: i32, tone: Rgb) {
    let color = [f32::from(tone.0), f32::from(tone.1), f32::from(tone.2)];
    shade_round(dc, x, y, w, h, radius, |_, _, _| (color, 1.0));
}

/// The one primary button, in `--primary-press` while hovered.
pub(crate) fn primary_button(dc: HDC, x: i32, y: i32, w: i32, h: i32, radius: i32, hovered: bool) {
    let p = palette::current();
    solid_round(dc, x, y, w, h, radius, if hovered { p.primary_hover } else { p.primary });
}

/// Signed distance from (`px`, `py`) to a `w` × `h` rect with corner radius
/// `r`: negative inside, positive outside, in pixels.
fn round_sdf(px: f32, py: f32, w: f32, h: f32, r: f32) -> f32 {
    let (hx, hy) = (w / 2.0, h / 2.0);
    let r = r.min(hx).min(hy).max(0.0);
    let qx = (px - hx).abs() - (hx - r);
    let qy = (py - hy).abs() - (hy - r);
    let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    outside + qx.max(qy).min(0.0) - r
}

/// Blends a `w` × `h` box at (`x`, `y`) whose straight RGB and opacity
/// `shade` picks per pixel centre. Opacity 0 leaves the pixel alone.
fn shade_box(dc: HDC, x: i32, y: i32, w: i32, h: i32, shade: impl Fn(f32, f32) -> ([f32; 3], f32)) {
    if w < 1 || h < 1 {
        return;
    }
    let (mem, bmp, old, bits) = match dib(w as u32, h as u32) {
        Ok(dib) => dib,
        Err(_) => return,
    };
    let pixels = bits as *mut u8;
    for index in 0..w as usize * h as usize {
        let px = (index % w as usize) as f32 + 0.5;
        let py = (index / w as usize) as f32 + 0.5;
        let ([r, g, b], a) = shade(px, py);
        let a = a.clamp(0.0, 1.0);
        unsafe {
            let p = pixels.add(index * 4);
            *p = (b.clamp(0.0, 255.0) * a).round() as u8;
            *p.add(1) = (g.clamp(0.0, 255.0) * a).round() as u8;
            *p.add(2) = (r.clamp(0.0, 255.0) * a).round() as u8;
            *p.add(3) = (a * 255.0).round() as u8;
        }
    }
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: 255,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };
    unsafe { AlphaBlend(dc, x, y, w, h, mem, 0, 0, w, h, blend) };
    destroy(mem, bmp, old);
}

/// A rounded rect with anti-aliased corners: `shade` gets the pixel centre
/// and its signed distance to the edge, and returns colour and opacity; the
/// opacity is then scaled by how much of the pixel the shape covers.
fn shade_round(dc: HDC, x: i32, y: i32, w: i32, h: i32, radius: i32, shade: impl Fn(f32, f32, f32) -> ([f32; 3], f32)) {
    let (fw, fh, fr) = (w as f32, h as f32, radius as f32);
    shade_box(dc, x, y, w, h, |px, py| {
        let d = round_sdf(px, py, fw, fh, fr);
        let cover = (0.5 - d).clamp(0.0, 1.0);
        if cover <= 0.0 {
            return ([0.0; 3], 0.0);
        }
        let (color, alpha) = shade(px - 0.5, py - 0.5, d);
        (color, alpha * cover)
    });
}

fn blend_round(dc: HDC, x: i32, y: i32, w: i32, h: i32, radius: i32, (tone, alpha): Plate) {
    let color = [f32::from(tone.0), f32::from(tone.1), f32::from(tone.2)];
    shade_round(dc, x, y, w, h, radius, |_, _, _| (color, f32::from(alpha) / 255.0));
}

/// An anti-aliased disc filling the `size` box at (`x`, `y`), optionally with a ring of `ring`
/// pixels in `ring_color` around its rim.
fn smooth_disc(dc: HDC, x: i32, y: i32, size: i32, color: (u8, u8, u8), ring: Option<(f32, (u8, u8, u8))>) {
    let fill = [f32::from(color.0), f32::from(color.1), f32::from(color.2)];
    shade_round(dc, x, y, size, size, size / 2 + 1, |_, _, d| match ring {
        Some((width, rim)) => {
            let t = (d + width + 0.5).clamp(0.0, 1.0);
            let rim = [f32::from(rim.0), f32::from(rim.1), f32::from(rim.2)];
            ([0, 1, 2].map(|i| fill[i] + (rim[i] - fill[i]) * t), 1.0)
        }
        None => (fill, 1.0),
    });
}

/// An anti-aliased ring `width` pixels wide whose outer edge fills `size`.
fn smooth_ring(dc: HDC, x: i32, y: i32, size: i32, width: f32, color: (u8, u8, u8)) {
    let rgb = [f32::from(color.0), f32::from(color.1), f32::from(color.2)];
    let s = size as f32;
    shade_box(dc, x, y, size, size, |px, py| {
        let d = round_sdf(px, py, s, s, s / 2.0);
        let outer = (0.5 - d).clamp(0.0, 1.0);
        let inner = (0.5 + d + width).clamp(0.0, 1.0);
        (rgb, outer * inner)
    });
}

fn blend_poly(dc: HDC, pts: &[(i32, i32)], radius: i32, color: u32, alpha: u8) {
    if pts.is_empty() || radius <= 0 {
        return;
    }
    let mut min_x = pts[0].0;
    let mut min_y = pts[0].1;
    let mut max_x = pts[0].0;
    let mut max_y = pts[0].1;
    for (x, y) in pts {
        min_x = min_x.min(*x);
        min_y = min_y.min(*y);
        max_x = max_x.max(*x);
        max_y = max_y.max(*y);
    }
    // Only the part inside the clip: while drawing, that is round the draft.
    let clip = clip_box(dc);
    min_x = (min_x - radius).max(clip.left);
    min_y = (min_y - radius).max(clip.top);
    max_x = (max_x + radius).min(clip.right);
    max_y = (max_y + radius).min(clip.bottom);
    if max_x <= min_x || max_y <= min_y {
        return;
    }
    let w = (max_x - min_x) as u32;
    let h = (max_y - min_y) as u32;
    if w > 4000 || h > 4000 {
        return;
    }
    let Ok((mem, bmp, old, bits)) = dib(w, h) else {
        return;
    };
    let (red, green, blue) = ((color >> 16) as u8, (color >> 8) as u8, color as u8);
    let pixels = bits as *mut u8;
    let limit = radius as f64;
    let a = u32::from(alpha);
    let ink = [(u32::from(blue) * a / 255) as u8, (u32::from(green) * a / 255) as u8, (u32::from(red) * a / 255) as u8, alpha];
    let segments: Vec<((i32, i32), (i32, i32))> =
        if pts.len() == 1 { vec![(pts[0], pts[0])] } else { pts.windows(2).map(|pair| (pair[0], pair[1])).collect() };
    // Each segment marks the pixels near it, so the cost follows the stroke's
    // length rather than its bounding box times its segment count.
    for ((x0, y0), (x1, y1)) in segments {
        let left = (x0.min(x1) - radius).max(min_x);
        let top = (y0.min(y1) - radius).max(min_y);
        let right = (x0.max(x1) + radius + 1).min(max_x);
        let bottom = (y0.max(y1) + radius + 1).min(max_y);
        for py in top..bottom {
            for px in left..right {
                let near = if (x0, y0) == (x1, y1) {
                    (px - x0).abs().max((py - y0).abs()) as f64 <= limit
                } else {
                    dist_seg(px, py, x0, y0, x1, y1) <= limit
                };
                if near {
                    let i = ((py - min_y) as usize * w as usize + (px - min_x) as usize) * 4;
                    unsafe { std::ptr::copy_nonoverlapping(ink.as_ptr(), pixels.add(i), 4) };
                }
            }
        }
    }
    unsafe {
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        AlphaBlend(dc, min_x, min_y, w as i32, h as i32, mem, 0, 0, w as i32, h as i32, blend);
    }
    destroy(mem, bmp, old);
}

/// The bounds of `dc`'s clip; all of it when that cannot be read.
fn clip_box(dc: HDC) -> RECT {
    let mut rect = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    if unsafe { GetClipBox(dc, &mut rect) } == 0 {
        return RECT { left: i32::MIN / 4, top: i32::MIN / 4, right: i32::MAX / 4, bottom: i32::MAX / 4 };
    }
    rect
}

fn dist_seg(px: i32, py: i32, x0: i32, y0: i32, x1: i32, y1: i32) -> f64 {
    let (px, py) = (f64::from(px), f64::from(py));
    let (x0, y0, x1, y1) = (f64::from(x0), f64::from(y0), f64::from(x1), f64::from(y1));
    let dx = x1 - x0;
    let dy = y1 - y0;
    let len2 = dx * dx + dy * dy;
    if len2 < 0.01 {
        return (px - x0).hypot(py - y0);
    }
    let t = (((px - x0) * dx + (py - y0) * dy) / len2).clamp(0.0, 1.0);
    (px - (x0 + t * dx)).hypot(py - (y0 + t * dy))
}

fn mosaic(dc: HDC, bits: usize, width: u32, height: u32, x: i32, y: i32, w: i32, h: i32, block: i32) {
    if bits == 0 || w < 1 || h < 1 {
        return;
    }
    let block = block.max(2);
    // Only the blocks inside the clip, on the shape's own grid.
    let clip = clip_box(dc);
    let (end_x, end_y) = ((x + w).min(clip.right), (y + h).min(clip.bottom));
    let mut by = y + (clip.top - y).max(0) / block * block;
    while by < end_y {
        let mut bx = x + (clip.left - x).max(0) / block * block;
        while bx < end_x {
            let sx = bx.clamp(0, width as i32 - 1);
            let sy = by.clamp(0, height as i32 - 1);
            let i = (sy as usize * width as usize + sx as usize) * 4;
            let (b, g, r) = unsafe {
                let p = bits as *const u8;
                (*p.add(i), *p.add(i + 1), *p.add(i + 2))
            };
            let bw = block.min(x + w - bx).max(1);
            let bh = block.min(y + h - by).max(1);
            fill_rect(dc, bx, by, bw, bh, rgb(u32::from(r), u32::from(g), u32::from(b)));
            bx += block;
        }
        by += block;
    }
}

fn draw_text(dc: HDC, x: i32, y: i32, text: &str, size: i32, color: COLORREF) {
    let font = unsafe { CreateFontW(-size.max(10), 0, 0, 0, 600, 0, 0, 0, DEFAULT_CHARSET as u32, 0, 0, 0, 0, YAHEI.as_ptr()) };
    if font.is_null() {
        return;
    }
    let label = wide(text);
    unsafe {
        let old = SelectObject(dc, font as HGDIOBJ);
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, color);
        let mut bounds = RECT { left: x, top: y, right: x + size * text.chars().count() as i32 + 8, bottom: y + (size as f64 * 1.4) as i32 };
        DrawTextW(dc, label.as_ptr(), -1, &mut bounds, DT_NOPREFIX);
        SelectObject(dc, old);
        DeleteObject(font as HGDIOBJ);
    }
}

fn draw_badge(dc: HDC, x: i32, y: i32, n: u32, radius: i32, color: COLORREF) {
    let brush = unsafe { CreateSolidBrush(color) };
    unsafe {
        let old = SelectObject(dc, brush as HGDIOBJ);
        Ellipse(dc, x - radius, y - radius, x + radius, y + radius);
        SelectObject(dc, old);
        DeleteObject(brush as HGDIOBJ);
    }
    let font = unsafe { CreateFontW(-(radius.max(8)), 0, 0, 0, 700, 0, 0, 0, DEFAULT_CHARSET as u32, 0, 0, 0, 0, YAHEI.as_ptr()) };
    let label = wide(&n.to_string());
    if !font.is_null() {
        unsafe {
            let old = SelectObject(dc, font as HGDIOBJ);
            SetBkMode(dc, TRANSPARENT as i32);
            SetTextColor(dc, rgb(255, 255, 255));
            let mut bounds = RECT { left: x - radius, top: y - radius, right: x + radius, bottom: y + radius };
            DrawTextW(dc, label.as_ptr(), -1, &mut bounds, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
            SelectObject(dc, old);
            DeleteObject(font as HGDIOBJ);
        }
    }
}

/// `annotate::arrow_geom`, anti-aliased with tiny-skia over just the part
/// inside the clip, then blended on.
fn draw_arrow(dc: HDC, x0: i32, y0: i32, x1: i32, y1: i32, width: i32, color: u32) {
    use resvg::tiny_skia::{FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, Transform};
    let geom = annotate::arrow_geom(x0, y0, x1, y1, width);
    let w = f64::from(width.max(2));
    let points = [geom.tail, geom.neck].into_iter().chain(geom.head);
    let (mut left, mut top, mut right, mut bottom) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for (x, y) in points {
        (left, top, right, bottom) = (left.min(x), top.min(y), right.max(x), bottom.max(y));
    }
    let clip = clip_box(dc);
    let reach = w / 2.0 + 2.0;
    let left = ((left - reach).floor() as i32).max(clip.left);
    let top = ((top - reach).floor() as i32).max(clip.top);
    let right = ((right + reach).ceil() as i32).min(clip.right);
    let bottom = ((bottom + reach).ceil() as i32).min(clip.bottom);
    if right <= left || bottom <= top || right - left > 8192 || bottom - top > 8192 {
        return;
    }
    let (pw, ph) = ((right - left) as u32, (bottom - top) as u32);
    let Some(mut pixmap) = Pixmap::new(pw, ph) else {
        return;
    };
    let mut paint = Paint::default();
    paint.set_color_rgba8((color >> 16) as u8, (color >> 8) as u8, color as u8, 255);
    paint.anti_alias = true;
    let at = Transform::from_translate(-left as f32, -top as f32);
    let pt = |(x, y): (f64, f64)| (x as f32, y as f32);
    let mut shaft = PathBuilder::new();
    let ((tx, ty), (nx, ny)) = (pt(geom.tail), pt(geom.neck));
    shaft.move_to(tx, ty);
    shaft.line_to(nx, ny);
    if let Some(path) = shaft.finish() {
        let stroke = Stroke { width: w as f32, line_cap: LineCap::Round, ..Stroke::default() };
        pixmap.stroke_path(&path, &paint, &stroke, at, None);
    }
    let mut head = PathBuilder::new();
    let [tip, wing, notch, other] = geom.head.map(pt);
    head.move_to(tip.0, tip.1);
    for (x, y) in [wing, notch, other] {
        head.line_to(x, y);
    }
    head.close();
    if let Some(path) = head.finish() {
        pixmap.fill_path(&path, &paint, FillRule::Winding, at, None);
        // A thin round-joined outline softens the tip and wing points.
        let soften = Stroke { width: (w * 0.35).max(1.0) as f32, line_join: LineJoin::Round, ..Stroke::default() };
        pixmap.stroke_path(&path, &paint, &soften, at, None);
    }
    blit_rgba_rect(dc, left, top, pw as i32, ph as i32, pixmap.data());
}

/// A white dot ringed in the capture colour, with a faint shadow so it reads
/// on light and dark screenshots alike.
fn draw_end_handle(dc: HDC, x: i32, y: i32, radius: i32) {
    use resvg::tiny_skia::{FillRule, Paint, PathBuilder, Pixmap, Stroke, Transform};
    let r = radius.max(3) as f32;
    let ring = (r * 0.4).max(1.5);
    let reach = (r + ring + 2.0).ceil() as i32;
    let clip = clip_box(dc);
    let (left, top) = ((x - reach).max(clip.left), (y - reach).max(clip.top));
    let (right, bottom) = ((x + reach + 1).min(clip.right), (y + reach + 1).min(clip.bottom));
    if right <= left || bottom <= top {
        return;
    }
    let (pw, ph) = ((right - left) as u32, (bottom - top) as u32);
    let Some(mut pixmap) = Pixmap::new(pw, ph) else {
        return;
    };
    let at = Transform::from_translate(-left as f32, -top as f32);
    let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
    let mut paint = Paint::default();
    paint.anti_alias = true;
    if let Some(shadow) = PathBuilder::from_circle(cx, cy + 0.5, r + ring / 2.0 + 1.0) {
        paint.set_color_rgba8(0, 0, 0, 60);
        pixmap.fill_path(&shadow, &paint, FillRule::Winding, at, None);
    }
    if let Some(dot) = PathBuilder::from_circle(cx, cy, r) {
        paint.set_color_rgba8(255, 255, 255, 255);
        pixmap.fill_path(&dot, &paint, FillRule::Winding, at, None);
        let (cr, cg, cb) = palette::CAPTURE;
        paint.set_color_rgba8(cr, cg, cb, 255);
        pixmap.stroke_path(&dot, &paint, &Stroke { width: ring, ..Stroke::default() }, at, None);
    }
    blit_rgba_rect(dc, left, top, pw as i32, ph as i32, pixmap.data());
}

fn stroke_poly(dc: HDC, pts: &[(i32, i32)], width: i32, color: COLORREF) {
    if pts.len() == 1 {
        let r = width.max(2);
        let brush = unsafe { CreateSolidBrush(color) };
        unsafe {
            let old = SelectObject(dc, brush as HGDIOBJ);
            Ellipse(dc, pts[0].0 - r, pts[0].1 - r, pts[0].0 + r, pts[0].1 + r);
            SelectObject(dc, old);
            DeleteObject(brush as HGDIOBJ);
        }
        return;
    }
    if pts.len() < 2 {
        return;
    }
    let points: Vec<POINT> = pts.iter().map(|(x, y)| POINT { x: *x, y: *y }).collect();
    let pen = geo_pen(width, color);
    unsafe {
        let old = SelectObject(dc, pen as HGDIOBJ);
        Polyline(dc, points.as_ptr(), points.len() as i32);
        SelectObject(dc, old);
        DeleteObject(pen as HGDIOBJ);
    }
}

fn stroke_line(dc: HDC, x0: i32, y0: i32, x1: i32, y1: i32, width: i32, color: COLORREF) {
    let pen = geo_pen(width.max(1), color);
    unsafe {
        let old = SelectObject(dc, pen as HGDIOBJ);
        MoveToEx(dc, x0, y0, std::ptr::null_mut());
        LineTo(dc, x1, y1);
        SelectObject(dc, old);
        DeleteObject(pen as HGDIOBJ);
    }
}

fn fill_ellipse(dc: HDC, x: i32, y: i32, w: i32, h: i32, color: COLORREF) {
    let brush = unsafe { CreateSolidBrush(color) };
    let pen = unsafe { CreatePen(PS_SOLID as i32, 1, color) };
    unsafe {
        let old_b = SelectObject(dc, brush as HGDIOBJ);
        let old_p = SelectObject(dc, pen as HGDIOBJ);
        Ellipse(dc, x, y, x + w, y + h);
        SelectObject(dc, old_p);
        SelectObject(dc, old_b);
        DeleteObject(pen as HGDIOBJ);
        DeleteObject(brush as HGDIOBJ);
    }
}

fn fill_rect(dc: HDC, x: i32, y: i32, w: i32, h: i32, color: COLORREF) {
    let brush = unsafe { CreateSolidBrush(color) };
    let rect = RECT { left: x, top: y, right: x + w, bottom: y + h };
    unsafe {
        FillRect(dc, &rect, brush);
        DeleteObject(brush as HGDIOBJ);
    }
}

fn fill_round(dc: HDC, x: i32, y: i32, w: i32, h: i32, radius: i32, color: COLORREF) {
    let brush = unsafe { CreateSolidBrush(color) };
    let pen = unsafe { CreatePen(PS_SOLID as i32, 1, color) };
    unsafe {
        let old_b = SelectObject(dc, brush as HGDIOBJ);
        let old_p = SelectObject(dc, pen as HGDIOBJ);
        RoundRect(dc, x, y, x + w, y + h, radius * 2, radius * 2);
        SelectObject(dc, old_p);
        SelectObject(dc, old_b);
        DeleteObject(pen as HGDIOBJ);
        DeleteObject(brush as HGDIOBJ);
    }
}

fn geo_pen(width: i32, color: COLORREF) -> HPEN {
    let brush = LOGBRUSH { lbStyle: BS_SOLID, lbColor: color, lbHatch: 0 };
    let style = (PS_GEOMETRIC | PS_SOLID | PS_ENDCAP_ROUND | PS_JOIN_ROUND) as u32;
    unsafe { ExtCreatePen(style, width.max(1) as u32, &brush, 0, std::ptr::null()) }
}

fn rgb_of(color: u32) -> COLORREF {
    let r = (color >> 16) & 255;
    let g = (color >> 8) & 255;
    let b = color & 255;
    rgb(r, g, b)
}

fn rgb(r: u32, g: u32, b: u32) -> COLORREF {
    r | (g << 8) | (b << 16)
}

pub(crate) fn to_png(bgra: &[u8], width: u32, height: u32) -> Result<Vec<u8>, String> {
    let mut rgba = bgra.to_vec();
    for pixel in rgba.chunks_exact_mut(4) {
        pixel.swap(0, 2);
        pixel[3] = 255;
    }
    crate::pixels::encode_png(&rgba, width, height)
}

fn to_dib24(bgra: &[u8], width: u32, height: u32) -> Result<Vec<u8>, String> {
    let stride = ((width as usize * 3 + 3) / 4) * 4;
    let header = std::mem::size_of::<BITMAPINFOHEADER>();
    let mut out = vec![0u8; header + stride * height as usize];
    let info = BITMAPINFOHEADER {
        biSize: header as u32,
        biWidth: width as i32,
        biHeight: height as i32,
        biPlanes: 1,
        biBitCount: 24,
        biCompression: BI_RGB,
        biSizeImage: (stride * height as usize) as u32,
        biXPelsPerMeter: 0,
        biYPelsPerMeter: 0,
        biClrUsed: 0,
        biClrImportant: 0,
    };
    unsafe {
        std::ptr::copy_nonoverlapping((&info as *const BITMAPINFOHEADER) as *const u8, out.as_mut_ptr(), header);
    }
    for y in 0..height as usize {
        let src_y = height as usize - 1 - y;
        for x in 0..width as usize {
            let s = (src_y * width as usize + x) * 4;
            let d = header + y * stride + x * 3;
            if s + 2 < bgra.len() && d + 2 < out.len() {
                out[d] = bgra[s];
                out[d + 1] = bgra[s + 1];
                out[d + 2] = bgra[s + 2];
            }
        }
    }
    Ok(out)
}

fn global_bytes(bytes: &[u8]) -> Option<windows_sys::Win32::Foundation::HANDLE> {
    unsafe {
        let handle = GlobalAlloc(GMEM_MOVEABLE, bytes.len());
        if handle.is_null() {
            return None;
        }
        let locked = GlobalLock(handle);
        if locked.is_null() {
            return None;
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), locked as *mut u8, bytes.len());
        GlobalUnlock(handle);
        Some(handle)
    }
}

pub(crate) fn dib(width: u32, height: u32) -> Result<(HDC, HBITMAP, HGDIOBJ, usize), String> {
    let screen = unsafe { GetDC(std::ptr::null_mut()) };
    if screen.is_null() {
        return Err("无法创建图像".into());
    }
    let memory = unsafe { CreateCompatibleDC(screen) };
    unsafe { ReleaseDC(std::ptr::null_mut(), screen) };
    if memory.is_null() {
        return Err("无法创建图像".into());
    }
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
        bmiColors: [RGBQUAD { rgbBlue: 0, rgbGreen: 0, rgbRed: 0, rgbReserved: 0 }],
    };
    let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
    let bitmap = unsafe { CreateDIBSection(memory, &info, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0) };
    if bitmap.is_null() || bits.is_null() {
        unsafe { DeleteDC(memory) };
        return Err("无法创建图像".into());
    }
    let previous = unsafe { SelectObject(memory, bitmap as HGDIOBJ) };
    Ok((memory, bitmap, previous, bits as usize))
}

pub(crate) fn destroy(dc: HDC, bitmap: HBITMAP, previous: HGDIOBJ) {
    unsafe {
        if !dc.is_null() && !previous.is_null() {
            SelectObject(dc, previous);
        }
        if !bitmap.is_null() {
            DeleteObject(bitmap as HGDIOBJ);
        }
        if !dc.is_null() {
            DeleteDC(dc);
        }
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn wide_raw(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

#[cfg(test)]
mod render_tests {
    use super::*;

    /// A highlighter stroke and a mosaic painted under a clip, as while a
    /// draft repaints round itself, give the same pixels there as painted whole.
    #[test]
    fn clipped_paint_matches_whole_paint() {
        let (w, h) = (300u32, 200u32);
        let shapes = vec![
            Shape::Marker { pts: vec![(20, 30), (120, 80), (260, 50), (230, 20)], color: 0x00f5_9e42, width: 14 },
            Shape::Mosaic { x: 40, y: 120, w: 150, h: 70, block: 9 },
        ];
        let paint = |clip: Option<(i32, i32, i32, i32)>| {
            let (dc, bmp, old, bits) = dib(w, h).expect("dib");
            let pixels = bits as *mut u8;
            for i in 0..(w * h) as usize {
                unsafe {
                    *pixels.add(i * 4) = (i % 251) as u8;
                    *pixels.add(i * 4 + 1) = (i % 13 * 19) as u8;
                    *pixels.add(i * 4 + 2) = (i / 300 % 256) as u8;
                    *pixels.add(i * 4 + 3) = 255;
                }
            }
            if let Some((l, t, r, b)) = clip {
                unsafe { IntersectClipRect(dc, l, t, r, b) };
            }
            paint_shapes(dc, bits, w, h, &shapes, 0, 0);
            let mut out = vec![0u8; (w * h * 4) as usize];
            unsafe { std::ptr::copy_nonoverlapping(bits as *const u8, out.as_mut_ptr(), out.len()) };
            destroy(dc, bmp, old);
            out
        };
        let whole = paint(None);
        let (l, t, r, b) = (70, 40, 213, 157);
        let clipped = paint(Some((l, t, r, b)));
        for y in t..b {
            for x in l..r {
                let i = ((y * w as i32 + x) * 4) as usize;
                assert_eq!(whole[i..i + 3], clipped[i..i + 3], "pixel ({x}, {y})");
            }
        }
    }

    /// Draws `paint` onto a mock desktop and writes it as `name` under `TIP_SHOTS`.
    fn shot(name: &str, w: u32, h: u32, paint: impl FnOnce(HDC, usize)) {
        let (dc, bmp, old, bits) = dib(w, h).expect("dib");
        let (wi, hi) = (w as i32, h as i32);
        fill_rect(dc, 0, 0, wi, hi, rgb(0xd4, 0xd4, 0xd8));
        fill_rect(dc, wi / 10, hi / 10, wi * 8 / 10, hi * 7 / 10, rgb(0xfa, 0xfa, 0xfa));
        for row in 0..6 {
            let width = wi * (30 + (row * 13) % 40) / 100;
            fill_rect(dc, wi / 10 + 32, hi / 10 + 40 + row * 34, width, 12, rgb(0xd4, 0xd4, 0xd8));
        }
        paint(dc, bits);
        let bytes = w as usize * h as usize * 4;
        let mut bgra = vec![0u8; bytes];
        unsafe { std::ptr::copy_nonoverlapping(bits as *const u8, bgra.as_mut_ptr(), bytes) };
        destroy(dc, bmp, old);
        let dir = std::env::var("TIP_SHOTS").map(std::path::PathBuf::from).unwrap_or_else(|_| std::env::temp_dir());
        std::fs::create_dir_all(&dir).expect("out dir");
        std::fs::write(dir.join(name), to_png(&bgra, w, h).expect("png")).expect("write");
    }

    /// The native chrome in both themes as PNGs, to check by eye:
    /// `TIP_SHOTS=… cargo test --lib annotate_win::render_tests -- --ignored`.
    #[test]
    #[ignore]
    fn native_chrome_to_png() {
        for (light, theme) in [(false, "dark"), (true, "light")] {
            palette::set_light(light);
            chrome_to_png(theme);
        }
        palette::set_light(false);
    }

    fn chrome_to_png(theme: &str) {
        let scale = 1.5;
        let (w, h) = (1500u32, 900u32);
        let shot = |name: &str, w: u32, h: u32, paint: &mut dyn FnMut(HDC, usize)| {
            shot(&format!("native-{theme}-{name}.png"), w, h, |dc, bits| paint(dc, bits));
        };
        shot("editor", w, h, &mut |dc, bits| {
            let mut session = Session::new(annotate::PxRect { x: 300, y: 180, w: 840, h: 420 }, w as i32, h as i32, scale);
            session.tool = Some(Tool::Rect);
            session.shapes.push(Shape::Rect { x: 360, y: 240, w: 300, h: 120, color: 0x00ef_4444, width: 4 });
            session.hover = Some(Btn::Copy);
            let font = ui_font(12.0, scale, 600);
            let small = ui_font(12.0, scale, 400);
            paint(dc, dc, bits, w, h, &session, font, small);
            unsafe {
                DeleteObject(font);
                DeleteObject(small);
            }
        });
        shot("arrows", 720, 300, &mut |dc, bits| {
            let shapes: Vec<Shape> = annotate::widths(scale)
                .into_iter()
                .enumerate()
                .flat_map(|(row, width)| {
                    let y = 60 + row as i32 * 80;
                    [
                        Shape::Arrow { x0: 40, y0: y + 30, x1: 240, y1: y, color: 0x00ef_4444, width },
                        Shape::Arrow { x0: 300, y0: y, x1: 480, y1: y, color: 0x003b_82f6, width },
                        Shape::Arrow { x0: 680, y0: y - 30, x1: 540, y1: y + 30, color: 0x0022_c55e, width },
                    ]
                })
                .collect();
            paint_shapes(dc, bits, 720, 300, &shapes, 0, 0);
        });
        shot("arrow-selected", 520, 220, &mut |dc, bits| {
            let mut session = Session::new(annotate::PxRect { x: 0, y: 0, w: 520, h: 220 }, 520, 220, scale);
            session.shapes.push(Shape::Arrow { x0: 60, y0: 170, x1: 300, y1: 50, color: 0x00ef_4444, width: 6 });
            session.shapes.push(Shape::Line { x0: 360, y0: 60, x1: 470, y1: 170, color: 0x003b_82f6, width: 4 });
            paint_shapes(dc, bits, 520, 220, &session.shapes, 0, 0);
            session.selected = Some(0);
            draw_shape_chrome(dc, &session);
            session.selected = Some(1);
            draw_shape_chrome(dc, &session);
        });
        shot("hint", w, 300, &mut |dc, _| {
            let font = ui_font(13.0, scale, 400);
            let key_font = mono_font(11.0, scale);
            hint_line(dc, ("拖出区域，松开即确认。", "Esc", "或右键退出"), w as i32, 300, font, key_font, scale);
            unsafe {
                DeleteObject(font);
                DeleteObject(key_font);
            }
        });
        let layout = menu_layout(scale);
        shot("pin-menu", layout.w as u32 + 80, layout.h as u32 + 80, &mut |dc, _| {
            let (mem, bmp, old, _) = dib(layout.w as u32, layout.h as u32).expect("dib");
            draw_menu(mem, &layout, scale, Some(0), 2, 0x00f5_9e42, 0);
            unsafe { BitBlt(dc, 40, 40, layout.w, layout.h, mem, 0, 0, SRCCOPY) };
            destroy(mem, bmp, old);
        });
        shot("pin-hint", 420, 240, &mut |dc, _| paint_hint(dc, 420, 240, "透明度 40%", scale));
        shot("pin-controls", 420, 300, &mut |dc, _| {
            paint_close(dc, &close_geom(420, 2, scale), scale);
            if let Some(slider) = slider_geom(420, 300, 2, scale) {
                paint_slider(dc, &slider, 40, scale);
            }
        });
    }
}
