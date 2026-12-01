#![cfg_attr(not(windows), allow(dead_code))]

//! Windows glass tray menu.
//!
//! The window is created hidden at startup: borderless, transparent, topmost,
//! off the taskbar, and not resizable. A click shows it at the cursor. Closing
//! hides it. DWM show/hide transitions are forced off. Windows 11 gets Mica
//! and older builds get classic DWM blur, same as the rest of Tip. A rounded
//! window region clips that blur to about 12 CSS pixels. If the page is not
//! ready or the window cannot be shown, the caller opens the native menu.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, Runtime, WebviewWindow, WindowEvent};
#[cfg(windows)]
use tauri::{WebviewUrl, WebviewWindowBuilder};

#[cfg(windows)]
use crate::geom::place_popup;
use crate::geom::{WorkArea, sane_scale};

pub const LABEL: &str = "traymenu";
/// Keep in sync with `.tray-menu` in `src/styles.css`:
/// padding 6×2 + row 34×13 + divider 9×3.
pub const MENU_LOGICAL_WIDTH: f64 = 268.0;
pub const MENU_LOGICAL_HEIGHT: f64 = 481.0;
const CORNER_CSS: f64 = 12.0;

static READY: AtomicBool = AtomicBool::new(false);
static HOOKED: AtomicBool = AtomicBool::new(false);
static OPEN: AtomicBool = AtomicBool::new(false);
static GENERATION: AtomicU64 = AtomicU64::new(0);
static ARMED: AtomicU64 = AtomicU64::new(0);
/// Ignore item clicks until this monotonic millisecond. The press that opens
/// the menu would otherwise release on the first row.
static CHOOSE_AFTER: AtomicU64 = AtomicU64::new(0);
static CLOCK: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();

fn millis() -> u64 {
    CLOCK.get_or_init(Instant::now).elapsed().as_millis() as u64
}

fn note_opened() {
    CHOOSE_AFTER.store(millis().saturating_add(200), Ordering::SeqCst);
}

