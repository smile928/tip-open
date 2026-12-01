//! Native screenshot overlay for Windows.
//!
//! One pre-created topmost popup per monitor paints the frozen frame with GDI.
//! The webview overlay stays the fallback when these windows cannot be created.
//! Selection is drag-only: mouse-up confirms, Esc and right-click leave.
//! 截图 (ShotMode::Annotate) keeps this window and edits in place.

use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, Once};
use std::time::{Duration, Instant};

use crate::palette;

use tauri::{AppHandle, Manager, Runtime};
use windows_sys::Win32::Foundation::{COLORREF, GetLastError, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{
    DWMWA_TRANSITIONS_FORCEDISABLED, DwmFlush, DwmSetWindowAttribute,
};
use windows_sys::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, AlphaBlend, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    BeginPaint, BitBlt, CLEARTYPE_QUALITY, COLORONCOLOR, CombineRgn, CreateCompatibleBitmap,
    CreateCompatibleDC, CreateDIBSection, CreateFontW, CreatePen, CreateRectRgn, CreateSolidBrush,
    DEFAULT_CHARSET, DIB_RGB_COLORS, DT_CALCRECT, DT_CENTER, DT_LEFT, DT_NOPREFIX, DT_RIGHT,
    DT_SINGLELINE, DeleteDC, DeleteObject, DrawTextW, EndPaint, FW_NORMAL, FillRect, GetDC,
    GetStockObject, GetUpdateRgn, HBITMAP, HDC, HFONT, HGDIOBJ, InvalidateRect, InvalidateRgn, LineTo,
    MoveToEx, NULL_BRUSH, PAINTSTRUCT, PS_SOLID, RGBQUAD, RGN_OR, RGN_XOR, Rectangle, ReleaseDC, SRCCOPY,
    SelectClipRgn, SelectObject, SetBkMode,
    SetStretchBltMode, SetTextColor, StretchBlt, TRANSPARENT, UpdateWindow,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::SystemInformation::GetTickCount;
use windows_sys::Win32::System::Threading::{AttachThreadInput, GetCurrentProcessId, GetCurrentThreadId};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetDoubleClickTime, GetFocus, GetKeyState, ReleaseCapture, SetCapture, SetFocus,
    VK_CONTROL, VK_LCONTROL, VK_LSHIFT, VK_MENU, VK_RCONTROL, VK_RSHIFT, VK_SHIFT, KEYEVENTF_KEYUP,
    keybd_event,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, BringWindowToTop, CS_HREDRAW, CS_VREDRAW, CallNextHookEx, CreateWindowExW,
    DefWindowProcW, DestroyWindow, DispatchMessageW, GA_ROOT, GWL_EXSTYLE, GUITHREADINFO, GWLP_USERDATA,
    GetAncestor, GetClassNameW, GetForegroundWindow, GetGUIThreadInfo, GetMessageW, GetParent,
    GetWindowLongPtrW, GetWindowThreadProcessId, HHOOK, HWND_NOTOPMOST, HWND_TOPMOST, IDC_ARROW,
    IDC_CROSS, IDC_HAND, IDC_IBEAM, IDC_SIZEALL, IDC_SIZENESW, IDC_SIZENS, IDC_SIZENWSE, IDC_SIZEWE,
    KBDLLHOOKSTRUCT, LoadCursorW, LockSetForegroundWindow, LSFW_UNLOCK, MSG, PM_NOREMOVE, PeekMessageW,
    PostMessageW, PostThreadMessageW, RegisterClassW, SW_HIDE, SW_SHOW, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SWP_SHOWWINDOW, SetCursor, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos,
    SetWindowsHookExW, ShowWindow, TranslateMessage, UnhookWindowsHookEx, WH_KEYBOARD_LL,
    WM_ERASEBKGND, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_PAINT,
    WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SETCURSOR, WM_SYSKEYDOWN, WM_SYSKEYUP, WNDCLASSW, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::geom::{PxRect, selection_is_usable};
use crate::screenshot::{FrozenScreen, MonitorInput, ScreenGrab};
use crate::shot::ShotMode;

const CLASS_NAME: &[u16] = &[
    b'T' as u16,
    b'i' as u16,
    b'p' as u16,
    b'C' as u16,
    b'a' as u16,
    b'p' as u16,
    b't' as u16,
    b'u' as u16,
    b'r' as u16,
    b'e' as u16,
    0,
];
const SEGOE: &[u16] = &[
    b'S' as u16,
    b'e' as u16,
    b'g' as u16,
    b'o' as u16,
    b'e' as u16,
    b' ' as u16,
    b'U' as u16,
    b'I' as u16,
    0,
];
const WM_TIP_CANCEL: u32 = crate::annotate::MSG_CANCEL;
/// Posted to the hook thread. The low-level hook is installed and removed there,
/// because the callback only runs if that thread is inside GetMessage/PeekMessage.
const WM_HOOK_INSTALL: u32 = 0x8046;
const WM_HOOK_REMOVE: u32 = 0x8047;

struct Slot {
    hwnd: HWND,
    origin_x: i32,
    origin_y: i32,
    width: u32,
    height: u32,
    scale: f64,
    frame_dc: HDC,
    frame_bmp: HBITMAP,
    frame_old: HGDIOBJ,
    frame_bits: usize,
    dim_dc: HDC,
    dim_bmp: HBITMAP,
    dim_old: HGDIOBJ,
    base_dc: HDC,
    base_bmp: HBITMAP,
    base_old: HGDIOBJ,
    back_dc: HDC,
    back_bmp: HBITMAP,
    back_old: HGDIOBJ,
    label_font: HFONT,
    body_font: HFONT,
    hint_font: HFONT,
    key_font: HFONT,
    screen: Option<FrozenScreen>,
    /// 截图 only: windows over this monitor, front to back, local pixels.
    windows: Vec<PxRect>,
    /// What the last paint put on top of the dimmed frame. A mouse move
    /// repaints only what changed, not the whole 4K surface.
    drawn: Drawn,
}

/// What `paint_slot` draws over the dimmed frame for one slot.
#[derive(Clone, Default)]
struct Drawn {
    /// The undimmed selection or hovered window. Its inside does not change
    /// while the cursor moves, so only the ground it gains or loses repaints.
    lit: Option<RECT>,
    /// The outline and size label of `lit`, the crosshair, and the loupe.
    marks: Vec<RECT>,
}

unsafe impl Send for Slot {}

struct Drag {
    slot: usize,
    origin_x: i32,
    origin_y: i32,
    x: i32,
    y: i32,
    moved: bool,
}

struct TextMeta {
    x: i32,
    y: i32,
    size: i32,
    color: u32,
}

struct Edit {
    slot: usize,
    session: crate::annotate::Session,
    down_x: i32,
    down_y: i32,
    last_click: Option<(Instant, i32, i32)>,
    text: isize,
    text_meta: Option<TextMeta>,
    /// The last paint left the toolbar out, because the selection was moving.
    bare: bool,
}

struct State {
    slots: Vec<Slot>,
    mode: ShotMode,
    drag: Option<Drag>,
    cursor_slot: Option<usize>,
    cursor_x: i32,
    cursor_y: i32,
    deliver: Option<Box<dyn Fn(ShotMode, FrozenScreen, PxRect) + Send>>,
    method: &'static str,
    visible: bool,
    ready: bool,
    class_ready: bool,
    edit: Option<Edit>,
    opened: Option<Instant>,
    config_dir: std::path::PathBuf,
    modal: bool,
}

static STATE: Mutex<State> = Mutex::new(State {
    slots: Vec::new(),
    mode: ShotMode::Translate,
    drag: None,
    cursor_slot: None,
    cursor_x: 0,
    cursor_y: 0,
    deliver: None,
    method: "dxgi",
    visible: false,
    ready: false,
    class_ready: false,
    edit: None,
    opened: None,
    config_dir: std::path::PathBuf::new(),
    modal: false,
});

static HOOK: AtomicIsize = AtomicIsize::new(0);
static HOOK_HWND: AtomicIsize = AtomicIsize::new(0);
static HOOK_TID: AtomicU32 = AtomicU32::new(0);
static HOOK_READY: AtomicBool = AtomicBool::new(false);
static EDIT_HWND: AtomicIsize = AtomicIsize::new(0);
static EDITING: AtomicBool = AtomicBool::new(false);
static FOCUS_AT_KEY: AtomicBool = AtomicBool::new(false);
static LAST_SHORTCUT: AtomicU64 = AtomicU64::new(0);
static MOD_CTRL: AtomicBool = AtomicBool::new(false);
static MOD_SHIFT: AtomicBool = AtomicBool::new(false);
static OVERLAYS: [AtomicIsize; 8] = [const { AtomicIsize::new(0) }; 8];
static TEXT_OPEN: AtomicIsize = AtomicIsize::new(0);
static MODAL: AtomicBool = AtomicBool::new(false);
static TOAST: Mutex<Option<Box<dyn Fn(String) + Send>>> = Mutex::new(None);
static NOTE_SINK: Mutex<Option<Box<dyn Fn(crate::notes::NoteOut) + Send>>> = Mutex::new(None);
/// The note whose picture the editor is open on, at its own size. The editor
/// may show it scaled to fit the screen; exports redraw the marks on this.
static NOTE_VIEW: Mutex<Option<NotePicture>> = Mutex::new(None);

struct NotePicture {
    id: String,
    bgra: Vec<u8>,
    width: u32,
    height: u32,
}

/// A note's picture to open the editor on, and a physical point on the
/// monitor to use (the note's centre).
struct NoteShow {
    picture: NotePicture,
    near: Option<(i32, i32)>,
}

fn lock() -> std::sync::MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|err| err.into_inner())
}

pub enum OpenError {
    Unavailable,
    Failed(String),
}

struct MonitorGeom {
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    scale: f64,
    name: String,
}

pub fn precreate<R: Runtime>(app: &AppHandle<R>) -> Result<(), String> {
    let monitors = monitor_list(app)?;
    ensure_slots(&monitors)
}

pub fn open<R: Runtime>(
    app: &AppHandle<R>,
    mode: ShotMode,
    started: Instant,
    menu_hide_ms: u128,
) -> Result<(), OpenError> {
    let monitors = monitor_list(app).map_err(OpenError::Failed)?;
    if ensure_slots(&monitors).is_err() {
        return Err(OpenError::Unavailable);
    }
    let captured = Instant::now();
    let grab = crate::screenshot::capture_fast(&inputs_of(&monitors)).map_err(OpenError::Failed)?;
    let capture_ms = captured.elapsed().as_millis();
    let painted = Instant::now();
    present(app, mode, grab, started, None).map_err(OpenError::Failed)?;
    let paint_ms = painted.elapsed().as_millis();
    let elapsed = started.elapsed().as_millis();
    let method = {
        let state = lock();
        state.method
    };
    crate::shot::capture_log(
        started,
        &format!(
            "capture monitors={} ms={capture_ms} method={method} {}",
            monitors.len(),
            monitors
                .iter()
                .map(|monitor| format!("{}x{}", monitor.width, monitor.height))
                .collect::<Vec<_>>()
                .join(",")
        ),
    );
    crate::shot::capture_log(started, &format!("paint ms={paint_ms}"));
    crate::shot::capture_log(
        started,
        &format!(
            "show hotkey_to_visible_ms={elapsed} capture_ms={capture_ms} menu_hide_ms={menu_hide_ms} paint_ms={paint_ms} method={method} surface=native force=false"
        ),
    );
    Ok(())
}

fn inputs_of(monitors: &[MonitorGeom]) -> Vec<MonitorInput> {
    monitors
        .iter()
        .map(|monitor| MonitorInput {
            x: monitor.x,
            y: monitor.y,
            width: monitor.width,
            height: monitor.height,
            scale: monitor.scale,
            name: monitor.name.clone(),
        })
        .collect()
}

/// A sticky note's picture in the screenshot editor: the screen freezes and
/// dims as for 截图, the picture sits in the middle of the note's monitor as
/// a selection that cannot move, and the editor is open on it straight away.
/// `bgra` is the picture at its own size.
pub fn open_note<R: Runtime>(
    app: &AppHandle<R>,
    id: String,
    bgra: Vec<u8>,
    width: u32,
    height: u32,
    near: Option<(i32, i32)>,
) -> Result<(), String> {
    if width == 0 || height == 0 || bgra.len() < width as usize * height as usize * 4 {
        return Err("便签图片无效".into());
    }
    crate::shot::cancel(app);
    let started = Instant::now();
    let monitors = monitor_list(app)?;
    ensure_slots(&monitors).map_err(|_| "截图编辑需要原生浮层，这一次没能打开".to_string())?;
    let grab = crate::screenshot::capture_fast(&inputs_of(&monitors))?;
    let show = NoteShow { picture: NotePicture { id, bgra, width, height }, near };
    present(app, ShotMode::Annotate, grab, started, Some(show))
}

