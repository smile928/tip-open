#![cfg_attr(not(windows), allow(dead_code))]

//! 超级快捷键: a radial menu around the cursor.
//!
//! One hotkey opens a transparent, topmost window centred on the cursor, and
//! the page fans the features out clockwise from twelve o'clock. The centre is
//! read once, at the press: the ring never follows the pointer afterwards, so
//! the pointer is free to travel to a button. Near a screen edge the window is
//! clamped into the work area and the ring slides inward just enough to stay
//! whole. A second press, Esc, a click on empty space, or losing focus closes
//! it. Picking a feature hides the ring first, so a screenshot never sees it.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use serde::Serialize;
use tauri::{
    AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, Runtime, WebviewUrl,
    WebviewWindow, WebviewWindowBuilder, WindowEvent,
};

pub const LABEL: &str = "radial";
/// Keep in sync with `RING_RADIUS` and `TILE` in `src/views/RadialView.tsx`:
/// the ring reaches radius + half a tile + the widest label from the centre.
pub const LOGICAL_SIZE: f64 = 500.0;
/// Farthest a tile edge sits from the centre, in CSS pixels, with margin.
const REACH: f64 = 244.0;

static READY: AtomicBool = AtomicBool::new(false);
static HOOKED: AtomicBool = AtomicBool::new(false);
static OPEN: AtomicBool = AtomicBool::new(false);
/// The window has held focus since it opened. A blur before that is the
/// system declining to hand focus over, not the user clicking away.
static FOCUSED: AtomicBool = AtomicBool::new(false);
static GENERATION: AtomicU64 = AtomicU64::new(0);
static LAST: Mutex<Option<RadialSnapshot>> = Mutex::new(None);
/// The ring's NSWindow number, so a capture can wait until the window server
/// has really taken it off screen. Zero until the window is created.
#[cfg(target_os = "macos")]
static WINDOW_NUMBER: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);