fn opening_click() -> bool {
    millis() < CHOOSE_AFTER.load(Ordering::SeqCst)
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrayMenuEntry {
    pub id: String,
    pub label: String,
    pub hotkey: String,
    pub separator: bool,
    pub badge: bool,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrayMenuSnapshot {
    pub generation: u64,
    pub entries: Vec<TrayMenuEntry>,
}

pub fn ensure<R: Runtime>(app: &AppHandle<R>) -> Result<(), String> {
    #[cfg(windows)]
    {
        if app.get_webview_window(LABEL).is_some() {
            return Ok(());
        }
        let window = WebviewWindowBuilder::new(
            app,
            LABEL,
            WebviewUrl::App("index.html?window=traymenu".into()),
        )
        .title("traymenu")
        .inner_size(MENU_LOGICAL_WIDTH, MENU_LOGICAL_HEIGHT)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .visible(false)
        .focused(false)
        .build()
        .map_err(|err| err.to_string())?;
        hook(&window);
        crate::window::suppress_window_transitions(&window);
        crate::window::apply_windows_backdrop(&window);
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = app;
        Ok(())
    }
}

pub fn popup<R: Runtime>(app: &AppHandle<R>, cursor_x: i32, cursor_y: i32) -> Result<(), String> {
    #[cfg(not(windows))]
    {
        let _ = (app, cursor_x, cursor_y);
        return Err("玻璃菜单只在 Windows 上显示".into());
    }
    #[cfg(windows)]
    {
        if !READY.load(Ordering::SeqCst) {
            return Err("托盘菜单还没准备好".into());
        }
        let Some(window) = app.get_webview_window(LABEL) else {
            return Err("没有托盘菜单窗口".into());
        };
        let generation = GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
        ARMED.store(0, Ordering::SeqCst);
        let (work, scale) = monitor_work(app, cursor_x, cursor_y);
        let width = (MENU_LOGICAL_WIDTH * scale).round().max(1.0) as i32;
        let height = (MENU_LOGICAL_HEIGHT * scale).round().max(1.0) as i32;
        let (x, y) = place_popup(cursor_x, cursor_y, width, height, work);
        let menu_hwnd = window.hwnd().map(|hwnd| hwnd.0).unwrap_or(std::ptr::null_mut());
        // Hold other Tip windows before the menu is shown, without walking
        // every top-level window on the desktop.
        raise_guard::begin(app, menu_hwnd);
        crate::window::suppress_window_transitions(&window);
        allow_activate(menu_hwnd);
        clip_round(&window, width, height, scale);
        place_shown(menu_hwnd, x, y, width, height);
        // Show the window in place. A parked, sliding window was no faster.
        let _ = window.show();
        OPEN.store(true, Ordering::SeqCst);
        // The mouse-up that belongs to this press must not activate a row.
        note_opened();
        publish_later(app.clone());
        arm_later(app.clone(), generation);
        Ok(())
    }
}

pub fn is_open() -> bool {
    OPEN.load(Ordering::SeqCst)
}

pub fn refresh<R: Runtime>(app: &AppHandle<R>) {
    let Some(window) = app.get_webview_window(LABEL) else {
        return;
    };
    let _ = window.emit("tip:tray-menu", snapshot(app));
}

/// Hide the glass menu before BitBlt.
///
/// A closed menu returns 0 and does not touch the window. An open menu is
/// `ShowWindow(SW_HIDE)` plus one `DwmFlush`. Moving it off-screen first is
/// what stalled capture.
pub fn hide_for_capture<R: Runtime>(app: &AppHandle<R>) -> u128 {
    if !OPEN.swap(false, Ordering::SeqCst) {
        return 0;
    }
    ARMED.store(0, Ordering::SeqCst);
    let Some(window) = app.get_webview_window(LABEL) else {
        return 0;
    };
    let started = Instant::now();
    crate::window::suppress_window_transitions(&window);
    raise_guard::end();
    hide_window(&window);
    #[cfg(windows)]
    unsafe {
        windows_sys::Win32::Graphics::Dwm::DwmFlush();
    }
    started.elapsed().as_millis()
}

pub fn snapshot<R: Runtime>(app: &AppHandle<R>) -> TrayMenuSnapshot {
    TrayMenuSnapshot {
        generation: GENERATION.load(Ordering::SeqCst),
        entries: crate::tray::menu_entries(app)
            .into_iter()
            .map(|entry| TrayMenuEntry {
                id: entry.id.to_string(),
                label: entry.label.to_string(),
                hotkey: entry.hotkey,
                separator: entry.separator,
                badge: entry.badge,
            })
            .collect(),
    }
}

#[tauri::command]
pub fn tray_menu_ready() {
    READY.store(true, Ordering::SeqCst);
}

#[tauri::command]
pub fn tray_menu_snapshot(app: AppHandle) -> TrayMenuSnapshot {
    snapshot(&app)
}

#[tauri::command]
pub fn tray_menu_dismiss(app: AppHandle) {
    let _ = app.clone().run_on_main_thread(move || {
        if let Some(window) = app.get_webview_window(LABEL) {
            conceal(&window);
        }
    });
}

// Async: on the main thread, `run_on_main_thread` below would run inline,
// and an action that builds a window (便签, 屏幕画板) would deadlock inside
// this synchronous command.
#[tauri::command(async)]
pub fn tray_menu_choose(app: AppHandle, id: String) {
    if opening_click() {
        return;
    }
    let _ = app.clone().run_on_main_thread(move || {
        // Every action that freezes the screen waits out one composition
        // without the menu before BitBlt; a plain hide let the capture
        // catch the menu still on screen. `shot::begin` then finds it closed.
        if captures(&id) {
            hide_for_capture(&app);
        } else if let Some(window) = app.get_webview_window(LABEL) {
            conceal(&window);
        }
        crate::tray::dispatch(&app, &id);
    });
}

/// Menu rows that open the capture overlay on a frozen frame of the screen.
fn captures(id: &str) -> bool {
    matches!(id, "annotate" | "screenshot" | "inplace" | "ocr-copy" | "record")
}

fn conceal<R: Runtime>(window: &WebviewWindow<R>) {
    OPEN.store(false, Ordering::SeqCst);
    ARMED.store(0, Ordering::SeqCst);
    raise_guard::end();
    crate::window::suppress_window_transitions(window);
    hide_window(window);
}

fn hide_window<R: Runtime>(window: &WebviewWindow<R>) {
    #[cfg(windows)]
    {
        if let Ok(hwnd) = window.hwnd() {
            use windows_sys::Win32::UI::WindowsAndMessaging::{SW_HIDE, ShowWindow};
            set_noactivate(hwnd.0, true);
            unsafe {
                ShowWindow(hwnd.0, SW_HIDE);
            }
            return;
        }
    }
    let _ = window.hide();
}

/// Move and show in one call. Returns whether the pixel size changed, so the
/// rounded region is rebuilt only then.
#[cfg(windows)]
fn place_shown(hwnd: windows_sys::Win32::Foundation::HWND, x: i32, y: i32, width: i32, height: i32) -> bool {
    use std::sync::Mutex;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOSIZE, SWP_SHOWWINDOW, SetWindowPos,
    };
    static LAST: Mutex<(i32, i32, i32, i32)> = Mutex::new((0, 0, 0, 0));
    let mut last = LAST.lock().unwrap_or_else(|err| err.into_inner());
    let size_changed = last.2 != width || last.3 != height;
    if !hwnd.is_null() {
        // A same-size move must not send WM_SIZE. WebView2 re-lays out the
        // whole menu on that message, which was the pause after the window
        // was already on screen.
        let flags = if size_changed {
            SWP_SHOWWINDOW | SWP_NOACTIVATE
        } else {
            SWP_SHOWWINDOW | SWP_NOACTIVATE | SWP_NOSIZE
        };
        unsafe {
            SetWindowPos(hwnd, HWND_TOPMOST, x, y, width, height, flags);
        }
    }
    *last = (x, y, width, height);
    size_changed
}

/// Shortcuts are already on screen from the last open. Refresh them after the
/// menu is visible so reading `config.json` is not part of the click.
fn publish_later<R: Runtime>(app: AppHandle<R>) {
    std::thread::spawn(move || {
        let focus_app = app.clone();
        let _ = app.run_on_main_thread(move || {
            if !OPEN.load(Ordering::SeqCst) {
                return;
            }
            if let Some(window) = focus_app.get_webview_window(LABEL) {
                raise_guard::focus_menu(&window);
            }
        });
        let snap = snapshot(&app);
        let _ = app.clone().run_on_main_thread(move || {
            if !OPEN.load(Ordering::SeqCst) {
                return;
            }
            if let Some(window) = app.get_webview_window(LABEL) {
                let _ = window.emit("tip:tray-menu", snap);
            }
        });
    });
}

fn arm_later<R: Runtime>(app: AppHandle<R>, generation: u64) {
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(80));
        if GENERATION.load(Ordering::SeqCst) != generation {
            return;
        }
        ARMED.store(generation, Ordering::SeqCst);
        let task_app = app.clone();
        let _ = app.run_on_main_thread(move || {
            if GENERATION.load(Ordering::SeqCst) != generation
                || ARMED.load(Ordering::SeqCst) != generation
            {
                return;
            }
            let Some(window) = task_app.get_webview_window(LABEL) else {
                return;
            };
            if !window.is_focused().unwrap_or(true) && !raise_guard::keep_menu(&window) {
                conceal(&window);
            }
        });
    });
}