/// Where a `width` × `height` picture goes on a `screen_w` × `screen_h`
/// monitor: centred above the toolbar's room, shrunk to fit, and a small
/// picture enlarged up to 2× so it reads as a closer look.
fn note_rect(width: u32, height: u32, screen_w: u32, screen_h: u32, scale: f64) -> crate::annotate::PxRect {
    let margin = (32.0 * scale).round();
    // Main bar and colour row under the picture, with their gaps.
    let room = (120.0 * scale).round();
    let (w, h) = (f64::from(width.max(1)), f64::from(height.max(1)));
    let max_w = (f64::from(screen_w) - margin * 2.0).max(16.0);
    let max_h = (f64::from(screen_h) - margin * 2.0 - room).max(16.0);
    let fit = (max_w / w).min(max_h / h);
    let zoom = if fit < 1.0 { fit } else { (fit * 0.6).clamp(1.0, 2.0) };
    let out_w = (w * zoom).round().max(8.0) as i32;
    let out_h = (h * zoom).round().max(8.0) as i32;
    let x = (screen_w as i32 - out_w) / 2;
    let y = ((screen_h as i32 - room as i32 - out_h) / 2).max(margin as i32);
    crate::annotate::PxRect { x, y, w: out_w, h: out_h }
}

/// Copy the picture onto the slot's frozen frame at `rect` and redo its
/// dimmed copy, so the editor shows it and exports read it.
fn stage_picture(slot: &Slot, picture: &NotePicture, rect: crate::annotate::PxRect) {
    if slot.frame_bits == 0 || rect.w <= 0 || rect.h <= 0 {
        return;
    }
    let shown = crate::pixels::resample(&picture.bgra, picture.width, picture.height, rect.w as u32, rect.h as u32);
    let stride = slot.width as usize * 4;
    let row = rect.w as usize * 4;
    let frame = slot.frame_bits as *mut u8;
    for line in 0..rect.h as usize {
        let y = rect.y as usize + line;
        if y >= slot.height as usize || rect.x < 0 || rect.x as u32 + rect.w as u32 > slot.width {
            break;
        }
        let src = &shown[line * row..(line + 1) * row];
        unsafe { std::ptr::copy_nonoverlapping(src.as_ptr(), frame.add(y * stride + rect.x as usize * 4), row) };
    }
    compose_base(slot);
}

/// Hide the overlay. When `flush` is set and it was on screen, wait one DWM
/// frame so the next capture does not include it.
pub fn dismiss(flush: bool) {
    let (was, text) = {
        let mut state = lock();
        let was = state.visible;
        state.visible = false;
        state.drag = None;
        state.deliver = None;
        state.cursor_slot = None;
        state.modal = false;
        let text = state.edit.as_ref().map(|edit| edit.text).unwrap_or(0);
        state.edit = None;
        EDITING.store(false, Ordering::SeqCst);
        EDIT_HWND.store(0, Ordering::SeqCst);
        TEXT_OPEN.store(0, Ordering::SeqCst);
        MODAL.store(false, Ordering::SeqCst);
        for slot in OVERLAYS.iter() {
            slot.store(0, Ordering::SeqCst);
        }
        for slot in &mut state.slots {
            slot.screen = None;
            restore_noactivate(slot.hwnd);
            unsafe { ShowWindow(slot.hwnd, SW_HIDE) };
        }
        (was, text)
    };
    if text != 0 {
        crate::annotate_win::close_text(text as HWND);
    }
    unhook();
    if flush && was {
        unsafe { DwmFlush() };
    }
}

fn monitor_list<R: Runtime>(app: &AppHandle<R>) -> Result<Vec<MonitorGeom>, String> {
    let monitors = app
        .available_monitors()
        .map_err(|err| format!("没有找到显示器：{err}"))?;
    if monitors.is_empty() {
        return Err("没有找到显示器".into());
    }
    Ok(monitors
        .iter()
        .map(|monitor| MonitorGeom {
            x: monitor.position().x,
            y: monitor.position().y,
            width: monitor.size().width,
            height: monitor.size().height,
            scale: crate::geom::sane_scale(monitor.scale_factor()),
            name: monitor.name().cloned().unwrap_or_default(),
        })
        .collect())
}

fn ensure_slots(monitors: &[MonitorGeom]) -> Result<(), String> {
    register_class()?;
    let matches = {
        let state = lock();
        state.slots.len() == monitors.len()
            && state.slots.iter().zip(monitors).all(|(slot, monitor)| {
                slot.origin_x == monitor.x
                    && slot.origin_y == monitor.y
                    && slot.width == monitor.width
                    && slot.height == monitor.height
            })
    };
    if matches {
        let mut state = lock();
        state.ready = !state.slots.is_empty();
        return if state.ready {
            Ok(())
        } else {
            Err("没有找到显示器".into())
        };
    }
    let old = {
        let mut state = lock();
        std::mem::take(&mut state.slots)
    };
    for slot in old {
        destroy_slot(slot);
    }
    let mut created = Vec::with_capacity(monitors.len());
    for monitor in monitors {
        match create_slot(monitor) {
            Ok(slot) => created.push(slot),
            Err(err) => {
                for slot in created {
                    destroy_slot(slot);
                }
                return Err(err);
            }
        }
    }
    let mut state = lock();
    for (index, slot) in created.iter().enumerate() {
        unsafe { SetWindowLongPtrW(slot.hwnd, GWLP_USERDATA, index as isize) };
    }
    state.ready = !created.is_empty();
    state.slots = created;
    if state.ready {
        Ok(())
    } else {
        Err("没有找到显示器".into())
    }
}

fn present<R: Runtime>(
    app: &AppHandle<R>,
    mode: ShotMode,
    grab: ScreenGrab,
    started: Instant,
    note: Option<NoteShow>,
) -> Result<(), String> {
    if grab.screens.len() != lock().slots.len() {
        return Err("截图和显示器对不上".into());
    }
    let mut editor = None;
    let hwnds = {
        let mut state = lock();
        // Listed before the overlay shows, so it is not among them.
        let windows = if mode == ShotMode::Annotate && note.is_none() { crate::winlist::visible() } else { Vec::new() };
        for (slot, screen) in state.slots.iter_mut().zip(grab.screens) {
            copy_frame(slot, &screen.bgra)?;
            compose_base(slot);
            slot.windows = crate::winlist::for_screen(&windows, slot.origin_x, slot.origin_y, slot.width, slot.height, slot.scale);
            slot.screen = Some(screen);
        }
        if let Some((cursor_x, cursor_y)) = crate::screenshot::cursor_physical() {
            let hit = state.slots.iter().enumerate().find_map(|(index, slot)| {
                let right = slot.origin_x.saturating_add(slot.width as i32);
                let bottom = slot.origin_y.saturating_add(slot.height as i32);
                (cursor_x >= slot.origin_x
                    && cursor_y >= slot.origin_y
                    && cursor_x < right
                    && cursor_y < bottom)
                    .then_some((index, cursor_x - slot.origin_x, cursor_y - slot.origin_y))
            });
            if let Some((index, x, y)) = hit {
                state.cursor_slot = Some(index);
                state.cursor_x = x;
                state.cursor_y = y;
            }
        }
        state.mode = mode;
        state.drag = None;
        state.edit = None;
        state.modal = false;
        state.opened = Some(started);
        state.config_dir = app.path().app_config_dir().unwrap_or_default();
        EDITING.store(false, Ordering::SeqCst);
        EDIT_HWND.store(0, Ordering::SeqCst);
        TEXT_OPEN.store(0, Ordering::SeqCst);
        MODAL.store(false, Ordering::SeqCst);
        if mode == ShotMode::Annotate {
            let file = state.config_dir.join("config.json");
            let saved = crate::config::load_from(&file)
                .map(|config| config.annotate_save_dir)
                .unwrap_or_default();
            crate::annotate_win::bind_save_dir(file, saved);
        }
        let app = app.clone();
        let app_toast = app.clone();
        *TOAST.lock().unwrap_or_else(|err| err.into_inner()) = Some(Box::new(move |message| {
            crate::window::show_toast(&app_toast, message, None);
        }));
        let app_note = app.clone();
        *NOTE_SINK.lock().unwrap_or_else(|err| err.into_inner()) = Some(Box::new(move |out| {
            crate::notes::receive(&app_note, out);
        }));
        state.deliver = Some(Box::new(move |mode, screen, rect| {
            let _ = crate::shot::deliver(&app, mode, screen, rect);
        }));
        state.method = grab.method;
        state.visible = true;
        let mut view = NOTE_VIEW.lock().unwrap_or_else(|err| err.into_inner());
        *view = None;
        if let Some(show) = note {
            let index = show
                .near
                .and_then(|(x, y)| {
                    state.slots.iter().position(|slot| {
                        x >= slot.origin_x
                            && y >= slot.origin_y
                            && x < slot.origin_x.saturating_add(slot.width as i32)
                            && y < slot.origin_y.saturating_add(slot.height as i32)
                    })
                })
                .unwrap_or(0);
            if let Some(slot) = state.slots.get(index) {
                let picture = show.picture;
                let rect = note_rect(picture.width, picture.height, slot.width, slot.height, slot.scale);
                stage_picture(slot, &picture, rect);
                let session = crate::annotate::Session::for_note(rect, slot.width as i32, slot.height as i32, slot.scale);
                let hwnd = slot.hwnd;
                state.cursor_slot = Some(index);
                state.edit = Some(Edit {
                    slot: index,
                    session,
                    down_x: 0,
                    down_y: 0,
                    last_click: None,
                    text: 0,
                    text_meta: None,
                    bare: false,
                });
                EDITING.store(true, Ordering::SeqCst);
                EDIT_HWND.store(hwnd as isize, Ordering::SeqCst);
                editor = Some((hwnd, rect));
                *view = Some(picture);
            }
        }
        drop(view);
        state
            .slots
            .iter()
            .map(|slot| {
                (
                    slot.hwnd,
                    slot.origin_x,
                    slot.origin_y,
                    slot.width,
                    slot.height,
                )
            })
            .collect::<Vec<_>>()
    };
    let mut first = None;
    let mut remembered = 0usize;
    for slot in OVERLAYS.iter() {
        slot.store(0, Ordering::SeqCst);
    }
    for (hwnd, x, y, width, height) in hwnds {
        if first.is_none() {
            first = Some(hwnd);
        }
        if let Some(slot) = OVERLAYS.get(remembered) {
            slot.store(hwnd as isize, Ordering::SeqCst);
        }
        remembered += 1;
        restore_noactivate(hwnd);
        unsafe {
            SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                x,
                y,
                width as i32,
                height as i32,
                SWP_SHOWWINDOW | SWP_NOACTIVATE,
            );
            InvalidateRect(hwnd, std::ptr::null(), 0);
            UpdateWindow(hwnd);
        }
    }
    if let Some(hwnd) = first {
        install_hook(hwnd);
    }
    if let Some((hwnd, rect)) = editor {
        sync_modifiers();
        FOCUS_AT_KEY.store(false, Ordering::SeqCst);
        let _foreground = activate_editor(hwnd);
        crate::shot::capture_log(started, &format!("edit enter note {}x{}", rect.w, rect.h));
        unsafe { InvalidateRect(hwnd, std::ptr::null(), 0) };
    }
    Ok(())
}

fn compose_base(slot: &Slot) {
    if slot.base_dc.is_null() || slot.frame_dc.is_null() || slot.dim_dc.is_null() {
        return;
    }
    let width = slot.width as i32;
    let height = slot.height as i32;
    unsafe {
        BitBlt(
            slot.base_dc,
            0,
            0,
            width,
            height,
            slot.frame_dc,
            0,
            0,
            SRCCOPY,
        );
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        AlphaBlend(
            slot.base_dc,
            0,
            0,
            width,
            height,
            slot.dim_dc,
            0,
            0,
            width,
            height,
            blend,
        );
    }
}

fn copy_frame(slot: &Slot, bgra: &[u8]) -> Result<(), String> {
    let bytes = slot.width as usize * slot.height as usize * 4;
    if bgra.len() < bytes || slot.frame_bits == 0 {
        return Err("截图数据无效".into());
    }
    unsafe {
        std::ptr::copy_nonoverlapping(bgra.as_ptr(), slot.frame_bits as *mut u8, bytes);
    }
    Ok(())
}

fn confirm(slot_index: usize, rect: PxRect) {
    if !selection_is_usable(rect) {
        request_dismiss();
        return;
    }
    let taken = {
        let mut state = lock();
        if !state.visible {
            return;
        }
        state.visible = false;
        state.drag = None;
        let mode = state.mode;
        let deliver = state.deliver.take();
        let screen = state
            .slots
            .get_mut(slot_index)
            .and_then(|slot| slot.screen.take());
        for slot in &mut state.slots {
            slot.screen = None;
            unsafe { ShowWindow(slot.hwnd, SW_HIDE) };
        }
        deliver
            .zip(screen)
            .map(|(deliver, screen)| (deliver, mode, screen))
    };
    unhook();
    let Some((deliver, mode, screen)) = taken else {
        return;
    };
    deliver(mode, screen, rect);
}

fn request_dismiss() {
    dismiss(false);
}

