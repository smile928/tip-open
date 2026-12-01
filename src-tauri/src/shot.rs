//! Screenshot session: freeze every monitor, then a drag selection.
//!
//! On Windows the frame is taken with warm DXGI Desktop Duplication and drawn
//! in a native popup, so the overlay is the first frame. The webview path
//! remains for macOS and for when that native window cannot be created. On
//! macOS the editor (截图) also runs on it; see `annotate_mac`.
//! Timings go to `%APPDATA%\app.tip.translate\logs\capture.log`.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{
    AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, Runtime, WebviewUrl,
    WebviewWindowBuilder,
};

use crate::geom::{
    MonitorPx, PxRect, contains_physical, map_css_rect, place_panel_near, selection_is_usable,
};
use crate::screenshot::{FrozenScreen, MonitorInput};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShotMode {
    Translate,
    Copy,
    InPlace,
    /// Freeze, then annotate. Mouse-up keeps the overlay up as the editor.
    Annotate,
    /// 录屏: the selection (or a click for the whole monitor) is recorded live.
    Record,
}

struct Session {
    id: u64,
    mode: ShotMode,
    screens: Vec<FrozenScreen>,
    /// 截图 only: windows over each screen, front to back, local pixels.
    windows: Vec<Vec<crate::geom::PxRect>>,
    bmps: Vec<Vec<u8>>,
    ready: Vec<bool>,
    revealed: bool,
    /// The monitor whose overlay became the editor.
    editing: Option<usize>,
    started: Instant,
    menu_hide_ms: u128,
    capture_ms: u128,
    paint_ms: u128,
    method: &'static str,
    bmp_ms: u128,
}

/// Show the overlay even if a page never reported its frame painted.
const FORCE_REVEAL: Duration = Duration::from_millis(120);

static SESSION: Mutex<Option<Session>> = Mutex::new(None);
static SLOT_BUILD: Mutex<()> = Mutex::new(());
static NEXT_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn lock() -> std::sync::MutexGuard<'static, Option<Session>> {
    SESSION.lock().unwrap_or_else(|err| err.into_inner())
}

pub fn prewarm<R: Runtime>(app: &AppHandle<R>) {
    #[cfg(windows)]
    {
        match crate::native_overlay::precreate(app) {
            Ok(()) => {
                std::thread::spawn(crate::dxgi::warm);
                return;
            }
            Err(err) => {
                eprintln!("[tip] 原生截图浮层不可用，改用网页浮层: {err}");
            }
        }
    }
    let app = app.clone();
    std::thread::spawn(move || {
        let Ok(monitors) = app.available_monitors() else {
            return;
        };
        let geoms: Vec<MonitorPx> = monitors
            .iter()
            .map(|monitor| MonitorPx {
                x: monitor.position().x,
                y: monitor.position().y,
                width: monitor.size().width,
                height: monitor.size().height,
                scale: monitor.scale_factor(),
            })
            .collect();
        if geoms.is_empty() {
            return;
        }
        if let Err(err) = ensure_slots(&app, &geoms) {
            eprintln!("[tip] 截图浮层预热: {err}");
        }
    });
}

