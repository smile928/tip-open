//! 屏幕画板: draw on the live desktop, like a blackboard over the screen.
//!
//! `board` is a transparent, topmost webview covering one monitor; the
//! drawing is a canvas in it, so screen sharing and 录屏 both see the marks.
//! `boardbar` is the tool strip. It is owned by the board so it stays above
//! it, and on Windows it is excluded from capture so recordings and shared
//! screens show the drawing without the toolbar. 鼠标 mode makes the board
//! ignore the cursor so the desktop underneath can be used while the marks
//! stay on screen.
//!
//! 录屏 opens the same board over the recorded monitor.
//!
//! Both webviews are built once, shortly after launch, and then only moved,
//! shown, and hidden, so 画笔 opens without the pause of creating them.
//! Closing clears the drawing.

use std::sync::atomic::{AtomicBool, Ordering};

use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, Runtime, WebviewUrl, WebviewWindowBuilder};

pub const BOARD: &str = "board";
pub const BAR: &str = "boardbar";
/// Sent to both windows when the board closes: clear marks, leave 鼠标 mode.
pub const RESET_EVENT: &str = "tip:board-reset";
static OPEN: AtomicBool = AtomicBool::new(false);
const BAR_W: f64 = 840.0;
const BAR_H: f64 = 56.0;

/// Physical monitor rectangle and its scale.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Area {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub scale: f64,
    /// Bottom of the work area (above the taskbar).
    pub work_bottom: i32,
}

pub fn is_open<R: Runtime>(_app: &AppHandle<R>) -> bool {
    OPEN.load(Ordering::SeqCst)
}

/// Physical rectangle the tool strip is placed against (the recorded region).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Anchor {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

/// Open, or close if open. While recording, the board covers the recorded
/// monitor and the strip sits on the region's top edge; otherwise the board
/// covers the monitor under the cursor with the strip at the bottom.
pub fn toggle<R: Runtime>(app: &AppHandle<R>) -> Result<(), String> {
    if is_open(app) {
        close(app);
        return Ok(());
    }
    crate::window::pass_gate(app, false)?;
    open(app)
}

/// Build the hidden board and strip ahead of time.
pub fn prewarm<R: Runtime>(app: &AppHandle<R>) {
    let app = app.clone();
    std::thread::spawn(move || {
        // Let startup finish first; the board is not needed right away.
        std::thread::sleep(std::time::Duration::from_secs(2));
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || {
            if let Err(err) = ensure(&handle) {
                eprintln!("[tip] 屏幕画板预热: {err}");
            }
        });
    });
}

fn ensure<R: Runtime>(app: &AppHandle<R>) -> Result<(tauri::WebviewWindow<R>, tauri::WebviewWindow<R>), String> {
    let board = match app.get_webview_window(BOARD) {
        Some(board) => board,
        None => {
            let board = WebviewWindowBuilder::new(app, BOARD, WebviewUrl::App("index.html?window=board".into()))
                .title("屏幕画板")
                .decorations(false)
                .transparent(true)
                .shadow(false)
                .always_on_top(true)
                .skip_taskbar(true)
                .resizable(false)
                .focused(false)
                .visible(false)
                .build()
                .map_err(|err| err.to_string())?;
            crate::window::suppress_window_transitions(&board);
            board
        }
    };
    let bar = match app.get_webview_window(BAR) {
        Some(bar) => bar,
        None => {
            let bar = WebviewWindowBuilder::new(app, BAR, WebviewUrl::App("index.html?window=boardbar".into()))
                .title("画板工具")
                .parent(&board)
                .map_err(|err| err.to_string())?
                .decorations(false)
                .transparent(true)
                .shadow(false)
                .always_on_top(true)
                .skip_taskbar(true)
                .resizable(false)
                .focused(false)
                .visible(false)
                .build()
                .map_err(|err| err.to_string())?;
            crate::window::suppress_window_transitions(&bar);
            #[cfg(windows)]
            exclude_from_capture(&bar);
            bar
        }
    };
    Ok((board, bar))
}

pub fn open<R: Runtime>(app: &AppHandle<R>) -> Result<(), String> {
    if is_open(app) {
        return Ok(());
    }
    let (area, anchor) = match recording_placement(app) {
        Some((area, anchor)) => (area, Some(anchor)),
        None => (cursor_area(app)?, None),
    };
    let (board, bar) = ensure(app)?;
    // Size first: macOS resizes about the bottom-left corner.
    let _ = board.set_size(PhysicalSize::new(area.width, area.height));
    let _ = board.set_position(PhysicalPosition::new(area.x, area.y));
    let _ = board.set_ignore_cursor_events(false);
    let bar_w = (BAR_W * area.scale).round() as i32;
    let bar_h = (BAR_H * area.scale).round() as i32;
    let _ = bar.set_size(PhysicalSize::new(bar_w as u32, bar_h as u32));
    let (bar_x, bar_y) = place_bar(area, anchor, bar_w, bar_h);
    let _ = bar.set_position(PhysicalPosition::new(bar_x, bar_y));
    board.show().map_err(|err| err.to_string())?;
    bar.show().map_err(|err| err.to_string())?;
    OPEN.store(true, Ordering::SeqCst);
    let _ = board.set_focus();
    #[cfg(any(windows, target_os = "macos"))]
    crate::recorder::raise_bar(app);
    Ok(())
}