fn hook<R: Runtime>(window: &WebviewWindow<R>) {
    if HOOKED.swap(true, Ordering::SeqCst) {
        return;
    }
    let window = window.clone();
    window.clone().on_window_event(move |event| match event {
        WindowEvent::CloseRequested { api, .. } => {
            api.prevent_close();
            conceal(&window);
        }
        WindowEvent::Focused(false) => {
            // The tray click itself can bounce focus onto a window that is
            // already open. Put it back; a click on another app still closes.
            if raise_guard::keep_menu(&window) {
                return;
            }
            let generation = GENERATION.load(Ordering::SeqCst);
            if generation != 0 && ARMED.load(Ordering::SeqCst) == generation {
                conceal(&window);
            }
        }
        _ => {}
    });
}

pub(crate) fn monitor_work<R: Runtime>(app: &AppHandle<R>, x: i32, y: i32) -> (WorkArea, f64) {
    if let Ok(monitors) = app.available_monitors() {
        if let Some(monitor) = monitors
            .iter()
            .find(|monitor| contains_monitor(monitor, x, y))
        {
            return work_of(monitor);
        }
    }
    if let Ok(Some(monitor)) = app.monitor_from_point(x as f64, y as f64) {
        return work_of(&monitor);
    }
    if let Ok(monitors) = app.available_monitors() {
        if let Some(monitor) = monitors.first() {
            return work_of(monitor);
        }
    }
    (
        WorkArea {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        },
        1.0,
    )
}