/// Whether the ring is on screen. A click landing on it must not re-open it.
pub fn is_open() -> bool {
    OPEN.load(Ordering::SeqCst)
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RadialEntry {
    pub id: String,
    pub label: String,
    pub hotkey: String,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RadialSnapshot {
    pub generation: u64,
    /// Ring centre inside the window, in CSS pixels.
    pub cx: f64,
    pub cy: f64,
    pub entries: Vec<RadialEntry>,
}

pub fn ensure<R: Runtime>(app: &AppHandle<R>) -> Result<(), String> {
    if app.get_webview_window(LABEL).is_some() {
        return Ok(());
    }
    let window = WebviewWindowBuilder::new(
        app,
        LABEL,
        WebviewUrl::App("index.html?window=radial".into()),
    )
    .title("radial")
    .inner_size(LOGICAL_SIZE, LOGICAL_SIZE)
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
    let _ = window.set_position(PhysicalPosition::new(-32000, -32000));
    #[cfg(target_os = "macos")]
    remember_window_number(&window);
    hook(&window);
    crate::window::suppress_window_transitions(&window);
    Ok(())
}

/// Open the ring at the cursor, or close it when it is already open.
pub fn toggle<R: Runtime>(app: &AppHandle<R>) -> Result<(), String> {
    if OPEN.load(Ordering::SeqCst) {
        if let Some(window) = app.get_webview_window(LABEL) {
            conceal(&window);
        }
        return Ok(());
    }
    popup(app)
}

fn popup<R: Runtime>(app: &AppHandle<R>) -> Result<(), String> {
    {
        if !READY.load(Ordering::SeqCst) {
            return Err("超级快捷键还没准备好".into());
        }
        let Some(window) = app.get_webview_window(LABEL) else {
            return Err("没有超级快捷键窗口".into());
        };
        let (cursor_x, cursor_y) = app
            .cursor_position()
            .map(|pos| (pos.x.round() as i32, pos.y.round() as i32))
            .map_err(|err| err.to_string())?;
        let (work, scale) = crate::traymenu::monitor_work(app, cursor_x, cursor_y);
        let side = (LOGICAL_SIZE * scale).round().max(1.0) as i32;
        let (x, y) = centre_window(cursor_x, cursor_y, side, work);
        let (cx, cy) = ring_centre(cursor_x - x, cursor_y - y, side, scale);
        let generation = GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
        let snapshot = snapshot(app, generation, cx, cy);
        *LAST.lock().unwrap_or_else(|err| err.into_inner()) = Some(snapshot.clone());
        FOCUSED.store(false, Ordering::SeqCst);
        crate::window::suppress_window_transitions(&window);
        #[cfg(target_os = "macos")]
        activate_app();
        window
            .set_size(PhysicalSize::new(side as u32, side as u32))
            .map_err(|err| err.to_string())?;
        window
            .set_position(PhysicalPosition::new(x, y))
            .map_err(|err| err.to_string())?;
        let _ = window.emit("tip:radial", snapshot);
        if let Err(err) = window.show() {
            OPEN.store(false, Ordering::SeqCst);
            let _ = window.set_position(PhysicalPosition::new(-32000, -32000));
            return Err(err.to_string());
        }
        OPEN.store(true, Ordering::SeqCst);
        let _ = window.set_focus();
        retry_focus_later(app.clone(), generation);
        Ok(())
    }
}

/// macOS keeps a menu-bar utility in the background, so a hotkey press does
/// not raise the ring unless the app is activated first.
#[cfg(target_os = "macos")]
fn activate_app() {
    use cocoa::base::id;
    use objc::{class, msg_send, sel, sel_impl};

    unsafe {
        let app: id = msg_send![class!(NSApplication), sharedApplication];
        let _: () = msg_send![app, activateIgnoringOtherApps: true];
    }
}

/// Window top-left that puts the cursor at its centre, clamped into the work
/// area. A window larger than the work area pins to the origin.
fn centre_window(cursor_x: i32, cursor_y: i32, side: i32, work: crate::geom::WorkArea) -> (i32, i32) {
    let right = work.x.saturating_add(work.width as i32);
    let bottom = work.y.saturating_add(work.height as i32);
    let clamp = |want: i32, low: i32, high: i32| want.min(high.saturating_sub(side)).max(low);
    (
        clamp(cursor_x.saturating_sub(side / 2), work.x, right),
        clamp(cursor_y.saturating_sub(side / 2), work.y, bottom),
    )
}

/// Ring centre in CSS pixels: the cursor's place in the window, slid inward
/// only when the clamped window leaves too little room for the ring.
fn ring_centre(offset_x: i32, offset_y: i32, side: i32, scale: f64) -> (f64, f64) {
    let side_css = side as f64 / scale;
    let fit = |offset: i32| {
        let css = offset as f64 / scale;
        let low = REACH.min(side_css / 2.0);
        css.clamp(low, (side_css - low).max(low))
    };
    (fit(offset_x), fit(offset_y))
}

pub fn snapshot<R: Runtime>(app: &AppHandle<R>, generation: u64, cx: f64, cy: f64) -> RadialSnapshot {
    RadialSnapshot {
        generation,
        cx,
        cy,
        entries: ring_entries(crate::tray::menu_entries(app)),
    }
}

/// The tray's actions minus what a ring should not offer: separators, the
/// not-yet-shipped relay, and quit (one stray click should not close Tip).
fn ring_entries(items: Vec<crate::tray::ActionItem>) -> Vec<RadialEntry> {
    items
        .into_iter()
        .filter(|item| !item.separator && !matches!(item.id, "relay" | "quit"))
        .map(|item| RadialEntry {
            id: item.id.to_string(),
            label: item.label.to_string(),
            hotkey: item.hotkey,
        })
        .collect()
}

/// Hide the ring before BitBlt. A closed ring returns 0 and is left alone.
pub fn hide_for_capture<R: Runtime>(app: &AppHandle<R>) -> u128 {
    if !OPEN.load(Ordering::SeqCst) {
        return 0;
    }
    let Some(window) = app.get_webview_window(LABEL) else {
        return 0;
    };
    let started = std::time::Instant::now();
    conceal(&window);
    #[cfg(windows)]
    unsafe {
        windows_sys::Win32::Graphics::Dwm::DwmFlush();
    }
    #[cfg(target_os = "macos")]
    wait_until_off_screen();
    started.elapsed().as_millis()
}

/// `hide()` returns before the window server has composited the ring away, so
/// 截图从超级快捷键发起时会冻结上一帧，把整个环也截进去。向窗口服务器查一次
/// 在屏窗口列表是一次往返：等到我们自己的窗口号不在其中，抓屏才拿得到没有
/// 环的画面。上限 120 ms，超时就照常截。
#[cfg(target_os = "macos")]
fn wait_until_off_screen() {
    use core_foundation::array::CFArray;
    use core_foundation::base::{CFType, TCFType};
    use core_foundation::dictionary::CFDictionary;
    use core_foundation::number::CFNumber;
    use core_foundation::string::CFString;
    use core_graphics::window::{
        copy_window_info, kCGNullWindowID, kCGWindowListExcludeDesktopElements,
        kCGWindowListOptionOnScreenOnly, kCGWindowNumber,
    };

    let number = WINDOW_NUMBER.load(Ordering::SeqCst) as f64;
    let deadline = std::time::Instant::now() + Duration::from_millis(120);
    loop {
        let Some(list) =
            copy_window_info(kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements, kCGNullWindowID)
        else {
            return;
        };
        let list: CFArray<CFDictionary<CFString, CFType>> =
            unsafe { CFArray::wrap_under_get_rule(list.as_concrete_TypeRef()) };
        let key = unsafe { CFString::wrap_under_get_rule(kCGWindowNumber) };
        let listed = number > 0.0
            && list.iter().any(|info| {
                info.find(&key)
                    .and_then(|value| value.downcast::<CFNumber>())
                    .and_then(|value| value.to_f64())
                    == Some(number)
            });
        if !listed {
            // One frame for the compositor to drop the window from the frame
            // it is about to copy; only paid when a ring was actually open.
            std::thread::sleep(Duration::from_millis(8));
            return;
        }
        if std::time::Instant::now() >= deadline {
            eprintln!("[tip] 超级快捷键仍在窗口列表里，截图可能带上它");
            return;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[cfg(target_os = "macos")]
fn remember_window_number<R: Runtime>(window: &WebviewWindow<R>) {
    use cocoa::base::{id, nil};
    use objc::{msg_send, sel, sel_impl};

    let _ = window.with_webview(|webview| {
        let ns: id = webview.ns_window().cast();
        if ns == nil {
            return;
        }
        let number: isize = unsafe { msg_send![ns, windowNumber] };
        WINDOW_NUMBER.store(number as i64, Ordering::SeqCst);
    });
}

#[tauri::command]
pub fn radial_ready() {
    READY.store(true, Ordering::SeqCst);
}

#[tauri::command]
pub fn radial_snapshot() -> Option<RadialSnapshot> {
    LAST.lock().unwrap_or_else(|err| err.into_inner()).clone()
}

#[tauri::command]
pub fn radial_dismiss(app: AppHandle) {
    let _ = app.clone().run_on_main_thread(move || {
        if let Some(window) = app.get_webview_window(LABEL) {
            conceal(&window);
        }
    });
}

// Async for the same reason as `tray_menu_choose`: an action that builds a
// window would deadlock inside a synchronous command on the main thread.
#[tauri::command(async)]
pub fn radial_choose(app: AppHandle, id: String) {
    let _ = app.clone().run_on_main_thread(move || {
        hide_for_capture(&app);
        if let Some(window) = app.get_webview_window(LABEL) {
            conceal(&window);
        }
        crate::tray::dispatch(&app, &id);
    });
}

fn conceal<R: Runtime>(window: &WebviewWindow<R>) {
    OPEN.store(false, Ordering::SeqCst);
    FOCUSED.store(false, Ordering::SeqCst);
    *LAST.lock().unwrap_or_else(|err| err.into_inner()) = None;
    // Empty the page now, while it is hidden, so the next open cannot flash
    // the previous ring in full before its unfold starts.
    let _ = window.emit("tip:radial-hide", ());
    crate::window::suppress_window_transitions(window);
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{SW_HIDE, ShowWindow};
        if let Ok(hwnd) = window.hwnd() {
            unsafe {
                ShowWindow(hwnd.0, SW_HIDE);
            }
        }
    }
    let _ = window.hide();
}

/// A hotkey press does not always win focus on the first ask. Ask once more.
fn retry_focus_later<R: Runtime>(app: AppHandle<R>, generation: u64) {
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(80));
        if GENERATION.load(Ordering::SeqCst) != generation || FOCUSED.load(Ordering::SeqCst) {
            return;
        }
        let task_app = app.clone();
        let _ = app.run_on_main_thread(move || {
            if GENERATION.load(Ordering::SeqCst) != generation || !OPEN.load(Ordering::SeqCst) {
                return;
            }
            if let Some(window) = task_app.get_webview_window(LABEL) {
                let _ = window.set_focus();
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
        WindowEvent::Focused(true) => FOCUSED.store(true, Ordering::SeqCst),
        WindowEvent::Focused(false) => {
            if FOCUSED.load(Ordering::SeqCst) {
                conceal(&window);
            }
        }
        _ => {}
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::WorkArea;

    const WORK: WorkArea = WorkArea {
        x: 0,
        y: 0,
        width: 1920,
        height: 1040,
    };

    #[test]
    fn window_centres_on_the_cursor_in_open_space() {
        assert_eq!(centre_window(960, 500, 500, WORK), (710, 250));
        assert_eq!(ring_centre(250, 250, 500, 1.0), (250.0, 250.0));
    }

    #[test]
    fn window_clamps_at_an_edge_and_the_ring_stays_whole() {
        let (x, y) = centre_window(5, 1035, 500, WORK);
        assert_eq!((x, y), (0, 540));
        let (cx, cy) = ring_centre(5 - x, 1035 - y, 500, 1.0);
        assert_eq!((cx, cy), (REACH, 500.0 - REACH));
    }

    #[test]
    fn hidpi_offsets_are_converted_to_css_pixels() {
        let (cx, cy) = ring_centre(375, 375, 750, 1.5);
        assert_eq!((cx, cy), (250.0, 250.0));
    }

    #[test]
    fn the_default_hotkey_parses_and_is_free() {
        let raw = crate::hotkey::default_radial_hotkey();
        if crate::hotkey::parse_mouse_chord(raw).is_some() {
            // macOS ships ⌘ + left click instead of a keyboard combo.
            return;
        }
        let radial = crate::hotkey::parse_shortcut(raw).unwrap();
        for taken in [
            crate::hotkey::default_selection_hotkey(),
            crate::hotkey::default_annotate_hotkey(),
            crate::hotkey::default_screenshot_hotkey(),
            crate::hotkey::default_inplace_hotkey(),
            crate::hotkey::default_ocr_copy_hotkey(),
            crate::hotkey::default_record_hotkey(),
            crate::hotkey::default_note_hotkey(),
            crate::hotkey::default_board_hotkey(),
        ] {
            assert_ne!(radial, crate::hotkey::parse_shortcut(taken).unwrap());
        }
    }

    #[test]
    fn the_ring_offers_features_only() {
        let config = crate::config::AppConfig::default();
        let ids: Vec<String> = ring_entries(crate::tray::entry_specs(&config))
            .into_iter()
            .map(|entry| entry.id)
            .collect();
        assert_eq!(ids.len(), 11);
        assert_eq!(ids.first().map(String::as_str), Some("selection"));
        assert_eq!(ids.last().map(String::as_str), Some("settings"));
        assert!(!ids.iter().any(|id| id == "quit" || id == "relay"));
    }
}