fn install_hook(hwnd: HWND) {
    HOOK_HWND.store(hwnd as isize, Ordering::SeqCst);
    sync_modifiers();
    ensure_hook_thread();
    let tid = HOOK_TID.load(Ordering::SeqCst);
    if tid == 0 {
        log_edit(&crate::annotate::hook_installed_line(false, 0, 0));
        return;
    }
    if unsafe { PostThreadMessageW(tid, WM_HOOK_INSTALL, 0, 0) } == 0 {
        let err = unsafe { GetLastError() };
        log_edit(&crate::annotate::hook_installed_line(false, err, tid));
    }
}

fn unhook() {
    HOOK_HWND.store(0, Ordering::SeqCst);
    let tid = HOOK_TID.load(Ordering::SeqCst);
    if tid != 0 {
        unsafe { PostThreadMessageW(tid, WM_HOOK_REMOVE, 0, 0) };
    }
}

fn ensure_hook_thread() {
    static START: Once = Once::new();
    START.call_once(|| {
        let _ = std::thread::Builder::new().name("tip-keyhook".into()).spawn(hook_thread);
    });
    let start = Instant::now();
    while !HOOK_READY.load(Ordering::SeqCst) && start.elapsed() < Duration::from_millis(500) {
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn hook_thread() {
    unsafe {
        let tid = GetCurrentThreadId();
        HOOK_TID.store(tid, Ordering::SeqCst);
        let mut msg: MSG = std::mem::zeroed();
        PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_NOREMOVE);
        HOOK_READY.store(true, Ordering::SeqCst);
        loop {
            let rc = GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0);
            if rc == 0 || rc == -1 {
                break;
            }
            match msg.message {
                WM_HOOK_INSTALL => install_hook_here(),
                WM_HOOK_REMOVE => remove_hook_here(),
                _ => {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        }
        remove_hook_here();
    }
}

fn install_hook_here() {
    unsafe {
        if HOOK.load(Ordering::SeqCst) != 0 {
            log_edit(&crate::annotate::hook_installed_line(true, 0, GetCurrentThreadId()));
            return;
        }
        let module = GetModuleHandleW(std::ptr::null());
        let hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(kb_hook), module, 0);
        let err = GetLastError();
        if hook.is_null() {
            log_edit(&crate::annotate::hook_installed_line(false, err, GetCurrentThreadId()));
            return;
        }
        HOOK.store(hook as isize, Ordering::SeqCst);
        log_edit(&crate::annotate::hook_installed_line(true, 0, GetCurrentThreadId()));
    }
}

fn remove_hook_here() {
    unsafe {
        let hook = HOOK.swap(0, Ordering::SeqCst);
        if hook != 0 {
            UnhookWindowsHookEx(hook as HHOOK);
        }
    }
}

unsafe extern "system" fn kb_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        // No file I/O and no window queries. A slow low-level hook is removed by Windows.
        if code >= 0 {
            let info = &*(lparam as *const KBDLLHOOKSTRUCT);
            let vk = info.vkCode;
            let scan = info.scanCode & 0xFF;
            let up = wparam == WM_KEYUP as usize || wparam == WM_SYSKEYUP as usize;
            let down = wparam == WM_KEYDOWN as usize || wparam == WM_SYSKEYDOWN as usize;
            if is_ctrl_vk(vk) && (down || up) {
                MOD_CTRL.store(down, Ordering::SeqCst);
            }
            if is_shift_vk(vk) && (down || up) {
                MOD_SHIFT.store(down, Ordering::SeqCst);
            }
            let hwnd = key_target();
            if !hwnd.is_null() && !MODAL.load(Ordering::SeqCst) && (down || up) {
                if EDITING.load(Ordering::SeqCst) {
                    let packed = (scan as isize) | ((isize::from(down)) << 8);
                    PostMessageW(hwnd, crate::annotate::MSG_RAW, vk as usize, packed);
                }
                if down {
                    let ctrl = ctrl_held();
                    let shift = shift_held();
                    let typing = text_editing();
                    let editing = EDITING.load(Ordering::SeqCst);
                    let named = crate::annotate::editor_key_name(vk, scan, ctrl, shift).is_some();
                    let cmd = crate::annotate::editor_command(vk, scan, ctrl, shift, false);
                    let cancel = cmd == Some(crate::annotate::EditorCmd::Cancel);
                    let pick = cmd == Some(crate::annotate::EditorCmd::CopyMark);
                    if named && (editing || cancel || pick) {
                        let packed = (scan as isize) | ((ctrl as isize) << 16) | ((shift as isize) << 17);
                        PostMessageW(hwnd, crate::annotate::MSG_KEY, vk as usize, packed | (1 << 18));
                        if crate::annotate::editor_command(vk, scan, ctrl, shift, typing).is_some() {
                            return 1;
                        }
                    }
                }
            }
        }
        CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam)
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_ERASEBKGND => 1,
            WM_PAINT => {
                paint_window(hwnd);
                0
            }
            WM_SETCURSOR => {
                SetCursor(LoadCursorW(std::ptr::null_mut(), cursor_for(hwnd)));
                1
            }
            WM_MOUSEMOVE => {
                let (x, y) = client_point(lparam);
                on_move(hwnd, x, y);
                0
            }
            WM_LBUTTONDOWN => {
                let (x, y) = client_point(lparam);
                SetCapture(hwnd);
                on_down(hwnd, x, y);
                0
            }
            WM_LBUTTONUP => {
                ReleaseCapture();
                let (x, y) = client_point(lparam);
                on_up(hwnd, x, y);
                0
            }
            WM_RBUTTONDOWN | WM_RBUTTONUP => {
                ReleaseCapture();
                if edit_here(hwnd) {
                    if msg == WM_RBUTTONUP {
                        on_edit_right();
                    }
                } else if EDITING.load(Ordering::SeqCst) {
                    if msg == WM_RBUTTONUP {
                        cancel_edit();
                    }
                } else {
                    request_dismiss();
                }
                0
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                let vk = wparam as u32;
                let scan = ((lparam as u32) >> 16) & 0xFF;
                let ctrl = key_state(VK_CONTROL) || key_state(VK_LCONTROL) || key_state(VK_RCONTROL);
                let shift = key_state(VK_SHIFT) || key_state(VK_LSHIFT) || key_state(VK_RSHIFT);
                if !handle_editor_key(hwnd, vk, scan, ctrl, shift, "window") {
                    return DefWindowProcW(hwnd, msg, wparam, lparam);
                }
                0
            }
            crate::annotate::MSG_RAW => {
                let vk = wparam as u32;
                let bits = lparam as u32;
                let scan = bits & 0xFF;
                let down = bits & (1 << 8) != 0;
                if EDITING.load(Ordering::SeqCst) {
                    log_edit(&crate::annotate::raw_key_line(vk, scan, down));
                    if !FOCUS_AT_KEY.swap(true, Ordering::SeqCst) {
                        log_focus_probe(hwnd);
                    }
                }
                0
            }
            crate::annotate::MSG_KEY => {
                let vk = wparam as u32;
                let bits = lparam as u32;
                let scan = bits & 0xFF;
                let ctrl = bits & (1 << 16) != 0;
                let shift = bits & (1 << 17) != 0;
                let via = if bits & (1 << 18) != 0 { "hook" } else { "window" };
                handle_editor_key(hwnd, vk, scan, ctrl, shift, via);
                0
            }
            WM_TIP_CANCEL => {
                if TEXT_OPEN.load(Ordering::SeqCst) != 0 {
                    cancel_text(hwnd);
                } else if EDITING.load(Ordering::SeqCst) {
                    cancel_edit();
                } else {
                    request_dismiss();
                }
                0
            }
            crate::annotate::MSG_UNDO => {
                if !text_editing() {
                    edit_undo(hwnd, true);
                }
                0
            }
            crate::annotate::MSG_REDO => {
                if !text_editing() {
                    edit_undo(hwnd, false);
                }
                0
            }
            crate::annotate::MSG_SAVE => {
                if !text_editing() {
                    run_act(crate::annotate::Act::Save);
                }
                0
            }
            crate::annotate::MSG_COPY => {
                if !text_editing() {
                    run_primary();
                }
                0
            }
            crate::annotate::MSG_DELETE => {
                if !text_editing() {
                    edit_delete(hwnd);
                }
                0
            }
            crate::annotate::MSG_TEXT_COMMIT => {
                commit_text(hwnd);
                0
            }
            crate::annotate::MSG_TEXT_CANCEL => {
                cancel_text(hwnd);
                0
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

fn on_move(hwnd: HWND, x: i32, y: i32) {
    let editing = {
        let mut state = lock();
        if state.modal {
            return;
        }
        if state.edit.is_some() {
            let mut moved = None;
            if let Some(index) = index_of(&state, hwnd) {
                if state.edit.as_ref().map(|edit| edit.slot) == Some(index) {
                    state.cursor_slot = Some(index);
                    state.cursor_x = x;
                    state.cursor_y = y;
                    let scale = state.slots[index].scale;
                    if let Some(edit) = state.edit.as_mut() {
                        let session = &mut edit.session;
                        let (before, hover, idle, drawn) = (session.rect, session.hover, session.idle(), session.gesture_bounds());
                        session.pointer_move(x, y);
                        let same_hover = session.hover == hover;
                        moved = if edit.bare && session.reshaping() {
                            Some(vec![selection_bounds(before, scale), selection_bounds(session.rect, scale)])
                        } else if same_hover && idle && session.idle() {
                            // Nothing on screen follows a free pointer; the cursor shape is WM_SETCURSOR's.
                            Some(Vec::new())
                        } else if let (true, Some(was), Some(now)) = (same_hover, drawn, session.gesture_bounds()) {
                            Some(vec![win_rect(was), win_rect(now)])
                        } else {
                            None
                        };
                    }
                }
            }
            Some(moved)
        } else {
            None
        }
    };
    if let Some(moved) = editing {
        // Only what moved repaints: the selection while it moves or resizes
        // (the toolbar is already gone), or the draft and the annotation
        // being dragged, where they were and where they are.
        match moved {
            Some(rects) if rects.is_empty() => {}
            Some(rects) => {
                invalidate_changes(hwnd, &Drawn::default(), &Drawn { lit: None, marks: rects });
                unsafe { UpdateWindow(hwnd) };
            }
            None => unsafe {
                InvalidateRect(hwnd, std::ptr::null(), 0);
            },
        }
        return;
    }
    let mut previous = None;
    let (old, new);
    {
        let mut state = lock();
        let Some(index) = index_of(&state, hwnd) else {
            return;
        };
        let scale = state.slots[index].scale;
        if let Some(drag) = state.drag.as_mut() {
            if drag.slot == index {
                drag.x = x;
                drag.y = y;
                let travel = ((x - drag.origin_x) as f64).hypot((y - drag.origin_y) as f64);
                if travel >= slop(scale) as f64 {
                    drag.moved = true;
                }
            }
        }
        if state.cursor_slot != Some(index) {
            previous = state
                .cursor_slot
                .and_then(|slot| state.slots.get(slot).map(|slot| slot.hwnd));
        }
        state.cursor_slot = Some(index);
        state.cursor_x = x;
        state.cursor_y = y;
        old = state.slots[index].drawn.clone();
        new = overlay_rects(&state, index);
    }
    invalidate_changes(hwnd, &old, &new);
    if let Some(previous) = previous {
        unsafe { InvalidateRect(previous, std::ptr::null(), 0) };
    }
    // Paint now rather than when the queue drains, so the crosshair keeps up
    // with a fast mouse.
    unsafe { UpdateWindow(hwnd) };
}

fn on_down(hwnd: HWND, x: i32, y: i32) {
    if EDITING.load(Ordering::SeqCst) {
        ensure_editor_focus(hwnd);
    }
    let text_open = {
        let state = lock();
        if state.modal {
            return;
        }
        state.edit.as_ref().is_some_and(|edit| edit.text != 0 && index_of(&state, hwnd) == Some(edit.slot))
    };
    if text_open {
        commit_text(hwnd);
    }
    {
        let mut state = lock();
        if state.modal {
            return;
        }
        if let Some(index) = index_of(&state, hwnd) {
            if state.edit.as_ref().map(|edit| edit.slot) == Some(index) {
                if let Some(edit) = state.edit.as_mut() {
                    edit.down_x = x;
                    edit.down_y = y;
                    edit.session.pointer_down(x, y);
                }
                state.cursor_slot = Some(index);
                state.cursor_x = x;
                state.cursor_y = y;
                drop(state);
                unsafe { InvalidateRect(hwnd, std::ptr::null(), 0) };
                return;
            }
        }
        if state.edit.is_some() {
            return;
        }
    }
    let mut state = lock();
    let Some(index) = index_of(&state, hwnd) else {
        return;
    };
    state.drag = Some(Drag {
        slot: index,
        origin_x: x,
        origin_y: y,
        x,
        y,
        moved: false,
    });
    state.cursor_slot = Some(index);
    state.cursor_x = x;
    state.cursor_y = y;
}

fn on_up(hwnd: HWND, x: i32, y: i32) {
    if lock().edit.is_some() {
        if TEXT_OPEN.load(Ordering::SeqCst) <= 0 {
            ensure_editor_focus(hwnd);
        }
        on_edit_up(hwnd, x, y);
        return;
    }
    let _ = (x, y);
    let decision = {
        let state = lock();
        let Some(index) = index_of(&state, hwnd) else {
            return;
        };
        let Some(drag) = state.drag.as_ref() else {
            return;
        };
        if drag.slot == index && !drag.moved && state.mode == ShotMode::Record {
            // A click records the whole monitor.
            let slot = &state.slots[index];
            Some(PxRect { x: 0, y: 0, width: slot.width, height: slot.height })
        } else if drag.slot == index && !drag.moved && state.mode == ShotMode::Annotate {
            // A click takes the highlighted window.
            let slot = &state.slots[index];
            Some(crate::winlist::hit(&slot.windows, slot.width, slot.height, drag.origin_x, drag.origin_y))
        } else if drag.slot != index || !drag.moved {
            None
        } else {
            let slot = &state.slots[index];
            let (x, y, width, height) = normalized(
                drag.origin_x,
                drag.origin_y,
                drag.x,
                drag.y,
                slot.width as i32,
                slot.height as i32,
            );
            let min = slop(slot.scale);
            if width >= min && height >= min {
                Some(PxRect {
                    x: x as u32,
                    y: y as u32,
                    width: width as u32,
                    height: height as u32,
                })
            } else {
                None
            }
        }
    };
    {
        let mut state = lock();
        if decision.is_none() {
            state.drag = None;
        }
    }
    if let Some(rect) = decision {
        let index = {
            let state = lock();
            index_of(&state, hwnd)
        };
        if let Some(index) = index {
            let annotate = lock().mode == ShotMode::Annotate;
            if annotate {
                enter_edit(hwnd, index, rect);
            } else {
                confirm(index, rect);
            }
        }
    } else {
        unsafe { InvalidateRect(hwnd, std::ptr::null(), 0) };
    }
}

fn index_of(state: &State, hwnd: HWND) -> Option<usize> {
    let index = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) };
    if index < 0 {
        return None;
    }
    let index = index as usize;
    state.slots.get(index).filter(|slot| slot.hwnd == hwnd)?;
    Some(index)
}