pub fn begin<R: Runtime>(app: &AppHandle<R>, mode: ShotMode) -> Result<(), String> {
    #[cfg(not(any(windows, target_os = "macos")))]
    if mode == ShotMode::Annotate {
        return Err("截图编辑只支持 Windows 和 macOS".into());
    }
    // Ask before anything opens: without the permission the overlay would
    // freeze a desktop with nothing on it. The alert is the whole answer, so
    // no error goes on to a toast.
    #[cfg(target_os = "macos")]
    if !crate::screenshot::has_capture_access() {
        app.run_on_main_thread(crate::screenshot::prompt_capture_access)
            .map_err(|err| err.to_string())?;
        return Ok(());
    }
    let started = Instant::now();
    // One hide, on this turn, before BitBlt. A closed menu costs nothing.
    let menu_hide_ms = crate::traymenu::hide_for_capture(app) + crate::radial::hide_for_capture(app);
    capture_log(started, &format!("hotkey menu_hide_ms={menu_hide_ms}"));
    cancel(app);
    #[cfg(windows)]
    {
        match crate::native_overlay::open(app, mode, started, menu_hide_ms) {
            Ok(()) => return Ok(()),
            Err(crate::native_overlay::OpenError::Unavailable) => {
                if mode == ShotMode::Annotate {
                    return Err("截图编辑需要原生浮层，这一次没能打开".into());
                }
                capture_log(started, "native unavailable, webview fallback");
            }
            Err(crate::native_overlay::OpenError::Failed(message)) => return Err(message),
        }
    }
    let hint = monitor_hint(app)?;
    let captured = Instant::now();
    let screens = crate::screenshot::capture_screens(&hint)?;
    let capture_ms = captured.elapsed().as_millis();
    let listed = if mode == ShotMode::Annotate { crate::winlist::visible() } else { Vec::new() };
    let windows = screens
        .iter()
        .map(|screen| {
            crate::winlist::for_screen(&listed, screen.origin_x, screen.origin_y, screen.width, screen.height, screen.scale)
        })
        .collect();
    if screens.is_empty() {
        return Err("没有找到显示器".into());
    }
    capture_log(
        started,
        &format!(
            "capture monitors={} ms={capture_ms} method={} {}",
            screens.len(),
            if cfg!(windows) { "bitblt" } else { "cg" },
            screens
                .iter()
                .map(|screen| format!("{}x{}", screen.width, screen.height))
                .collect::<Vec<_>>()
                .join(",")
        ),
    );
    let encoded = Instant::now();
    let mut bmps = Vec::with_capacity(screens.len());
    for screen in &screens {
        bmps.push(crate::pixels::encode_bmp_bgra(
            &screen.bgra,
            screen.width,
            screen.height,
        )?);
    }
    let bmp_ms = encoded.elapsed().as_millis();
    let bytes: usize = bmps.iter().map(Vec::len).sum();
    capture_log(started, &format!("bmp ms={bmp_ms} bytes={bytes}"));
    let id = NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let ready = vec![false; screens.len()];
    let count = screens.len();
    *lock() = Some(Session {
        id,
        mode,
        screens,
        windows,
        bmps,
        ready,
        revealed: false,
        editing: None,
        started,
        menu_hide_ms,
        capture_ms,
        paint_ms: bmp_ms,
        method: if cfg!(windows) { "bitblt" } else { "cg" },
        bmp_ms,
    });
    arm_fast(app, id, count);
    // On macOS the frame takes a few hundred ms to reach the page (tens of MB
    // over IPC). Show the dimmed overlay now and let the frame land under it;
    // the page blanks itself before hiding, so no older capture shows.
    #[cfg(target_os = "macos")]
    if slots_ready(app, count) {
        reveal(app, id, true);
        return Ok(());
    }
    let waiter = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(FORCE_REVEAL);
        reveal(&waiter, id, true);
    });
    Ok(())
}

fn monitor_hint<R: Runtime>(app: &AppHandle<R>) -> Result<Vec<MonitorInput>, String> {
    let monitors = app
        .available_monitors()
        .map_err(|err| format!("没有找到显示器：{err}"))?;
    Ok(monitors
        .iter()
        .map(|monitor| MonitorInput {
            x: monitor.position().x,
            y: monitor.position().y,
            width: monitor.size().width,
            height: monitor.size().height,
            scale: monitor.scale_factor(),
            name: monitor.name().cloned().unwrap_or_default(),
        })
        .collect())
}

/// 重新识别当前区域: OCR the last region again, from a fresh capture and with
/// no overlay.
pub(crate) fn reread<R: Runtime>(app: &AppHandle<R>, region: crate::ocr_panel::Region) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    if !crate::screenshot::has_capture_access() {
        app.run_on_main_thread(crate::screenshot::prompt_capture_access)
            .map_err(|err| err.to_string())?;
        return Ok(());
    }
    let started = Instant::now();
    let screens = crate::screenshot::capture_screens(&monitor_hint(app)?)?;
    let screen = screens
        .into_iter()
        .find(|screen| region.on(screen))
        .ok_or_else(|| "上次识别的显示器已经不在了，请重新截图".to_string())?;
    capture_log(started, &format!("reread {}x{}", region.rect.width, region.rect.height));
    deliver(app, ShotMode::Copy, screen, region.rect)
}