fn contains_monitor(monitor: &tauri::Monitor, x: i32, y: i32) -> bool {
    let origin = monitor.position();
    let size = monitor.size();
    let right = origin.x.saturating_add(size.width as i32);
    let bottom = origin.y.saturating_add(size.height as i32);
    x >= origin.x && y >= origin.y && x < right && y < bottom
}

fn work_of(monitor: &tauri::Monitor) -> (WorkArea, f64) {
    let scale = sane_scale(monitor.scale_factor());
    let area = monitor.work_area();
    if area.size.width == 0 || area.size.height == 0 {
        let origin = monitor.position();
        let size = monitor.size();
        return (
            WorkArea {
                x: origin.x,
                y: origin.y,
                width: size.width,
                height: size.height,
            },
            scale,
        );
    }
    (
        WorkArea {
            x: area.position.x,
            y: area.position.y,
            width: area.size.width,
            height: area.size.height,
        },
        scale,
    )
}

/// Round the window's corners (about 12 CSS px) with a window region. DWM
/// blur-behind follows the region, so the glass gets the same corners.
#[cfg(windows)]
pub(crate) fn clip_round<R: Runtime>(window: &WebviewWindow<R>, width: i32, height: i32, scale: f64) {
    use windows_sys::Win32::Graphics::Gdi::{CreateRoundRectRgn, DeleteObject, SetWindowRgn};
    let Ok(hwnd) = window.hwnd() else {
        return;
    };
    let radius = (CORNER_CSS * scale).round().max(1.0) as i32;
    let diameter = radius.saturating_mul(2);
    unsafe {
        let region = CreateRoundRectRgn(
            0,
            0,
            width.saturating_add(1),
            height.saturating_add(1),
            diameter,
            diameter,
        );
        if region.is_null() {
            return;
        }
        if SetWindowRgn(hwnd.0, region, 1) == 0 {
            DeleteObject(region);
        }
    }
}

#[cfg(windows)]
fn allow_activate(hwnd: windows_sys::Win32::Foundation::HWND) {
    set_noactivate(hwnd, false);
}

#[cfg(windows)]
fn set_noactivate(hwnd: windows_sys::Win32::Foundation::HWND, on: bool) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetWindowLongPtrW, SetWindowLongPtrW, WS_EX_NOACTIVATE,
    };
    if hwnd.is_null() {
        return;
    }
    unsafe {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let bit = WS_EX_NOACTIVATE as isize;
        let next = if on { ex | bit } else { ex & !bit };
        if next != ex {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next);
        }
    }
}

#[cfg(not(windows))]
pub(crate) fn clip_round<R: Runtime>(_window: &WebviewWindow<R>, _width: i32, _height: i32, _scale: f64) {}