fn paint_window(hwnd: HWND) {
    let mut paint: PAINTSTRUCT = unsafe { std::mem::zeroed() };
    // Read the invalid region before BeginPaint clears it, then clip the back
    // buffer to it: a crosshair move should cost the size of the crosshair.
    let invalid = unsafe { CreateRectRgn(0, 0, 0, 0) };
    if !invalid.is_null() {
        unsafe { GetUpdateRgn(hwnd, invalid, 0) };
    }
    let dc = unsafe { BeginPaint(hwnd, &mut paint) };
    if !dc.is_null() {
        let mut state = lock();
        if let Some(index) = index_of(&state, hwnd) {
            let back = state.slots[index].back_dc;
            if !back.is_null() && !invalid.is_null() {
                unsafe { SelectClipRgn(back, invalid) };
            }
            paint_slot(&state, index, dc);
            if !back.is_null() {
                unsafe { SelectClipRgn(back, std::ptr::null_mut()) };
            }
            state.slots[index].drawn = overlay_rects(&state, index);
            if let Some(edit) = state.edit.as_mut().filter(|edit| edit.slot == index) {
                edit.bare = edit.session.reshaping();
            }
        }
        drop(state);
    }
    unsafe { EndPaint(hwnd, &paint) };
    if !invalid.is_null() {
        unsafe { DeleteObject(invalid as HGDIOBJ) };
    }
}

/// Everything `paint_slot` draws over the dimmed frame for this slot, as
/// rectangles. Keep in step with it: a pixel that changes between two paints
/// must lie inside the old or the new marks, or where the lit areas differ,
/// or it is never repainted.
fn overlay_rects(state: &State, index: usize) -> Drawn {
    let mut drawn = Drawn::default();
    if state.edit.is_some() {
        return drawn;
    }
    let out = &mut drawn.marks;
    let slot = &state.slots[index];
    let (width, height) = (slot.width as i32, slot.height as i32);
    let clip = |left: i32, top: i32, right: i32, bottom: i32| RECT {
        left: left.max(0),
        top: top.max(0),
        right: right.min(width),
        bottom: bottom.min(height),
    };
    let selection = state.drag.as_ref().and_then(|drag| {
        if drag.slot != index || !drag.moved {
            return None;
        }
        let (x, y, w, h) = normalized(drag.origin_x, drag.origin_y, drag.x, drag.y, width, height);
        (w > 1 && h > 1).then_some((x, y, w, h))
    });
    let hover = (selection.is_none()
        && state.mode == ShotMode::Annotate
        && state.cursor_slot == Some(index)
        && state.drag.as_ref().is_none_or(|drag| !drag.moved))
    .then(|| {
        let rect = crate::winlist::hit(&slot.windows, slot.width, slot.height, state.cursor_x, state.cursor_y);
        (rect.x as i32, rect.y as i32, rect.width as i32, rect.height as i32)
    });
    if let Some((x, y, w, h)) = selection.or(hover) {
        drawn.lit = Some(clip(x, y, x + w, y + h));
        let pad = px(slot.scale, 4);
        out.push(clip(x - pad, y - pad, x + w + pad, y + pad));
        out.push(clip(x - pad, y + h - pad, x + w + pad, y + h + pad));
        out.push(clip(x - pad, y - pad, x + pad, y + h + pad));
        out.push(clip(x + w - pad, y - pad, x + w + pad, y + h + pad));
        // The size label sits just above the rectangle, or just below it.
        let reach = px(slot.scale, 320);
        let band = px(slot.scale, 56);
        out.push(clip(x - reach, y - band - pad, x + reach, y));
        out.push(clip(x - reach, y + h, x + reach, y + h + band + pad));
    }
    if state.cursor_slot == Some(index) {
        let (x, y) = (state.cursor_x, state.cursor_y);
        out.push(clip(0, y - 1, width, y + 2));
        out.push(clip(x - 1, 0, x + 2, height));
        let (left, top, w, h) = loupe_geometry(slot, x, y);
        out.push(clip(left - 2, top - 2, left + w + 2, top + h + 2));
    }
    drawn
}

fn win_rect(rect: crate::annotate::PxRect) -> RECT {
    RECT { left: rect.x, top: rect.y, right: rect.right(), bottom: rect.bottom() }
}

/// The editor's selection with what `annotate_win::draw_selection` puts round
/// it: the border, the handles, and the size chip above.
fn selection_bounds(rect: crate::annotate::PxRect, scale: f64) -> RECT {
    let reach = px(scale, 10);
    let chip_top = (rect.y - px(scale, 22).max(18)).max(4) - reach;
    RECT {
        left: rect.x - reach,
        top: chip_top.min(rect.y - reach),
        right: (rect.right() + reach).max(rect.x + px(scale, 180)),
        bottom: rect.bottom() + reach,
    }
}

/// Repaints what differs between two `overlay_rects`: both sets of marks, and
/// the lit areas where only one of them covers.
fn invalidate_changes(hwnd: HWND, old: &Drawn, new: &Drawn) {
    let region = |rect: Option<&RECT>| unsafe {
        match rect.filter(|rect| rect.right > rect.left && rect.bottom > rect.top) {
            Some(rect) => CreateRectRgn(rect.left, rect.top, rect.right, rect.bottom),
            None => CreateRectRgn(0, 0, 0, 0),
        }
    };
    unsafe {
        let all = region(None);
        let (was, now) = (region(old.lit.as_ref()), region(new.lit.as_ref()));
        if all.is_null() || was.is_null() || now.is_null() {
            for rgn in [all, was, now].into_iter().filter(|rgn| !rgn.is_null()) {
                DeleteObject(rgn as HGDIOBJ);
            }
            InvalidateRect(hwnd, std::ptr::null(), 0);
            return;
        }
        CombineRgn(was, was, now, RGN_XOR);
        CombineRgn(all, all, was, RGN_OR);
        for rect in old.marks.iter().chain(&new.marks) {
            let part = region(Some(rect));
            if !part.is_null() {
                CombineRgn(all, all, part, RGN_OR);
                DeleteObject(part as HGDIOBJ);
            }
        }
        InvalidateRgn(hwnd, all, 0);
        for rgn in [all, was, now] {
            DeleteObject(rgn as HGDIOBJ);
        }
    }
}

fn paint_slot(state: &State, index: usize, target: HDC) {
    let slot = &state.slots[index];
    let width = slot.width as i32;
    let height = slot.height as i32;
    if slot.back_dc.is_null() || slot.base_dc.is_null() || slot.frame_dc.is_null() {
        return;
    }
    if let Some(edit) = state.edit.as_ref() {
        if edit.slot == index {
            let rect = edit.session.rect;
            unsafe {
                BitBlt(slot.back_dc, 0, 0, width, height, slot.base_dc, 0, 0, SRCCOPY);
                if rect.w > 1 && rect.h > 1 {
                    BitBlt(
                        slot.back_dc,
                        rect.x,
                        rect.y,
                        rect.w,
                        rect.h,
                        slot.frame_dc,
                        rect.x,
                        rect.y,
                        SRCCOPY,
                    );
                }
            }
            crate::annotate_win::paint(
                slot.back_dc,
                slot.frame_dc,
                slot.frame_bits,
                slot.width,
                slot.height,
                &edit.session,
                slot.label_font,
                slot.hint_font,
            );
            unsafe { BitBlt(target, 0, 0, width, height, slot.back_dc, 0, 0, SRCCOPY) };
            return;
        }
        unsafe {
            BitBlt(slot.back_dc, 0, 0, width, height, slot.base_dc, 0, 0, SRCCOPY);
            BitBlt(target, 0, 0, width, height, slot.back_dc, 0, 0, SRCCOPY);
        }
        return;
    }
    unsafe {
        BitBlt(
            slot.back_dc,
            0,
            0,
            width,
            height,
            slot.base_dc,
            0,
            0,
            SRCCOPY,
        );
    }
    let selection = state.drag.as_ref().and_then(|drag| {
        if drag.slot != index || !drag.moved {
            return None;
        }
        let (x, y, w, h) = normalized(drag.origin_x, drag.origin_y, drag.x, drag.y, width, height);
        (w > 1 && h > 1).then_some((x, y, w, h))
    });
    // 截图 highlights the window under the cursor until a drag starts.
    let hover = (selection.is_none()
        && state.mode == ShotMode::Annotate
        && state.cursor_slot == Some(index)
        && state.drag.as_ref().is_none_or(|drag| !drag.moved))
    .then(|| {
        let rect = crate::winlist::hit(&slot.windows, slot.width, slot.height, state.cursor_x, state.cursor_y);
        (rect.x as i32, rect.y as i32, rect.width as i32, rect.height as i32)
    });
    if let Some((x, y, w, h)) = selection.or(hover) {
        unsafe {
            BitBlt(slot.back_dc, x, y, w, h, slot.frame_dc, x, y, SRCCOPY);
        }
        let border = (1.5 * slot.scale).round().max(1.0) as i32;
        stroke_rect(slot.back_dc, x, y, w, h, border, palette::cref(palette::CAPTURE));
        draw_size(slot, x, y, w, h);
    }
    if state.cursor_slot == Some(index) {
        draw_cross(slot, state.cursor_x, state.cursor_y);
        draw_loupe(slot, state.cursor_x, state.cursor_y);
    }
    draw_hint(slot, state.mode);
    unsafe { BitBlt(target, 0, 0, width, height, slot.back_dc, 0, 0, SRCCOPY) };
}