fn arm_fast<R: Runtime>(app: &AppHandle<R>, id: u64, count: usize) {
    if slots_ready(app, count) {
        if let Err(err) = arm(app, id) {
            eprintln!("[tip] 截图浮层: {err}");
        }
        return;
    }
    let opener = app.clone();
    let _ = app.run_on_main_thread(move || arm_later(opener, id));
}

fn slots_ready<R: Runtime>(app: &AppHandle<R>, count: usize) -> bool {
    (0..count).all(|index| app.get_webview_window(&slot_label(index)).is_some())
}

fn arm_later<R: Runtime>(app: AppHandle<R>, id: u64) {
    #[cfg(windows)]
    {
        std::thread::spawn(move || {
            if let Err(err) = arm(&app, id) {
                eprintln!("[tip] 截图浮层: {err}");
            }
        });
    }
    #[cfg(not(windows))]
    {
        if let Err(err) = arm(&app, id) {
            eprintln!("[tip] 截图浮层: {err}");
        }
    }
}

fn arm<R: Runtime>(app: &AppHandle<R>, id: u64) -> Result<(), String> {
    let geoms: Vec<MonitorPx> = {
        let guard = lock();
        let Some(session) = guard.as_ref() else {
            return Ok(());
        };
        if session.id != id {
            return Ok(());
        }
        session
            .screens
            .iter()
            .map(|screen| MonitorPx {
                x: screen.origin_x,
                y: screen.origin_y,
                width: screen.width,
                height: screen.height,
                scale: screen.scale,
            })
            .collect()
    };
    ensure_slots(app, &geoms)?;
    hide_from(app, geoms.len());
    for (index, geom) in geoms.iter().enumerate() {
        if !session_is(id) {
            return Ok(());
        }
        let Some(window) = app.get_webview_window(&slot_label(index)) else {
            continue;
        };
        conceal(&window);
        // Size before position: macOS resizes about the bottom-left corner,
        // so a resize after placing would move the top edge.
        if let Err(err) = window.set_size(PhysicalSize::new(geom.width, geom.height)) {
            eprintln!("[tip] overlay size: {err}");
        }
        if let Err(err) = window.set_position(PhysicalPosition::new(geom.x, geom.y)) {
            eprintln!("[tip] overlay position: {err}");
        }
        if let Some(payload) = arm_payload(id, index) {
            let _ = window.emit("tip:overlay-arm", payload);
        }
    }
    Ok(())
}

fn ensure_slots<R: Runtime>(app: &AppHandle<R>, geoms: &[MonitorPx]) -> Result<(), String> {
    let _guard = SLOT_BUILD.lock().unwrap_or_else(|err| err.into_inner());
    for (index, geom) in geoms.iter().enumerate() {
        let label = slot_label(index);
        if let Some(window) = app.get_webview_window(&label) {
            crate::window::suppress_window_transitions(&window);
            let _ = window.set_size(PhysicalSize::new(geom.width, geom.height));
            let _ = window.set_position(PhysicalPosition::new(geom.x, geom.y));
            continue;
        }
        let window =
            WebviewWindowBuilder::new(app, &label, WebviewUrl::App("index.html?overlay=1".into()))
                .title("截图")
                .decorations(false)
                .transparent(true)
                .shadow(false)
                .always_on_top(true)
                .skip_taskbar(true)
                .resizable(false)
                .visible(false)
                .focused(false)
                // A press on another monitor's overlay starts the drag instead
                // of only making that window key.
                .accept_first_mouse(true)
                .background_color(tauri::utils::config::Color(0, 0, 0, 0))
                .inner_size(800.0, 600.0)
                .build()
                .map_err(|err| err.to_string())?;
        crate::window::suppress_window_transitions(&window);
        #[cfg(target_os = "macos")]
        crate::window::render_at_display_rate(&window);
        let window_for_close = window.clone();
        window.on_window_event(move |event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                conceal(&window_for_close);
            }
        });
        let _ = window.set_size(PhysicalSize::new(geom.width, geom.height));
        let _ = window.set_position(PhysicalPosition::new(geom.x, geom.y));
        conceal(&window);
    }
    Ok(())
}