/// While the glass menu is opening, other Tip windows stay where they are.
///
/// The click gives this process the right to become foreground. Windows then
/// activates whichever of our windows was active last — often 设置, sitting
/// under another app — and the menu blurs shut. For a short hold after the
/// click, those windows cannot change z-order or activate, and only the menu
/// is allowed to take the foreground.
#[cfg(windows)]
mod raise_guard {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicIsize, AtomicU64, Ordering};
    use std::time::Instant;

    use tauri::{AppHandle, Manager, Runtime, WebviewWindow};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowThreadProcessId, LSFW_LOCK, LSFW_UNLOCK, LockSetForegroundWindow,
        SWP_NOACTIVATE, SWP_NOZORDER, SetForegroundWindow, WM_WINDOWPOSCHANGING, WINDOWPOS,
    };

    const HOLD_MS: u64 = 500;
    const SUBCLASS_ID: usize = 0x5449_5047;

    static UNTIL: AtomicU64 = AtomicU64::new(0);
    static MENU: AtomicIsize = AtomicIsize::new(0);
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    static SEEN: Mutex<Vec<isize>> = Mutex::new(Vec::new());

    fn now_ms() -> u64 {
        START.get_or_init(Instant::now).elapsed().as_millis() as u64
    }

    pub fn active() -> bool {
        let until = UNTIL.load(Ordering::Acquire);
        until != 0 && now_ms() < until
    }

    pub fn begin<R: Runtime>(app: &AppHandle<R>, menu: HWND) {
        end();
        MENU.store(menu as isize, Ordering::Release);
        UNTIL.store(now_ms().saturating_add(HOLD_MS), Ordering::Release);
        for (label, window) in app.webview_windows() {
            if label == super::LABEL {
                continue;
            }
            if let Ok(hwnd) = window.hwnd() {
                subclass_once(hwnd.0);
            }
        }
    }

    pub fn end() {
        UNTIL.store(0, Ordering::Release);
        unsafe {
            let _ = LockSetForegroundWindow(LSFW_UNLOCK);
        }
    }

    pub fn focus_menu<R: Runtime>(window: &WebviewWindow<R>) {
        let Ok(hwnd) = window.hwnd() else {
            return;
        };
        unsafe {
            if GetForegroundWindow() != hwnd.0 {
                let _ = SetForegroundWindow(hwnd.0);
            }
            let _ = LockSetForegroundWindow(LSFW_LOCK);
        }
    }

    /// `true` when focus bounced onto another Tip window and was put back on the menu.
    pub fn keep_menu<R: Runtime>(window: &WebviewWindow<R>) -> bool {
        if !active() {
            return false;
        }
        let Ok(hwnd) = window.hwnd() else {
            return false;
        };
        if !foreground_is_other_tip_window(hwnd.0) {
            return false;
        }
        unsafe {
            let _ = LockSetForegroundWindow(LSFW_UNLOCK);
            let _ = SetForegroundWindow(hwnd.0);
            let _ = LockSetForegroundWindow(LSFW_LOCK);
        }
        true
    }

    fn foreground_is_other_tip_window(menu: HWND) -> bool {
        unsafe {
            let foreground = GetForegroundWindow();
            if foreground.is_null() || foreground == menu {
                return false;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(foreground, &mut pid);
            pid == std::process::id()
        }
    }

    fn subclass_once(hwnd: HWND) {
        let key = hwnd as isize;
        if key == 0 {
            return;
        }
        let mut seen = SEEN.lock().unwrap_or_else(|err| err.into_inner());
        if seen.contains(&key) {
            return;
        }
        seen.push(key);
        drop(seen);
        unsafe {
            let _ = SetWindowSubclass(hwnd, Some(proc), SUBCLASS_ID, 0);
        }
    }

    unsafe extern "system" fn proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        _id: usize,
        _data: usize,
    ) -> LRESULT {
        unsafe {
            let result = DefSubclassProc(hwnd, msg, wparam, lparam);
            if msg == WM_WINDOWPOSCHANGING && active() {
                let pos = &mut *(lparam as *mut WINDOWPOS);
                pos.flags |= SWP_NOZORDER | SWP_NOACTIVATE;
            }
            result
        }
    }
}

#[cfg(not(windows))]
mod raise_guard {
    use tauri::{Runtime, WebviewWindow};

    pub fn end() {}

    pub fn focus_menu<R: Runtime>(_window: &WebviewWindow<R>) {}

    pub fn keep_menu<R: Runtime>(_window: &WebviewWindow<R>) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logical_size_matches_the_row_math() {
        let height = 6.0 * 2.0 + 34.0 * 13.0 + 9.0 * 3.0;
        assert_eq!(MENU_LOGICAL_HEIGHT, height);
        assert_eq!(MENU_LOGICAL_WIDTH, 268.0);
    }

    #[test]
    fn every_screen_capture_row_waits_for_the_menu_to_leave_the_screen() {
        let config = crate::config::AppConfig::default();
        let ids: Vec<&str> = crate::tray::entry_specs(&config)
            .iter()
            .filter(|entry| captures(entry.id))
            .map(|entry| entry.id)
            .collect();
        assert_eq!(ids, ["annotate", "screenshot", "inplace", "ocr-copy", "record"]);
    }
}