fn draw_size(slot: &Slot, x: i32, y: i32, w: i32, h: i32) {
    let text = wide(&format!("{w} × {h}"));
    let pad_x = px(slot.scale, 8);
    let pad_y = px(slot.scale, 2);
    let mut bounds = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    unsafe {
        SelectObject(slot.back_dc, slot.label_font as HGDIOBJ);
        DrawTextW(
            slot.back_dc,
            text.as_ptr(),
            -1,
            &mut bounds,
            DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX,
        );
    }
    let box_w = (bounds.right - bounds.left) + pad_x * 2;
    let box_h = (bounds.bottom - bounds.top) + pad_y * 2;
    let gap = px(slot.scale, 6);
    let mut box_x = x;
    let mut box_y = y - box_h - gap;
    if box_y < px(slot.scale, 8) {
        box_y = y + h + gap;
    }
    if box_x + box_w > slot.width as i32 - 8 {
        box_x = slot.width as i32 - box_w - 8;
    }
    if box_x < 8 {
        box_x = 8;
    }
    crate::annotate_win::panel_round(slot.back_dc, box_x, box_y, box_w, box_h, px(slot.scale, 6), 245);
    bounds.left = box_x;
    bounds.top = box_y;
    bounds.right = box_x + box_w;
    bounds.bottom = box_y + box_h;
    unsafe {
        SetBkMode(slot.back_dc, TRANSPARENT as i32);
        SetTextColor(slot.back_dc, palette::cref(palette::current().ink));
        DrawTextW(
            slot.back_dc,
            text.as_ptr(),
            -1,
            &mut bounds,
            DT_CENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
    }
}

fn draw_cross(slot: &Slot, x: i32, y: i32) {
    let pen = unsafe { CreatePen(PS_SOLID, 1, palette::cref(palette::CAPTURE)) };
    if pen.is_null() {
        return;
    }
    unsafe {
        let old = SelectObject(slot.back_dc, pen as HGDIOBJ);
        MoveToEx(slot.back_dc, 0, y, std::ptr::null_mut());
        LineTo(slot.back_dc, slot.width as i32, y);
        MoveToEx(slot.back_dc, x, 0, std::ptr::null_mut());
        LineTo(slot.back_dc, x, slot.height as i32);
        SelectObject(slot.back_dc, old);
        DeleteObject(pen as HGDIOBJ);
    }
}

/// Screen pixels across the loupe: odd, so the one under the cursor is the middle cell.
const LOUPE_CELLS: i32 = 23;

/// The loupe's inset, cell size, zoomed square, and the height of the card
/// under the square, in device pixels.
fn loupe_metrics(scale: f64) -> (i32, i32, i32, i32) {
    let cell = px(scale, 6).max(3);
    let info = px(scale, 6) + px(scale, 20) * 2 + px(scale, 11) + px(scale, 22);
    (px(scale, 6), cell, cell * LOUPE_CELLS, info)
}

/// Left, top, width, height of the loupe for a cursor at (`x`, `y`).
fn loupe_geometry(slot: &Slot, x: i32, y: i32) -> (i32, i32, i32, i32) {
    let (pad, _, canvas, info) = loupe_metrics(slot.scale);
    let loupe_w = canvas + pad * 2;
    let loupe_h = pad + canvas + info + pad;
    let gap = px(slot.scale, 28);
    let margin = px(slot.scale, 8);
    let mut left = x + gap;
    let mut top = y + gap;
    if left + loupe_w > slot.width as i32 - margin {
        left = x - loupe_w - gap;
    }
    if top + loupe_h > slot.height as i32 - margin {
        top = y - loupe_h - gap;
    }
    if left < margin {
        left = margin;
    }
    if top < margin {
        top = margin;
    }
    (left, top, loupe_w, loupe_h)
}

fn draw_loupe(slot: &Slot, x: i32, y: i32) {
    use crate::annotate_win::{color_swatch, keycaps, keycaps_width, text_width, ui_text};
    let (dc, scale) = (slot.back_dc, slot.scale);
    let (pad, cell, canvas, _) = loupe_metrics(scale);
    let (left, top, loupe_w, loupe_h) = loupe_geometry(slot, x, y);
    crate::annotate_win::panel_round(dc, left, top, loupe_w, loupe_h, px(scale, 12), 245);
    let (zx, zy) = (left + pad, top + pad);
    // Cells past the screen edge keep the panel colour, so the middle cell
    // is always the pixel under the cursor.
    let half = LOUPE_CELLS / 2;
    let (sx, sy) = (x - half, y - half);
    let (x0, y0) = (sx.max(0), sy.max(0));
    let (x1, y1) = ((sx + LOUPE_CELLS).min(slot.width as i32), (sy + LOUPE_CELLS).min(slot.height as i32));
    if x1 > x0 && y1 > y0 {
        unsafe {
            SetStretchBltMode(dc, COLORONCOLOR);
            StretchBlt(
                dc,
                zx + (x0 - sx) * cell,
                zy + (y0 - sy) * cell,
                (x1 - x0) * cell,
                (y1 - y0) * cell,
                slot.frame_dc,
                x0,
                y0,
                x1 - x0,
                y1 - y0,
                SRCCOPY,
            );
        }
    }
    // The crosshair again, in the capture orange, broken by a box round the middle cell.
    let line = px(scale, 1);
    let orange = palette::cref(palette::CAPTURE);
    let (mx, my) = (zx + half * cell, zy + half * cell);
    let (lx, ly) = (mx + (cell - line) / 2, my + (cell - line) / 2);
    fill(dc, zx, ly, mx - line, ly + line, orange);
    fill(dc, mx + cell + line, ly, zx + canvas, ly + line, orange);
    fill(dc, lx, zy, lx + line, my - line, orange);
    fill(dc, lx, my + cell + line, lx + line, zy + canvas, orange);
    fill(dc, mx - line, my - line, mx + cell + line, my, orange);
    fill(dc, mx - line, my + cell, mx + cell + line, my + cell + line, orange);
    fill(dc, mx - line, my, mx, my + cell, orange);
    fill(dc, mx + cell, my, mx + cell + line, my + cell, orange);

    let p = palette::current();
    let (ink, muted) = (palette::cref(p.ink), palette::cref(p.muted));
    let (inner_l, inner_r) = (zx + px(scale, 4), zx + canvas - px(scale, 4));
    let row_h = px(scale, 20);
    let row = |top: i32| RECT { left: inner_l, top, right: inner_r, bottom: top + row_h };
    let mut y_at = zy + canvas + px(scale, 6);
    let (pr, pg, pb) = sample(slot, x, y);
    let coords = format!("{}, {}", slot.origin_x + x, slot.origin_y + y);
    ui_text(dc, "坐标", row(y_at), slot.body_font, muted, DT_LEFT);
    ui_text(dc, &coords, row(y_at), slot.key_font, ink, DT_RIGHT);
    y_at += row_h;
    let hex = hex_color(pr, pg, pb);
    ui_text(dc, "色值", row(y_at), slot.body_font, muted, DT_LEFT);
    ui_text(dc, &hex, row(y_at), slot.key_font, ink, DT_RIGHT);
    let swatch = px(scale, 12);
    let hex_w = text_width(dc, &hex, slot.key_font);
    color_swatch(
        dc,
        inner_r - hex_w - px(scale, 6) - swatch,
        y_at + (row_h - swatch) / 2,
        swatch,
        swatch,
        px(scale, 3),
        (pr, pg, pb),
    );
    y_at += row_h + px(scale, 5);
    fill(dc, inner_l, y_at, inner_r, y_at + 1, palette::cref(p.sep));
    y_at += px(scale, 6);
    let combo = "Ctrl+C";
    let hint = "复制颜色值";
    let gap = px(scale, 6);
    let total = keycaps_width(dc, combo, slot.key_font, scale) + gap + text_width(dc, hint, slot.body_font);
    let start = inner_l + ((inner_r - inner_l) - total).max(0) / 2;
    let hint_h = px(scale, 22);
    keycaps(dc, combo, start, y_at + hint_h / 2, slot.key_font, scale);
    let text_l = start + keycaps_width(dc, combo, slot.key_font, scale) + gap;
    ui_text(dc, hint, RECT { left: text_l, top: y_at, right: inner_r + 1, bottom: y_at + hint_h }, slot.body_font, muted, DT_LEFT);
}

fn hex_color(r: u8, g: u8, b: u8) -> String {
    format!("#{r:02X}{g:02X}{b:02X}")
}

/// Ctrl+C while aiming: the pixel under the crosshair, as hex, to the clipboard.
fn copy_color() {
    let hex = {
        let state = lock();
        let Some(slot) = state.cursor_slot.and_then(|index| state.slots.get(index)) else {
            return;
        };
        let (r, g, b) = sample(slot, state.cursor_x, state.cursor_y);
        hex_color(r, g, b)
    };
    if let Err(err) = crate::clipboard::write_text(&hex) {
        notify(err);
        return;
    }
    dismiss(false);
    notify(format!("已复制颜色值 {hex}"));
}

fn fill(dc: HDC, left: i32, top: i32, right: i32, bottom: i32, color: COLORREF) {
    if right <= left || bottom <= top {
        return;
    }
    unsafe {
        let brush = CreateSolidBrush(color);
        if brush.is_null() {
            return;
        }
        FillRect(dc, &RECT { left, top, right, bottom }, brush);
        DeleteObject(brush as HGDIOBJ);
    }
}

fn draw_hint(slot: &Slot, mode: ShotMode) {
    let lead = match mode {
        ShotMode::Annotate => "单击选中窗口，或拖出区域，松开后可标注。",
        ShotMode::Record => "拖出录制区域，或单击录制整个屏幕。",
        _ => "拖出区域，松开即确认。",
    };
    crate::annotate_win::hint_line(
        slot.back_dc,
        (lead, "Esc", "或右键退出"),
        slot.width as i32,
        slot.height as i32,
        slot.hint_font,
        slot.key_font,
        slot.scale,
    );
}

fn sample(slot: &Slot, x: i32, y: i32) -> (u8, u8, u8) {
    if slot.frame_bits == 0 || x < 0 || y < 0 || x >= slot.width as i32 || y >= slot.height as i32 {
        return (0, 0, 0);
    }
    let offset = (y as usize * slot.width as usize + x as usize) * 4;
    unsafe {
        let p = (slot.frame_bits as *const u8).add(offset);
        (*p.add(2), *p.add(1), *p)
    }
}

fn stroke_rect(dc: HDC, x: i32, y: i32, w: i32, h: i32, thickness: i32, color: COLORREF) {
    let pen = unsafe { CreatePen(PS_SOLID, thickness, color) };
    if pen.is_null() {
        return;
    }
    unsafe {
        let old_pen = SelectObject(dc, pen as HGDIOBJ);
        let old_brush = SelectObject(dc, GetStockObject(NULL_BRUSH));
        Rectangle(dc, x, y, x + w, y + h);
        SelectObject(dc, old_brush);
        SelectObject(dc, old_pen);
        DeleteObject(pen as HGDIOBJ);
    }
}

fn register_class() -> Result<(), String> {
    if lock().class_ready {
        return Ok(());
    }
    unsafe {
        let module = GetModuleHandleW(std::ptr::null());
        let mut class: WNDCLASSW = std::mem::zeroed();
        class.style = CS_HREDRAW | CS_VREDRAW;
        class.lpfnWndProc = Some(wndproc);
        class.hInstance = module;
        class.hCursor = LoadCursorW(std::ptr::null_mut(), IDC_CROSS);
        class.lpszClassName = CLASS_NAME.as_ptr();
        if RegisterClassW(&class) == 0 {
            return Err("无法创建截图浮层".into());
        }
    }
    lock().class_ready = true;
    Ok(())
}

fn create_slot(monitor: &MonitorGeom) -> Result<Slot, String> {
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            CLASS_NAME.as_ptr(),
            CLASS_NAME.as_ptr(),
            WS_POPUP,
            monitor.x,
            monitor.y,
            monitor.width as i32,
            monitor.height as i32,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            GetModuleHandleW(std::ptr::null()),
            std::ptr::null(),
        )
    };
    if hwnd.is_null() {
        return Err("无法创建截图浮层".into());
    }
    unsafe {
        let disabled: i32 = 1;
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_TRANSITIONS_FORCEDISABLED as u32,
            &disabled as *const i32 as *const _,
            4,
        );
    }
    let (frame_dc, frame_bmp, frame_old, frame_bits) = match dib(monitor.width, monitor.height) {
        Ok(dib) => dib,
        Err(err) => {
            unsafe { DestroyWindow(hwnd) };
            return Err(err);
        }
    };
    let (dim_dc, dim_bmp, dim_old, dim_bits) = match dib(monitor.width, monitor.height) {
        Ok(dib) => dib,
        Err(err) => {
            destroy_bitmap(frame_dc, frame_bmp, frame_old);
            unsafe { DestroyWindow(hwnd) };
            return Err(err);
        }
    };
    fill_dim(dim_bits, monitor.width, monitor.height);
    let (base_dc, base_bmp, base_old) = match backbuffer(hwnd, monitor.width, monitor.height) {
        Ok(back) => back,
        Err(err) => {
            destroy_bitmap(frame_dc, frame_bmp, frame_old);
            destroy_bitmap(dim_dc, dim_bmp, dim_old);
            unsafe { DestroyWindow(hwnd) };
            return Err(err);
        }
    };
    let (back_dc, back_bmp, back_old) = match backbuffer(hwnd, monitor.width, monitor.height) {
        Ok(back) => back,
        Err(err) => {
            destroy_bitmap(frame_dc, frame_bmp, frame_old);
            destroy_bitmap(dim_dc, dim_bmp, dim_old);
            destroy_bitmap(base_dc, base_bmp, base_old);
            unsafe { DestroyWindow(hwnd) };
            return Err(err);
        }
    };
    Ok(Slot {
        hwnd,
        origin_x: monitor.x,
        origin_y: monitor.y,
        width: monitor.width,
        height: monitor.height,
        scale: monitor.scale,
        frame_dc,
        frame_bmp,
        frame_old,
        frame_bits,
        dim_dc,
        dim_bmp,
        dim_old,
        base_dc,
        base_bmp,
        base_old,
        back_dc,
        back_bmp,
        back_old,
        label_font: font(monitor.scale, 12.0, 600),
        body_font: font(monitor.scale, 11.0, FW_NORMAL as i32),
        hint_font: font(monitor.scale, 13.0, FW_NORMAL as i32),
        key_font: crate::annotate_win::mono_font(11.0, monitor.scale),
        screen: None,
        windows: Vec::new(),
        drawn: Drawn::default(),
    })
}