pub(crate) fn slot_label(index: usize) -> String {
    format!("overlay-{index}")
}

/// `%APPDATA%\app.tip.translate\logs\capture.log` on Windows.
pub fn capture_log_file(appdata: &std::path::Path) -> std::path::PathBuf {
    appdata
        .join("app.tip.translate")
        .join("logs")
        .join("capture.log")
}

pub(crate) fn capture_log(started: Instant, message: &str) {
    let line = format!("+{}ms {message}", started.elapsed().as_millis());
    eprintln!("[tip] capture {line}");
    #[cfg(windows)]
    append_capture_log(&line);
}

/// A line in `capture.log` that is not part of a screenshot.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn log_note(message: &str) {
    eprintln!("[tip] {message}");
    #[cfg(windows)]
    append_capture_log(message);
}

#[cfg(windows)]
fn append_capture_log(line: &str) {
    use std::fs::OpenOptions;
    use std::io::Write;

    let Ok(appdata) = std::env::var("APPDATA") else {
        return;
    };
    let path = capture_log_file(std::path::Path::new(&appdata));
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(meta) = std::fs::metadata(&path) {
        if meta.len() > 1_000_000 {
            let _ = std::fs::rename(&path, path.with_extension("log.1"));
        }
    }
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(file, "{} {line}", crate::clipboard::utc_stamp());
    }
}

fn session_is(id: u64) -> bool {
    lock().as_ref().is_some_and(|session| session.id == id)
}

fn focus_index(screens: &[FrozenScreen]) -> usize {
    let Some(point) = cursor_for(screens) else {
        return 0;
    };
    screens
        .iter()
        .position(|screen| {
            contains_physical(
                MonitorPx {
                    x: screen.origin_x,
                    y: screen.origin_y,
                    width: screen.width,
                    height: screen.height,
                    scale: screen.scale,
                },
                point.0,
                point.1,
            )
        })
        .unwrap_or(0)
}

fn cursor_for(screens: &[FrozenScreen]) -> Option<(i32, i32)> {
    #[cfg(windows)]
    {
        let _ = screens;
        return crate::screenshot::cursor_physical();
    }
    #[cfg(target_os = "macos")]
    {
        let (x, y) = crate::screenshot::cursor_point()?;
        for screen in screens {
            let scale = crate::geom::sane_scale(screen.scale);
            let left = screen.origin_x as f64 / scale;
            let top = screen.origin_y as f64 / scale;
            let right = left + screen.width as f64 / scale;
            let bottom = top + screen.height as f64 / scale;
            if x >= left && y >= top && x < right && y < bottom {
                let px = screen.origin_x + ((x - left) * scale).round() as i32;
                let py = screen.origin_y + ((y - top) * scale).round() as i32;
                return Some((px, py));
            }
        }
        None
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = screens;
        None
    }
}

pub fn cancel<R: Runtime>(app: &AppHandle<R>) {
    *lock() = None;
    #[cfg(target_os = "macos")]
    crate::annotate_mac::reset();
    hide_from(app, 0);
    #[cfg(windows)]
    crate::native_overlay::dismiss(true);
}

fn hide_from<R: Runtime>(app: &AppHandle<R>, start: usize) {
    for index in start..16 {
        if let Some(window) = app.get_webview_window(&slot_label(index)) {
            conceal(&window);
        }
    }
}

/// Hide with DWM transitions forced off. A normal `ShowWindow(SW_HIDE)` scales
/// the frozen frame down, which reads as the screenshot shrinking into the panel.
fn conceal<R: Runtime>(window: &tauri::WebviewWindow<R>) {
    crate::window::suppress_window_transitions(window);
    let _ = window.hide();
}