/// Above the anchor's top edge when there is room on the monitor, otherwise
/// just inside it. Without an anchor, centred near the bottom of the work area.
/// Always kept fully on the monitor so every button stays reachable.
pub fn place_bar(area: Area, anchor: Option<Anchor>, bar_w: i32, bar_h: i32) -> (i32, i32) {
    let gap = (10.0 * area.scale).round() as i32;
    let left = area.x;
    let right = area.x + area.width as i32;
    let bottom = area.work_bottom.min(area.y + area.height as i32);
    let (x, y) = match anchor {
        Some(anchor) => {
            let x = anchor.x + (anchor.width - bar_w) / 2;
            let above = anchor.y - gap - bar_h;
            let y = if above >= area.y { above } else { anchor.y + gap };
            (x, y)
        }
        None => (area.x + (area.width as i32 - bar_w) / 2, bottom - bar_h - (16.0 * area.scale).round() as i32),
    };
    let x = x.min(right - bar_w).max(left);
    let y = y.min(bottom - bar_h).max(area.y);
    (x, y)
}

/// Hidden at once with Win32 (a queued hide can wait behind a modal dialog
/// and leave the board on top of it), then cleared for the next opening.
pub fn close<R: Runtime>(app: &AppHandle<R>) {
    OPEN.store(false, Ordering::SeqCst);
    for label in [BAR, BOARD] {
        if let Some(window) = app.get_webview_window(label) {
            #[cfg(windows)]
            if let Ok(hwnd) = window.hwnd() {
                unsafe {
                    windows_sys::Win32::UI::WindowsAndMessaging::ShowWindow(
                        hwnd.0,
                        windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE,
                    )
                };
            }
            let _ = window.hide();
            let _ = window.emit(RESET_EVENT, ());
        }
    }
}

fn cursor_area<R: Runtime>(app: &AppHandle<R>) -> Result<Area, String> {
    let (cx, cy) = app
        .cursor_position()
        .map(|pos| (pos.x as i32, pos.y as i32))
        .unwrap_or((0, 0));
    let monitors = app.available_monitors().map_err(|err| err.to_string())?;
    let monitor = monitors
        .iter()
        .find(|monitor| {
            let p = monitor.position();
            let s = monitor.size();
            cx >= p.x && cy >= p.y && cx < p.x + s.width as i32 && cy < p.y + s.height as i32
        })
        .or(monitors.first())
        .ok_or("找不到显示器")?;
    Ok(area_of(monitor))
}

pub fn area_of(monitor: &tauri::Monitor) -> Area {
    let p = monitor.position();
    let s = monitor.size();
    let work = monitor.work_area();
    let work_bottom = if work.size.height > 0 {
        work.position.y + work.size.height as i32
    } else {
        p.y + s.height as i32
    };
    Area {
        x: p.x,
        y: p.y,
        width: s.width,
        height: s.height,
        scale: crate::geom::sane_scale(monitor.scale_factor()),
        work_bottom,
    }
}

#[cfg(windows)]
pub(crate) fn exclude_from_capture<R: Runtime>(window: &tauri::WebviewWindow<R>) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE};
    if let Ok(hwnd) = window.hwnd() {
        unsafe { SetWindowDisplayAffinity(hwnd.0, WDA_EXCLUDEFROMCAPTURE) };
    }
}

#[tauri::command(async)]
pub fn board_toggle(app: AppHandle) -> Result<(), String> {
    crate::shot::log_note("board toggle");
    let handle = app.clone();
    app.run_on_main_thread(move || {
        if let Err(err) = toggle(&handle) {
            eprintln!("[tip] 屏幕画板: {err}");
            if !err.is_empty() {
                crate::window::show_toast(&handle, err, None);
            }
        }
    })
    .map_err(|err| err.to_string())
}

/// While recording, the board opens over the recorded monitor.
fn recording_placement<R: Runtime>(app: &AppHandle<R>) -> Option<(Area, Anchor)> {
    #[cfg(any(windows, target_os = "macos"))]
    {
        crate::recorder::placement(app)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = app;
        None
    }
}

#[tauri::command(async)]
pub fn board_close(app: AppHandle) -> Result<(), String> {
    let handle = app.clone();
    app.run_on_main_thread(move || close(&handle)).map_err(|err| err.to_string())
}

/// 鼠标 mode: clicks go through the board to the desktop.
#[tauri::command(async)]
pub fn board_passthrough(app: AppHandle, enabled: bool) -> Result<(), String> {
    let board = app.get_webview_window(BOARD).ok_or("画板没有打开")?;
    board.set_ignore_cursor_events(enabled).map_err(|err| err.to_string())?;
    if !enabled {
        let _ = board.set_focus();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const MONITOR: Area = Area { x: 0, y: 0, width: 1920, height: 1080, scale: 1.0, work_bottom: 1040 };

    #[test]
    fn strip_sits_above_the_region_when_there_is_room() {
        let anchor = Anchor { x: 400, y: 300, width: 1000, height: 500 };
        assert_eq!(place_bar(MONITOR, Some(anchor), 800, 56), (500, 300 - 10 - 56));
    }

    #[test]
    fn strip_moves_inside_the_top_edge_and_stays_on_screen() {
        let full = Anchor { x: 0, y: 0, width: 1920, height: 1080 };
        assert_eq!(place_bar(MONITOR, Some(full), 800, 56), (560, 10));
        let corner = Anchor { x: 1700, y: 20, width: 200, height: 200 };
        let (x, y) = place_bar(MONITOR, Some(corner), 800, 56);
        assert_eq!((x, y), (1920 - 800, 30));
    }

    #[test]
    fn without_recording_the_strip_is_near_the_bottom() {
        assert_eq!(place_bar(MONITOR, None, 800, 56), (560, 1040 - 56 - 16));
    }
}