fn destroy_slot(slot: Slot) {
    destroy_bitmap(slot.frame_dc, slot.frame_bmp, slot.frame_old);
    destroy_bitmap(slot.dim_dc, slot.dim_bmp, slot.dim_old);
    destroy_bitmap(slot.base_dc, slot.base_bmp, slot.base_old);
    destroy_bitmap(slot.back_dc, slot.back_bmp, slot.back_old);
    unsafe {
        if !slot.label_font.is_null() {
            DeleteObject(slot.label_font as HGDIOBJ);
        }
        if !slot.body_font.is_null() {
            DeleteObject(slot.body_font as HGDIOBJ);
        }
        if !slot.hint_font.is_null() {
            DeleteObject(slot.hint_font as HGDIOBJ);
        }
        if !slot.key_font.is_null() {
            DeleteObject(slot.key_font as HGDIOBJ);
        }
        DestroyWindow(slot.hwnd);
    }
}

fn destroy_bitmap(dc: HDC, bitmap: HBITMAP, previous: HGDIOBJ) {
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

fn dib(width: u32, height: u32) -> Result<(HDC, HBITMAP, HGDIOBJ, usize), String> {
    let screen = unsafe { GetDC(std::ptr::null_mut()) };
    if screen.is_null() {
        return Err("无法创建截图浮层".into());
    }
    let memory = unsafe { CreateCompatibleDC(screen) };
    unsafe { ReleaseDC(std::ptr::null_mut(), screen) };
    if memory.is_null() {
        return Err("无法创建截图浮层".into());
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
            memory,
            &info,
            DIB_RGB_COLORS,
            &mut bits,
            std::ptr::null_mut(),
            0,
        )
    };
    if bitmap.is_null() || bits.is_null() {
        unsafe { DeleteDC(memory) };
        return Err("无法创建截图浮层".into());
    }
    let previous = unsafe { SelectObject(memory, bitmap as HGDIOBJ) };
    Ok((memory, bitmap, previous, bits as usize))
}

fn fill_dim(bits: usize, width: u32, height: u32) {
    if bits == 0 {
        return;
    }
    let count = width as usize * height as usize;
    let pattern = 97u32 << 24;
    unsafe {
        let pixels = bits as *mut u32;
        for index in 0..count {
            *pixels.add(index) = pattern;
        }
    }
}

fn backbuffer(hwnd: HWND, width: u32, height: u32) -> Result<(HDC, HBITMAP, HGDIOBJ), String> {
    let window = unsafe { GetDC(hwnd) };
    if window.is_null() {
        return Err("无法创建截图浮层".into());
    }
    let memory = unsafe { CreateCompatibleDC(window) };
    let bitmap = unsafe { CreateCompatibleBitmap(window, width as i32, height as i32) };
    unsafe { ReleaseDC(hwnd, window) };
    if memory.is_null() || bitmap.is_null() {
        unsafe {
            if !bitmap.is_null() {
                DeleteObject(bitmap as HGDIOBJ);
            }
            if !memory.is_null() {
                DeleteDC(memory);
            }
        }
        return Err("无法创建截图浮层".into());
    }
    let previous = unsafe { SelectObject(memory, bitmap as HGDIOBJ) };
    Ok((memory, bitmap, previous))
}

fn font(scale: f64, css: f64, weight: i32) -> HFONT {
    let height = -((css * scale).round().max(1.0) as i32);
    unsafe {
        CreateFontW(
            height,
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            0,
            0,
            CLEARTYPE_QUALITY as u32,
            0,
            SEGOE.as_ptr(),
        )
    }
}

fn client_point(lparam: LPARAM) -> (i32, i32) {
    let packed = lparam as u32;
    let x = (packed & 0xffff) as u16 as i16 as i32;
    let y = (packed >> 16) as u16 as i16 as i32;
    (x, y)
}

fn normalized(x0: i32, y0: i32, x1: i32, y1: i32, width: i32, height: i32) -> (i32, i32, i32, i32) {
    let mut left = x0.min(x1);
    let mut top = y0.min(y1);
    let mut right = x0.max(x1);
    let mut bottom = y0.max(y1);
    left = left.clamp(0, width);
    top = top.clamp(0, height);
    right = right.clamp(0, width);
    bottom = bottom.clamp(0, height);
    (left, top, (right - left).max(0), (bottom - top).max(0))
}

fn slop(scale: f64) -> i32 {
    (4.0 * scale).round().max(4.0) as i32
}

fn px(scale: f64, css: impl Into<f64>) -> i32 {
    (css.into() * scale).round().max(1.0) as i32
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

use crate::annotate::{Act, Handle, Hit, Release};

fn restore_noactivate(hwnd: HWND) {
    unsafe {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex | (WS_EX_NOACTIVATE as isize));
    }
}

fn activate_editor(hwnd: HWND) -> bool {
    unsafe {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex & !(WS_EX_NOACTIVATE as isize));
        // ASFW_ANY. The hotkey's foreground right has usually expired by the time
        // the selection is released, so attach to the current foreground thread.
        AllowSetForegroundWindow(0xFFFF_FFFF);
        let _ = LockSetForegroundWindow(LSFW_UNLOCK);
        let fg = GetForegroundWindow();
        let current = GetCurrentThreadId();
        let fg_thread = if fg.is_null() {
            0
        } else {
            GetWindowThreadProcessId(fg, std::ptr::null_mut())
        };
        let attached = fg_thread != 0 && fg_thread != current && AttachThreadInput(current, fg_thread, 1) != 0;
        SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW);
        ShowWindow(hwnd, SW_SHOW);
        BringWindowToTop(hwnd);
        SetForegroundWindow(hwnd);
        SetFocus(hwnd);
        if GetForegroundWindow() != hwnd {
            // Releasing Alt is what satisfies the foreground lock after a hotkey.
            keybd_event(VK_MENU as u8, 0x38, KEYEVENTF_KEYUP, 0);
            SetForegroundWindow(hwnd);
            SetFocus(hwnd);
        }
        if attached {
            AttachThreadInput(current, fg_thread, 0);
        }
        GetForegroundWindow() == hwnd
    }
}

fn ensure_editor_focus(hwnd: HWND) {
    let child = TEXT_OPEN.load(Ordering::SeqCst);
    if child > 0 {
        let child = child as HWND;
        unsafe {
            if GetFocus() != child {
                SetFocus(child);
            }
        }
        return;
    }
    unsafe {
        if GetForegroundWindow() != hwnd || GetFocus() != hwnd {
            activate_editor(hwnd);
        }
    }
}

fn edit_here(hwnd: HWND) -> bool {
    let state = lock();
    let Some(edit) = state.edit.as_ref() else {
        return false;
    };
    index_of(&state, hwnd) == Some(edit.slot)
}

fn cursor_for(hwnd: HWND) -> windows_sys::core::PCWSTR {
    let state = lock();
    let Some(index) = index_of(&state, hwnd) else {
        return IDC_CROSS;
    };
    let Some(edit) = state.edit.as_ref() else {
        return IDC_CROSS;
    };
    if edit.slot != index {
        return IDC_ARROW;
    }
    if edit.session.over_toolbar(state.cursor_x, state.cursor_y) {
        return IDC_ARROW;
    }
    let hit = edit.session.hit(state.cursor_x, state.cursor_y);
    match hit {
        Hit::Button(_) => IDC_ARROW,
        Hit::ShapeEnd(_) => IDC_HAND,
        Hit::Handle(Handle::Nw | Handle::Se) | Hit::ShapeHandle(Handle::Nw | Handle::Se) => IDC_SIZENWSE,
        Hit::Handle(Handle::Ne | Handle::Sw) | Hit::ShapeHandle(Handle::Ne | Handle::Sw) => IDC_SIZENESW,
        Hit::Handle(Handle::N | Handle::S) | Hit::ShapeHandle(Handle::N | Handle::S) => IDC_SIZENS,
        Hit::Handle(Handle::E | Handle::W) | Hit::ShapeHandle(Handle::E | Handle::W) => IDC_SIZEWE,
        Hit::Shape(_) => IDC_SIZEALL,
        Hit::Inside if TEXT_OPEN.load(Ordering::SeqCst) != 0 || edit.session.tool == Some(crate::annotate::Tool::Text) => {
            IDC_IBEAM
        }
        Hit::Inside if edit.session.tool.is_some_and(|tool| tool.draws()) => IDC_CROSS,
        Hit::Inside if edit.session.fixed() => IDC_ARROW,
        Hit::Inside => IDC_SIZEALL,
        _ => IDC_ARROW,
    }
}

fn enter_edit(hwnd: HWND, index: usize, rect: PxRect) {
    let started = {
        let mut state = lock();
        let Some(slot) = state.slots.get(index) else {
            return;
        };
        let session = crate::annotate::Session::new(
            crate::annotate::PxRect {
                x: rect.x as i32,
                y: rect.y as i32,
                w: rect.width as i32,
                h: rect.height as i32,
            },
            slot.width as i32,
            slot.height as i32,
            slot.scale,
        );
        state.drag = None;
        state.edit = Some(Edit {
            slot: index,
            session,
            down_x: 0,
            down_y: 0,
            last_click: None,
            text: 0,
            text_meta: None,
            bare: false,
        });
        EDITING.store(true, Ordering::SeqCst);
        EDIT_HWND.store(hwnd as isize, Ordering::SeqCst);
        state.opened.unwrap_or_else(Instant::now)
    };
    sync_modifiers();
    FOCUS_AT_KEY.store(false, Ordering::SeqCst);
    let _foreground = activate_editor(hwnd);
    crate::shot::capture_log(started, &format!("edit enter {}x{}", rect.width, rect.height));
    log_focus_probe(hwnd);
    unsafe { InvalidateRect(hwnd, std::ptr::null(), 0) };
}

enum EditOp {
    None,
    Act(Act),
    Text { x: i32, y: i32, size: i32, color: u32 },
    Pick,
}

fn on_edit_up(hwnd: HWND, x: i32, y: i32) {
    let op = {
        let mut state = lock();
        if state.modal {
            return;
        }
        let Some(index) = index_of(&state, hwnd) else {
            return;
        };
        let Some(edit) = state.edit.as_mut() else {
            return;
        };
        if edit.slot != index || edit.text != 0 {
            return;
        }
        let (down_x, down_y) = (edit.down_x, edit.down_y);
        let release = edit.session.pointer_up(x, y);
        match release {
            Release::Fired(act) => EditOp::Act(act),
            Release::Idle => {
                let travel = ((x - down_x) as f64).hypot((y - down_y) as f64);
                if travel > 6.0 {
                    edit.last_click = None;
                    EditOp::None
                } else if let Some(Release::PlaceText { x, y, size, color }) = edit.session.text_anchor(x, y) {
                    edit.last_click = None;
                    EditOp::Text { x, y, size, color }
                } else {
                    let limit = unsafe { GetDoubleClickTime() } as u128;
                    let previous = edit.last_click.take();
                    let dbl = previous.is_some_and(|(when, lx, ly)| {
                        when.elapsed().as_millis() <= limit && (x - lx).abs() <= 8 && (y - ly).abs() <= 8
                    });
                    let inside = matches!(
                        edit.session.hit(x, y),
                        Hit::Inside | Hit::Handle(_) | Hit::Shape(_)
                    );
                    if dbl && inside {
                        EditOp::Act(edit.session.primary_act())
                    } else {
                        edit.last_click = Some((Instant::now(), x, y));
                        EditOp::None
                    }
                }
            }
            Release::PickColor => EditOp::Pick,
            Release::Undo | Release::Redo | Release::PlaceText { .. } => EditOp::None,
        }
    };
    match op {
        EditOp::Act(act) => run_act(act),
        EditOp::Text { x, y, size, color } => open_editor_text(hwnd, x, y, size, color),
        EditOp::Pick => pick_custom_color(hwnd),
        EditOp::None => {
            unsafe { InvalidateRect(hwnd, std::ptr::null(), 0) };
        }
    }
}

fn pick_custom_color(hwnd: HWND) {
    let initial = {
        let state = lock();
        state
            .edit
            .as_ref()
            .map(|edit| edit.session.custom_color())
            .unwrap_or(crate::annotate::DEFAULT_CUSTOM)
    };
    {
        let mut state = lock();
        state.modal = true;
        MODAL.store(true, Ordering::SeqCst);
    }
    drop_topmost(hwnd);
    let chosen = crate::annotate_win::choose_color(hwnd, initial);
    {
        let mut state = lock();
        state.modal = false;
        MODAL.store(false, Ordering::SeqCst);
        if state.edit.is_none() {
            return;
        }
        if let Some(rgb) = chosen {
            if let Some(edit) = state.edit.as_mut() {
                edit.session.apply_custom(rgb);
            }
        }
    }
    raise_topmost(hwnd);
    unsafe { InvalidateRect(hwnd, std::ptr::null(), 0) };
}

fn text_editing() -> bool {
    TEXT_OPEN.load(Ordering::SeqCst) != 0
}

fn key_target() -> HWND {
    let edit = EDIT_HWND.load(Ordering::SeqCst);
    if edit != 0 {
        edit as HWND
    } else {
        HOOK_HWND.load(Ordering::SeqCst) as HWND
    }
}