fn reveal<R: Runtime>(app: &AppHandle<R>, id: u64, force: bool) {
    let (focus, count) = {
        let mut guard = lock();
        let Some(session) = guard.as_mut() else {
            return;
        };
        if session.id != id || session.revealed {
            return;
        }
        if !force && session.ready.iter().any(|ready| !*ready) {
            return;
        }
        session.revealed = true;
        let focus = focus_index(&session.screens);
        let elapsed = session.started.elapsed().as_millis();
        capture_log(
            session.started,
            &format!(
                "show hotkey_to_visible_ms={elapsed} capture_ms={} menu_hide_ms={} paint_ms={} method={} surface=webview bmp_ms={} force={force}",
                session.capture_ms,
                session.menu_hide_ms,
                session.paint_ms,
                session.method,
                session.bmp_ms
            ),
        );
        (focus, session.screens.len())
    };
    for index in 0..count {
        if let Some(window) = app.get_webview_window(&slot_label(index)) {
            crate::window::suppress_window_transitions(&window);
            let _ = window.show();
        }
    }
    if let Some(window) = app.get_webview_window(&slot_label(focus)) {
        let _ = window.set_focus();
    }
    #[cfg(target_os = "macos")]
    follow_cursor(app.clone(), id, focus);
}

/// A drag keeps its window even when the cursor crosses to another monitor.
#[cfg(target_os = "macos")]
fn mouse_held() -> bool {
    use objc::{class, msg_send, sel, sel_impl};
    let buttons: usize = unsafe { msg_send![class!(NSEvent), pressedMouseButtons] };
    buttons != 0
}

/// WebKit sends mouse moves only to the key window, so the overlay on another
/// monitor showed no crosshair or loupe until clicked. Keep the overlay under
/// the cursor key while the session lasts.
#[cfg(target_os = "macos")]
fn follow_cursor<R: Runtime>(app: AppHandle<R>, id: u64, mut focused: usize) {
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_millis(40));
            // The editor keeps the keyboard wherever the cursor goes.
            let index = {
                let guard = lock();
                match guard.as_ref() {
                    Some(session) if session.id == id => {
                        session.editing.is_none().then(|| focus_index(&session.screens))
                    }
                    _ => return,
                }
            };
            let Some(index) = index else {
                continue;
            };
            if index == focused || mouse_held() {
                continue;
            }
            focused = index;
            if let Some(window) = app.get_webview_window(&slot_label(index)) {
                let _ = window.set_focus();
            }
        }
    });
}

/// Marks one monitor as the editor. Its size and scale, or `None` when the
/// capture is gone.
#[cfg(target_os = "macos")]
pub(crate) fn begin_edit(nonce: u64, index: usize) -> Option<(u32, u32, f64)> {
    let mut guard = lock();
    let session = guard.as_mut().filter(|session| session.id == nonce)?;
    let screen = session.screens.get(index)?;
    let geom = (screen.width, screen.height, screen.scale);
    session.editing = Some(index);
    Some(geom)
}

/// The edited monitor's frame, while the editor is still open.
#[cfg(target_os = "macos")]
pub(crate) fn with_edit_screen<T>(nonce: u64, body: impl FnOnce(&FrozenScreen) -> T) -> Option<T> {
    let guard = lock();
    let session = guard.as_ref().filter(|session| session.id == nonce)?;
    let screen = session.screens.get(session.editing?)?;
    Some(body(screen))
}