fn sync_modifiers() {
    MOD_CTRL.store(
        async_down(VK_CONTROL) || async_down(VK_LCONTROL) || async_down(VK_RCONTROL),
        Ordering::SeqCst,
    );
    MOD_SHIFT.store(
        async_down(VK_SHIFT) || async_down(VK_LSHIFT) || async_down(VK_RSHIFT),
        Ordering::SeqCst,
    );
}

fn async_down(vk: u16) -> bool {
    unsafe { (GetAsyncKeyState(vk as i32) as u16) & 0x8000 != 0 }
}

fn key_state(vk: u16) -> bool {
    unsafe { GetKeyState(vk as i32) < 0 }
}

fn ctrl_held() -> bool {
    MOD_CTRL.load(Ordering::SeqCst) || async_down(VK_CONTROL) || async_down(VK_LCONTROL) || async_down(VK_RCONTROL)
}

fn shift_held() -> bool {
    MOD_SHIFT.load(Ordering::SeqCst) || async_down(VK_SHIFT) || async_down(VK_LSHIFT) || async_down(VK_RSHIFT)
}

fn is_ctrl_vk(vk: u32) -> bool {
    vk == u32::from(VK_CONTROL) || vk == u32::from(VK_LCONTROL) || vk == u32::from(VK_RCONTROL)
}

fn is_shift_vk(vk: u32) -> bool {
    vk == u32::from(VK_SHIFT) || vk == u32::from(VK_LSHIFT) || vk == u32::from(VK_RSHIFT)
}

fn handle_editor_key(hwnd: HWND, vk: u32, scan: u32, ctrl: bool, shift: bool, via: &str) -> bool {
    use crate::annotate::{editor_command, editor_key_name, EditorCmd};
    let typing = text_editing();
    let editing = EDITING.load(Ordering::SeqCst);
    let Some(name) = editor_key_name(vk, scan, ctrl, shift) else {
        return false;
    };
    let cmd = editor_command(vk, scan, ctrl, shift, typing);
    if !editing && !typing && !matches!(cmd, Some(EditorCmd::Cancel | EditorCmd::CopyMark)) {
        return false;
    }
    let fresh = match cmd {
        Some(_) => claim_shortcut(vk, scan),
        None => true,
    };
    let handled = cmd.is_some() && fresh;
    let dup = if cmd.is_some() && !fresh { " dup=1" } else { "" };
    log_edit(&format!(
        "edit key={name} via={via} focus={} handled={}{dup}",
        focus_kind(),
        u8::from(handled)
    ));
    if !fresh {
        return cmd.is_some();
    }
    match cmd {
        Some(EditorCmd::Undo) => edit_undo(hwnd, true),
        Some(EditorCmd::Redo) => edit_undo(hwnd, false),
        Some(EditorCmd::Delete) => edit_delete(hwnd),
        Some(EditorCmd::Copy) => run_primary(),
        Some(EditorCmd::CopyMark) if editing => copy_mark_or_image(),
        Some(EditorCmd::CopyMark) => copy_color(),
        Some(EditorCmd::Paste) => edit_paste(hwnd),
        Some(EditorCmd::Duplicate) => edit_duplicate(hwnd),
        Some(EditorCmd::Save) => run_act(Act::Save),
        Some(EditorCmd::Cancel) => {
            if editing {
                cancel_edit();
            } else {
                request_dismiss();
            }
        }
        Some(EditorCmd::EndText) => cancel_text(hwnd),
        None => {}
    }
    cmd.is_some()
}

/// Webview `keydown`, forwarded by `editor_key_debug`. Logged only while a capture is open.
pub fn note_webview_key(key: &str, code: &str, ctrl: bool, shift: bool, alt: bool, repeat: bool) {
    let open = lock().visible || EDITING.load(Ordering::SeqCst);
    if !open {
        return;
    }
    let mut line = crate::annotate::web_key_line(key, code, ctrl, shift, alt);
    if repeat {
        line.push_str(" repeat=1");
    }
    log_edit(&line);
    let Some((vk, scan)) = web_vk(code) else {
        return;
    };
    let hwnd = key_target();
    handle_editor_key(hwnd, vk, scan, ctrl, shift, "web");
}

fn web_vk(code: &str) -> Option<(u32, u32)> {
    Some(match code {
        "Escape" => (0x1B, 0x01),
        "Backspace" => (0x08, 0x0E),
        "Delete" => (0x2E, 0x53),
        "Enter" | "NumpadEnter" => (0x0D, 0x1C),
        "KeyZ" => (0x5A, 0x2C),
        "KeyY" => (0x59, 0x15),
        "KeyS" => (0x53, 0x1F),
        "KeyC" => (0x43, 0x2E),
        "KeyV" => (0x56, 0x2F),
        "KeyD" => (0x44, 0x20),
        _ => return None,
    })
}

fn claim_shortcut(vk: u32, scan: u32) -> bool {
    let tick = unsafe { GetTickCount() };
    let token = (vk << 8) | (scan & 0xFF);
    let packed = ((token as u64) << 32) | u64::from(tick);
    let prev = LAST_SHORTCUT.swap(packed, Ordering::SeqCst);
    !crate::annotate::shortcut_is_repeat((prev >> 32) as u32, prev as u32, token, tick)
}

fn copy_mark_or_image() {
    let copied = {
        let mut state = lock();
        state.edit.as_mut().is_some_and(|edit| edit.session.copy_selected())
    };
    if copied {
        return;
    }
    run_act(Act::Copy);
}

fn edit_paste(hwnd: HWND) {
    {
        let mut state = lock();
        if let Some(edit) = state.edit.as_mut() {
            edit.session.paste_clipboard();
        }
    }
    invalidate_editor(hwnd);
}

fn edit_duplicate(hwnd: HWND) {
    {
        let mut state = lock();
        if let Some(edit) = state.edit.as_mut() {
            edit.session.duplicate_selected();
        }
    }
    invalidate_editor(hwnd);
}

fn log_edit(message: &str) {
    let started = lock().opened.unwrap_or_else(Instant::now);
    crate::shot::capture_log(started, message);
}

fn log_focus_probe(ours: HWND) {
    unsafe {
        let fore = GetForegroundWindow();
        let focus = GetFocus();
        let fg = !ours.is_null() && fore == ours;
        log_edit(&crate::annotate::focus_probe_line(
            fg,
            hwnd_bits(fore),
            &class_name(fore),
            hwnd_bits(focus),
            &class_name(focus),
            hwnd_bits(ours),
            &class_name(ours),
        ));
    }
}

fn hwnd_bits(hwnd: HWND) -> u64 {
    hwnd as usize as u64
}

fn class_name(hwnd: HWND) -> String {
    if hwnd.is_null() {
        return "-".to_string();
    }
    let mut buf = [0u16; 64];
    let n = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    if n <= 0 {
        return "-".to_string();
    }
    String::from_utf16_lossy(&buf[..n as usize])
}

fn focus_kind() -> &'static str {
    unsafe {
        let mut info: GUITHREADINFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
        let hwnd = if GetGUIThreadInfo(0, &mut info) != 0 {
            if !info.hwndFocus.is_null() {
                info.hwndFocus
            } else if !info.hwndActive.is_null() {
                info.hwndActive
            } else {
                GetForegroundWindow()
            }
        } else {
            let focus = GetFocus();
            if focus.is_null() { GetForegroundWindow() } else { focus }
        };
        classify_focus(hwnd)
    }
}

fn classify_focus(hwnd: HWND) -> &'static str {
    if hwnd.is_null() {
        return "none";
    }
    if overlay_hwnd(hwnd) {
        return "native";
    }
    let mut current = hwnd;
    for _ in 0..12 {
        let parent = unsafe { GetParent(current) };
        if parent.is_null() || parent == current {
            break;
        }
        if overlay_hwnd(parent) {
            return "native";
        }
        current = parent;
    }
    let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
    if overlay_hwnd(root) {
        return "native";
    }
    let mut pid = 0u32;
    let window = if root.is_null() { hwnd } else { root };
    unsafe { GetWindowThreadProcessId(window, &mut pid) };
    if pid != 0 && pid == unsafe { GetCurrentProcessId() } {
        "webview"
    } else {
        "none"
    }
}

fn overlay_hwnd(hwnd: HWND) -> bool {
    if hwnd.is_null() {
        return false;
    }
    let value = hwnd as isize;
    value == EDIT_HWND.load(Ordering::SeqCst)
        || value == HOOK_HWND.load(Ordering::SeqCst)
        || OVERLAYS.iter().any(|slot| slot.load(Ordering::SeqCst) == value)
}

/// A right click anywhere, on the selection or the toolbar too, leaves the
/// editor and drops the capture.
fn on_edit_right() {
    if lock().modal {
        return;
    }
    cancel_edit();
}

fn edit_undo(hwnd: HWND, undo: bool) {
    {
        let mut state = lock();
        if let Some(edit) = state.edit.as_mut() {
            if undo {
                edit.session.undo();
            } else {
                edit.session.redo();
            }
        }
    }
    invalidate_editor(hwnd);
}

fn edit_delete(hwnd: HWND) {
    {
        let mut state = lock();
        if let Some(edit) = state.edit.as_mut() {
            edit.session.delete_selected();
        }
    }
    invalidate_editor(hwnd);
}

fn invalidate_editor(fallback: HWND) {
    let editor = {
        let state = lock();
        state.edit.as_ref().and_then(|edit| state.slots.get(edit.slot).map(|slot| slot.hwnd)).unwrap_or(fallback)
    };
    unsafe {
        if !editor.is_null() {
            InvalidateRect(editor, std::ptr::null(), 0);
        }
        if !fallback.is_null() && fallback != editor {
            InvalidateRect(fallback, std::ptr::null(), 0);
        }
    }
}

fn open_editor_text(hwnd: HWND, x: i32, y: i32, size: i32, color: u32) {
    TEXT_OPEN.store(-1, Ordering::SeqCst);
    let child = crate::annotate_win::open_text(hwnd, x, y, (size * 8).max(160), size + 18, size);
    if child.is_null() {
        TEXT_OPEN.store(0, Ordering::SeqCst);
        return;
    }
    {
        let mut state = lock();
        if let Some(edit) = state.edit.as_mut() {
            edit.text = child as isize;
            edit.text_meta = Some(TextMeta { x, y, size, color });
        }
    }
    TEXT_OPEN.store(child as isize, Ordering::SeqCst);
    unsafe { InvalidateRect(hwnd, std::ptr::null(), 0) };
}

fn commit_text(hwnd: HWND) {
    let (child, meta) = {
        let mut state = lock();
        let Some(edit) = state.edit.as_mut() else {
            return;
        };
        let child = edit.text;
        edit.text = 0;
        (child, edit.text_meta.take())
    };
    TEXT_OPEN.store(0, Ordering::SeqCst);
    if child == 0 {
        return;
    }
    let text = crate::annotate_win::read_text(child as HWND);
    crate::annotate_win::close_text(child as HWND);
    if let Some(meta) = meta {
        let mut state = lock();
        if let Some(edit) = state.edit.as_mut() {
            edit.session.add_text(meta.x, meta.y, text, meta.size, meta.color);
        }
    }
    unsafe {
        SetFocus(hwnd);
        InvalidateRect(hwnd, std::ptr::null(), 0);
    }
}

fn cancel_text(hwnd: HWND) {
    let child = {
        let mut state = lock();
        let Some(edit) = state.edit.as_mut() else {
            return;
        };
        let child = edit.text;
        edit.text = 0;
        edit.text_meta = None;
        child
    };
    TEXT_OPEN.store(0, Ordering::SeqCst);
    if child != 0 {
        crate::annotate_win::close_text(child as HWND);
    }
    unsafe {
        SetFocus(hwnd);
        InvalidateRect(hwnd, std::ptr::null(), 0);
    }
}

fn cancel_edit() {
    let (started, anno) = {
        let state = lock();
        (
            state.opened.unwrap_or_else(Instant::now),
            state.edit.as_ref().map(|edit| edit.session.shapes.len()).unwrap_or(0),
        )
    };
    crate::shot::capture_log(started, &format!("edit action=cancel anno={anno}"));
    dismiss(false);
}

fn run_act(act: Act) {
    match act {
        Act::Cancel => cancel_edit(),
        Act::Copy => export_copy(),
        Act::Save => export_save(),
        Act::Pin => export_pin(),
        Act::Long => export_long(),
        Act::Ocr => export_handoff(ShotMode::Copy, "ocr"),
        Act::Translate => export_inplace(),
        Act::Note => export_note(),
        Act::Apply => export_apply(),
    }
}

/// Enter and a double click: 完成并复制, or 保存到便签 on a note's picture.
fn run_primary() {
    let act = lock().edit.as_ref().map(|edit| edit.session.primary_act()).unwrap_or(Act::Copy);
    run_act(act);
}

struct ShotPixels {
    bgra: Vec<u8>,
    width: u32,
    height: u32,
    origin_x: i32,
    origin_y: i32,
    scale: f64,
    name: String,
    rect: crate::annotate::PxRect,
    shapes: Vec<crate::annotate::Shape>,
    hwnd: isize,
    started: Instant,
    /// The editor is on a note's picture ([`NOTE_VIEW`]).
    fixed: bool,
}

fn snapshot() -> Option<ShotPixels> {
    let state = lock();
    let edit = state.edit.as_ref()?;
    let slot = state.slots.get(edit.slot)?;
    let bytes = slot.width as usize * slot.height as usize * 4;
    if slot.frame_bits == 0 || bytes == 0 {
        return None;
    }
    let mut bgra = vec![0u8; bytes];
    unsafe {
        std::ptr::copy_nonoverlapping(slot.frame_bits as *const u8, bgra.as_mut_ptr(), bytes);
    }
    Some(ShotPixels {
        bgra,
        width: slot.width,
        height: slot.height,
        origin_x: slot.origin_x,
        origin_y: slot.origin_y,
        scale: slot.scale,
        name: slot.screen.as_ref().map(|screen| screen.name.clone()).unwrap_or_default(),
        rect: edit.session.rect,
        shapes: edit.session.shapes.clone(),
        hwnd: slot.hwnd as isize,
        started: state.opened.unwrap_or_else(Instant::now),
        fixed: edit.session.fixed(),
    })
}

/// The finished picture, BGRA, and its size: the selection with its marks,
/// or on a note's picture the marks redrawn over the picture at its own size.
fn final_image(pixels: &ShotPixels) -> Result<(Vec<u8>, u32, u32), String> {
    if pixels.fixed {
        let view = NOTE_VIEW.lock().unwrap_or_else(|err| err.into_inner());
        if let Some(picture) = view.as_ref() {
            let full = crate::annotate::PxRect { x: 0, y: 0, w: picture.width as i32, h: picture.height as i32 };
            let shapes: Vec<_> = pixels.shapes.iter().map(|shape| crate::annotate::rescale(shape, pixels.rect, full)).collect();
            let bgra = crate::annotate_win::composed_crop(&picture.bgra, picture.width, picture.height, full, &shapes)?;
            return Ok((bgra, picture.width, picture.height));
        }
    }
    let bgra = crate::annotate_win::composed_crop(&pixels.bgra, pixels.width, pixels.height, pixels.rect, &pixels.shapes)?;
    Ok((bgra, pixels.rect.w.max(0) as u32, pixels.rect.h.max(0) as u32))
}

fn send_note(out: crate::notes::NoteOut) -> bool {
    match NOTE_SINK.lock().unwrap_or_else(|err| err.into_inner()).as_ref() {
        Some(sink) => {
            sink(out);
            true
        }
        None => false,
    }
}

fn geom_rect(rect: crate::annotate::PxRect) -> PxRect {
    PxRect {
        x: rect.x.max(0) as u32,
        y: rect.y.max(0) as u32,
        width: rect.w.max(0) as u32,
        height: rect.h.max(0) as u32,
    }
}

fn log_action(pixels: &ShotPixels, action: &str) {
    crate::shot::capture_log(
        pixels.started,
        &format!(
            "edit action={action} size={}x{} anno={}",
            pixels.rect.w.max(0),
            pixels.rect.h.max(0),
            pixels.shapes.len()
        ),
    );
}

fn notify(message: impl Into<String>) {
    let message = message.into();
    eprintln!("[tip] 截图: {message}");
    if let Some(toast) = TOAST.lock().unwrap_or_else(|err| err.into_inner()).as_ref() {
        toast(message);
    }
}

fn drop_topmost(hwnd: HWND) {
    unsafe {
        SetWindowPos(hwnd, HWND_NOTOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
    }
}

fn raise_topmost(hwnd: HWND) {
    unsafe {
        SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
    }
}

fn export_copy() {
    let Some(pixels) = snapshot() else {
        return;
    };
    match final_image(&pixels) {
        Ok((cropped, w, h)) => {
            if let Err(err) = crate::annotate_win::copy_image(&cropped, w, h) {
                notify(err);
                return;
            }
            log_action(&pixels, "copy");
            dismiss(false);
        }
        Err(err) => notify(err),
    }
}

fn export_save() {
    let Some(pixels) = snapshot() else {
        return;
    };
    {
        let mut state = lock();
        state.modal = true;
        MODAL.store(true, Ordering::SeqCst);
    }
    let hwnd = pixels.hwnd as HWND;
    drop_topmost(hwnd);
    let dir = crate::annotate_win::current_save_dir();
    let _ = std::fs::create_dir_all(&dir);
    let chosen = crate::annotate_win::choose_save(
        hwnd,
        &dir.to_string_lossy(),
        &crate::annotate_win::stamp_name(),
    );
    {
        let mut state = lock();
        state.modal = false;
        MODAL.store(false, Ordering::SeqCst);
        if state.edit.is_none() {
            return;
        }
    }
    let Some(path) = chosen else {
        raise_topmost(hwnd);
        unsafe { InvalidateRect(hwnd, std::ptr::null(), 0) };
        return;
    };
    let (cropped, w, h) = match final_image(&pixels) {
        Ok(image) => image,
        Err(err) => {
            notify(err);
            raise_topmost(hwnd);
            return;
        }
    };
    if let Err(err) = crate::annotate_win::save_png(&path, &cropped, w, h) {
        notify(err);
        raise_topmost(hwnd);
        return;
    }
    if let Some(parent) = path.parent() {
        crate::annotate_win::remember_dir(parent);
    }
    log_action(&pixels, "save");
    dismiss(false);
}

fn export_pin() {
    let Some(pixels) = snapshot() else {
        return;
    };
    let (cropped, w, h) = match final_image(&pixels) {
        Ok(image) => image,
        Err(err) => {
            notify(err);
            return;
        }
    };
    let x = pixels.origin_x + pixels.rect.x;
    let y = pixels.origin_y + pixels.rect.y;
    if let Err(err) = crate::annotate_win::pin(&cropped, w, h, x, y, pixels.scale) {
        notify(err);
        return;
    }
    log_action(&pixels, "pin");
    dismiss(false);
}

/// 便利贴: the selection with its marks becomes a picture note in its place.
fn export_note() {
    let Some(pixels) = snapshot() else {
        return;
    };
    let png = match final_image(&pixels).and_then(|(bgra, w, h)| crate::annotate_win::to_png(&bgra, w, h).map(|png| (png, w, h))) {
        Ok(done) => done,
        Err(err) => {
            notify(err);
            return;
        }
    };
    let (png, width, height) = png;
    let out = crate::notes::NoteOut::New {
        png,
        width,
        height,
        x: pixels.origin_x + pixels.rect.x,
        y: pixels.origin_y + pixels.rect.y,
        scale: pixels.scale,
    };
    if !send_note(out) {
        notify("没能生成便利贴");
        return;
    }
    log_action(&pixels, "note");
    dismiss(false);
}

/// 保存到便签: the edited picture replaces the note's own.
fn export_apply() {
    let Some(pixels) = snapshot() else {
        return;
    };
    let Some(id) = NOTE_VIEW.lock().unwrap_or_else(|err| err.into_inner()).as_ref().map(|picture| picture.id.clone()) else {
        return;
    };
    let png = match final_image(&pixels).and_then(|(bgra, w, h)| crate::annotate_win::to_png(&bgra, w, h)) {
        Ok(png) => png,
        Err(err) => {
            notify(err);
            return;
        }
    };
    if !send_note(crate::notes::NoteOut::Replace { id, png }) {
        notify("没能保存到便签");
        return;
    }
    log_action(&pixels, "apply");
    dismiss(false);
}

/// 长截图 leaves the frozen frame: the overlay hides, and the selection is
/// re-captured live while the user scrolls the window underneath.
fn export_long() {
    let Some(pixels) = snapshot() else {
        return;
    };
    let x = pixels.origin_x + pixels.rect.x;
    let y = pixels.origin_y + pixels.rect.y;
    let w = pixels.rect.w.max(0) as u32;
    let h = pixels.rect.h.max(0) as u32;
    log_action(&pixels, "long");
    dismiss(true);
    if let Err(err) = crate::longshot::start(x, y, w, h, pixels.scale) {
        notify(err);
    }
}

pub(crate) fn toast(message: impl Into<String>) {
    notify(message);
}

/// 原位翻译 uses the frozen pixels with no annotations, so OCR sees the original
/// text. The selection rectangle is unchanged, and the overlay is placed on
/// that same screen rectangle.
fn export_inplace() {
    let Some(pixels) = snapshot() else {
        return;
    };
    let log_w = pixels.rect.w.max(0);
    let log_h = pixels.rect.h.max(0);
    let anno = pixels.shapes.len();
    let started = pixels.started;
    let rect = geom_rect(pixels.rect);
    let screen = FrozenScreen {
        name: pixels.name,
        origin_x: pixels.origin_x,
        origin_y: pixels.origin_y,
        width: pixels.width,
        height: pixels.height,
        scale: pixels.scale,
        bgra: pixels.bgra,
    };
    let deliver = lock().deliver.take();
    crate::shot::capture_log(
        started,
        &format!("edit action=translate mode=inplace size={log_w}x{log_h} anno={anno}"),
    );
    dismiss(false);
    if let Some(deliver) = deliver {
        deliver(ShotMode::InPlace, screen, rect);
    }
}

fn export_handoff(mode: ShotMode, action: &str) {
    let Some(pixels) = snapshot() else {
        return;
    };
    let burned = match crate::annotate_win::burn_full(&pixels.bgra, pixels.width, pixels.height, &pixels.shapes, pixels.rect) {
        Ok(burned) => burned,
        Err(err) => {
            notify(err);
            return;
        }
    };
    let screen = FrozenScreen {
        name: pixels.name.clone(),
        origin_x: pixels.origin_x,
        origin_y: pixels.origin_y,
        width: pixels.width,
        height: pixels.height,
        scale: pixels.scale,
        bgra: burned,
    };
    let rect = geom_rect(pixels.rect);
    let deliver = lock().deliver.take();
    log_action(&pixels, action);
    dismiss(false);
    if let Some(deliver) = deliver {
        deliver(mode, screen, rect);
    }
}

#[cfg(test)]
mod render_tests {
    use super::*;
    use crate::annotate_win::{destroy, dib, mono_font, to_png};

    /// The crosshair and loupe in both themes over a test pattern, to check
    /// by eye: `TIP_SHOTS=… cargo test --lib native_overlay::render_tests -- --ignored`.
    #[test]
    #[ignore]
    fn loupe_to_png() {
        for (light, theme) in [(false, "dark"), (true, "light")] {
            palette::set_light(light);
            loupe_png(theme);
        }
        palette::set_light(false);
    }

    fn loupe_png(theme: &str) {
        let (scale, w, h) = (1.75, 720u32, 640u32);
        let (frame_dc, frame_bmp, frame_old, frame_bits) = dib(w, h).expect("dib");
        let pixels = frame_bits as *mut u8;
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                let check = if (x / 6 + y / 6) % 2 == 0 { 0x30 } else { 0xe0 };
                unsafe {
                    *pixels.add(i) = (x * 255 / w) as u8;
                    *pixels.add(i + 1) = check;
                    *pixels.add(i + 2) = (y * 255 / h) as u8;
                    *pixels.add(i + 3) = 255;
                }
            }
        }
        let (back_dc, back_bmp, back_old, back_bits) = dib(w, h).expect("dib");
        unsafe { BitBlt(back_dc, 0, 0, w as i32, h as i32, frame_dc, 0, 0, SRCCOPY) };
        let null = std::ptr::null_mut();
        let slot = Slot {
            hwnd: null,
            origin_x: 1200,
            origin_y: 340,
            width: w,
            height: h,
            scale,
            frame_dc,
            frame_bmp,
            frame_old,
            frame_bits,
            dim_dc: null,
            dim_bmp: null,
            dim_old: null,
            base_dc: null,
            base_bmp: null,
            base_old: null,
            back_dc,
            back_bmp,
            back_old,
            label_font: font(scale, 12.0, 600),
            body_font: font(scale, 11.0, FW_NORMAL as i32),
            hint_font: null,
            key_font: mono_font(11.0, scale),
            screen: None,
            windows: Vec::new(),
            drawn: Drawn::default(),
        };
        let (x, y) = (150, 120);
        draw_cross(&slot, x, y);
        draw_loupe(&slot, x, y);
        let bytes = w as usize * h as usize * 4;
        let mut bgra = vec![0u8; bytes];
        unsafe { std::ptr::copy_nonoverlapping(back_bits as *const u8, bgra.as_mut_ptr(), bytes) };
        unsafe {
            DeleteObject(slot.label_font as HGDIOBJ);
            DeleteObject(slot.body_font as HGDIOBJ);
            DeleteObject(slot.key_font as HGDIOBJ);
        }
        destroy(back_dc, back_bmp, back_old);
        destroy(frame_dc, frame_bmp, frame_old);
        let dir = std::env::var("TIP_SHOTS").map(std::path::PathBuf::from).unwrap_or_else(|_| std::env::temp_dir());
        std::fs::create_dir_all(&dir).expect("out dir");
        std::fs::write(dir.join(format!("native-{theme}-loupe.png")), to_png(&bgra, w, h).expect("png")).expect("write");
    }
}