/// Closes the editor and every overlay, handing back the edited frame.
#[cfg(target_os = "macos")]
pub(crate) fn end_edit<R: Runtime>(app: &AppHandle<R>, nonce: u64) -> Option<FrozenScreen> {
    let screen = {
        let mut guard = lock();
        if guard.as_ref().is_none_or(|session| session.id != nonce) {
            return None;
        }
        let session = guard.take()?;
        let index = session.editing?;
        session.screens.into_iter().nth(index)
    };
    crate::annotate_mac::reset();
    hide_from(app, 0);
    screen
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OverlayArm {
    nonce: u64,
    index: usize,
    width: u32,
    height: u32,
    scale: f64,
    origin_x: i32,
    origin_y: i32,
    /// `translate`, `copy`, `inplace`, or `annotate`.
    mode: String,
    /// 截图 only: windows to highlight, front to back, as `[x, y, w, h]` in
    /// bitmap pixels.
    windows: Vec<[u32; 4]>,
}

fn mode_name(mode: ShotMode) -> String {
    match mode {
        ShotMode::Copy => "copy".into(),
        ShotMode::InPlace => "inplace".into(),
        ShotMode::Translate => "translate".into(),
        ShotMode::Annotate => "annotate".into(),
        ShotMode::Record => "record".into(),
    }
}

fn arm_payload(id: u64, index: usize) -> Option<OverlayArm> {
    let guard = lock();
    let session = guard.as_ref()?;
    if session.id != id {
        return None;
    }
    let screen = session.screens.get(index)?;
    Some(OverlayArm {
        nonce: session.id,
        index,
        width: screen.width,
        height: screen.height,
        scale: screen.scale,
        origin_x: screen.origin_x,
        origin_y: screen.origin_y,
        mode: mode_name(session.mode),
        windows: session
            .windows
            .get(index)
            .map(|rects| rects.iter().map(|rect| [rect.x, rect.y, rect.width, rect.height]).collect())
            .unwrap_or_default(),
    })
}

#[tauri::command]
pub fn begin_screenshot(app: AppHandle, mode: String) -> Result<(), String> {
    let mode = match mode.as_str() {
        "copy" => ShotMode::Copy,
        "inplace" => ShotMode::InPlace,
        "annotate" => ShotMode::Annotate,
        "record" => ShotMode::Record,
        _ => ShotMode::Translate,
    };
    begin(&app, mode)
}

#[tauri::command]
pub fn editor_key_debug(key: String, code: String, ctrl: bool, shift: bool, alt: bool, repeat: bool) {
    #[cfg(windows)]
    crate::native_overlay::note_webview_key(&key, &code, ctrl, shift, alt, repeat);
    #[cfg(not(windows))]
    let _ = (key, code, ctrl, shift, alt, repeat);
}

#[tauri::command]
pub fn cancel_screenshot(app: AppHandle) -> Result<(), String> {
    cancel(&app);
    Ok(())
}

/// Ctrl/⌘+C while aiming: the colour under the crosshair goes to the
/// clipboard and the capture closes.
#[tauri::command]
pub fn shot_copy_color(app: AppHandle, hex: String) -> Result<(), String> {
    crate::clipboard::write_text(&hex)?;
    cancel(&app);
    crate::window::show_toast(&app, format!("已复制颜色值 {hex}"), None);
    Ok(())
}

#[tauri::command]
pub fn overlay_arm(index: usize) -> Option<OverlayArm> {
    let id = lock().as_ref()?.id;
    arm_payload(id, index)
}

#[tauri::command]
pub fn overlay_bmp(index: usize, nonce: u64) -> Result<tauri::ipc::Response, String> {
    let guard = lock();
    let session = guard.as_ref().ok_or_else(|| "截图已经取消".to_string())?;
    if session.id != nonce {
        return Err("截图已经取消".into());
    }
    let bmp = session
        .bmps
        .get(index)
        .ok_or_else(|| "没有这块屏幕".to_string())?;
    Ok(tauri::ipc::Response::new(bmp.clone()))
}

/// A timing the overlay page measured, such as its frame rate while aiming.
#[tauri::command]
pub fn overlay_note(index: usize, message: String) {
    log_note(&format!("overlay-{index} {message}"));
}

#[tauri::command]
pub fn overlay_ready(app: AppHandle, index: usize, nonce: u64) -> Result<(), String> {
    {
        let mut guard = lock();
        let Some(session) = guard.as_mut() else {
            return Ok(());
        };
        if session.id != nonce {
            return Ok(());
        }
        if let Some(flag) = session.ready.get_mut(index) {
            *flag = true;
        }
        capture_log(
            session.started,
            &format!(
                "overlay_ready index={index} ms={}",
                session.started.elapsed().as_millis()
            ),
        );
    }
    reveal(&app, nonce, false);
    Ok(())
}

#[tauri::command]
pub fn complete_screenshot(
    app: AppHandle,
    index: usize,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    view_width: f64,
    view_height: f64,
    action: String,
) -> Result<(), String> {
    let (mode, screen) = {
        let mut guard = lock();
        let session = guard.take().ok_or_else(|| "截图已经取消".to_string())?;
        let mode = match action.as_str() {
            "copy" => ShotMode::Copy,
            "inplace" => ShotMode::InPlace,
            "translate" => ShotMode::Translate,
            "annotate" => ShotMode::Annotate,
            "record" => ShotMode::Record,
            _ => session.mode,
        };
        let Some(screen) = session.screens.into_iter().nth(index) else {
            drop(guard);
            hide_from(&app, 0);
            return Ok(());
        };
        (mode, screen)
    };
    hide_from(&app, 0);
    #[cfg(windows)]
    crate::native_overlay::dismiss(false);
    let Some(rect) = map_css_rect(
        crate::geom::LogicalRect {
            x,
            y,
            width,
            height,
        },
        view_width,
        view_height,
        screen.width,
        screen.height,
    ) else {
        return Ok(());
    };
    if !selection_is_usable(rect) || mode == ShotMode::Annotate {
        return Ok(());
    }
    deliver(&app, mode, screen, rect)
}

pub(crate) fn deliver<R: Runtime>(
    app: &AppHandle<R>,
    mode: ShotMode,
    screen: FrozenScreen,
    rect: PxRect,
) -> Result<(), String> {
    if !selection_is_usable(rect) || mode == ShotMode::Annotate {
        return Ok(());
    }
    if mode == ShotMode::Record {
        if crate::window::pass_gate(app, false).is_err() {
            return Ok(());
        }
        #[cfg(any(windows, target_os = "macos"))]
        {
            // Leave the overlay's mouse-up handler first; windows for the
            // recording are created from the event loop.
            let monitor = monitor_for(app, &screen);
            let at = toast_at(&screen, rect);
            let handle = app.clone();
            app.run_on_main_thread(move || {
                if let Err(err) = crate::recorder::start(&handle, monitor, rect) {
                    crate::window::show_toast(&handle, err, at);
                }
            })
            .map_err(|err| err.to_string())?;
        }
        return Ok(());
    }
    let cropped =
        match crate::pixels::crop_bgra_as_rgba(&screen.bgra, screen.width, screen.height, rect) {
            Ok(cropped) => cropped,
            Err(err) => {
                crate::window::show_toast(&app, err.clone(), toast_at(&screen, rect));
                return Err(err);
            }
        };
    let config = load_config(&app);
    let dirs = runtime_dirs(&app);
    let width = rect.width;
    let height = rect.height;
    if mode == ShotMode::InPlace {
        crate::inplace::start(
            &app,
            screen.origin_x,
            screen.origin_y,
            screen.scale,
            rect,
            cropped,
        );
        return Ok(());
    }
    if mode == ShotMode::Copy {
        crate::ocr_panel::remember_region(&screen, rect);
    }
    let app_for_ocr = app.clone();
    std::thread::spawn(move || {
        let recognized = match crate::ocr::recognize_capture(
            &cropped,
            width,
            height,
            &config.ocr_language,
            &config.ocr_engine,
            &dirs,
        ) {
            Ok(recognized) => recognized,
            Err(err) => {
                crate::window::show_toast(&app_for_ocr, err, toast_at(&screen, rect));
                return;
            }
        };
        if let Some(notice) = recognized.notice {
            crate::window::show_toast(&app_for_ocr, notice, toast_at(&screen, rect));
        }
        let text = recognized.text.trim().to_string();
        if text.is_empty() {
            crate::window::show_toast(&app_for_ocr, "没有识别到文字", toast_at(&screen, rect));
            return;
        }
        eprintln!("[tip] ocr chars={}", text.chars().count());
        present(&app_for_ocr, mode, &config, text, &screen, rect);
    });
    Ok(())
}

/// Monitor area for a frozen screen, with its work area for placing the bar.
#[cfg(any(windows, target_os = "macos"))]
pub(crate) fn monitor_for<R: Runtime>(app: &AppHandle<R>, screen: &FrozenScreen) -> crate::board::Area {
    let fallback = crate::board::Area {
        x: screen.origin_x,
        y: screen.origin_y,
        width: screen.width,
        height: screen.height,
        scale: screen.scale,
        work_bottom: screen.origin_y + screen.height as i32,
    };
    app.available_monitors()
        .ok()
        .and_then(|monitors| {
            monitors
                .iter()
                .find(|monitor| monitor.position().x == screen.origin_x && monitor.position().y == screen.origin_y)
                .map(crate::board::area_of)
        })
        .unwrap_or(fallback)
}

fn runtime_dirs<R: Runtime>(app: &AppHandle<R>) -> Vec<std::path::PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(dir) = app.path().resource_dir() {
        dirs.push(dir);
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            dirs.push(parent.to_path_buf());
        }
    }
    dirs
}

fn present<R: Runtime>(
    app: &AppHandle<R>,
    mode: ShotMode,
    config: &crate::config::AppConfig,
    text: String,
    screen: &FrozenScreen,
    rect: PxRect,
) {
    if config.ocr_auto_copy {
        if let Err(err) = crate::clipboard::write_text(&text) {
            crate::window::show_toast(app, err, toast_at(screen, rect));
        }
    }
    let monitor = MonitorPx {
        x: screen.origin_x,
        y: screen.origin_y,
        width: screen.width,
        height: screen.height,
        scale: screen.scale,
    };
    let scale = crate::geom::sane_scale(screen.scale);
    // 截图 OCR shows the text to check and edit before it is copied.
    if mode == ShotMode::Copy {
        let (logical_x, logical_y) = place_panel_near(monitor, rect, 520.0, 420.0, 12.0);
        let at = ((logical_x * scale).round() as i32, (logical_y * scale).round() as i32);
        if let Err(err) = crate::ocr_panel::show(app, text, Some(at)) {
            eprintln!("[tip] 打开识别结果: {err}");
        }
        return;
    }
    let (logical_x, logical_y) = place_panel_near(monitor, rect, 440.0, 420.0, 12.0);
    let px = (logical_x * scale).round() as i32;
    let py = (logical_y * scale).round() as i32;
    let auto =
        crate::hotkey::should_auto_translate(config.auto_translate_on_selection, &text, "ocr");
    if let Err(err) = crate::window::show_translate_at(app, text, "ocr", auto, Some((px, py))) {
        eprintln!("[tip] 打开翻译面板: {err}");
    }
}

fn toast_at(screen: &FrozenScreen, rect: PxRect) -> Option<(i32, i32)> {
    let scale = crate::geom::sane_scale(screen.scale);
    let toast_w = (320.0 * scale).round() as i32;
    let toast_h = (64.0 * scale).round() as i32;
    let sel_x = screen.origin_x + rect.x as i32;
    let sel_bottom = screen.origin_y + rect.y as i32 + rect.height as i32;
    let mut x = sel_x + (rect.width as i32 - toast_w) / 2;
    let mut y = sel_bottom + (12.0 * scale).round() as i32;
    let right = screen.origin_x.saturating_add(screen.width as i32);
    let bottom = screen.origin_y.saturating_add(screen.height as i32);
    if x < screen.origin_x {
        x = screen.origin_x + 16;
    }
    if x + toast_w > right {
        x = right - toast_w - 16;
    }
    if y + toast_h > bottom {
        y = screen.origin_y + rect.y as i32 - toast_h - 12;
    }
    if y < screen.origin_y {
        y = screen.origin_y + 16;
    }
    Some((x, y))
}

fn load_config<R: Runtime>(app: &AppHandle<R>) -> crate::config::AppConfig {
    let Ok(dir) = app.path().app_config_dir() else {
        return crate::config::AppConfig::default();
    };
    crate::config::load_from(&dir.join("config.json")).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::capture_log_file;

    #[test]
    fn capture_log_is_under_the_app_data_directory() {
        let path = capture_log_file(std::path::Path::new("appdata"));
        let parts: Vec<_> = path
            .components()
            .map(|part| part.as_os_str().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            parts,
            ["appdata", "app.tip.translate", "logs", "capture.log"]
        );
    }
}
