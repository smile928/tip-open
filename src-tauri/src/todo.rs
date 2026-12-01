//! 待办: a to-do panel at the right edge of the screen.
//!
//! One borderless webview (`todo`), created on first use and then reused. It
//! opens on the monitor under the cursor, full work-area height, against the
//! right edge; the page slides it out when it closes. Unpinned, it closes when
//! it loses focus, like a menu-bar popover. Pinned, it stays on top until it
//! is closed.
//!
//! Items, projects, and panel preferences live in `todos.json` next to
//! `config.json`. The page owns the logic (quick-add parsing, repeats, the
//! views); this side only validates, stores, and places the window.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::{
    AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, Runtime, WebviewUrl,
    WebviewWindowBuilder, WindowEvent,
};

pub const LABEL: &str = "todo";
/// Logical pixels between the panel and the work-area edges.
const MARGIN: f64 = 8.0;
const MIN_WIDTH: f64 = 340.0;
const MAX_WIDTH: f64 = 760.0;
const MAX_ITEMS: usize = 5000;
const STATUSES: [&str; 3] = ["todo", "waiting", "done"];
const REPEATS: [&str; 5] = ["none", "daily", "weekdays", "weekly", "monthly"];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Todo {
    pub id: String,
    pub title: String,
    pub notes: String,
    pub project: String,
    /// 0 none, 1 low, 2 medium, 3 high.
    pub priority: u8,
    /// `todo`, `waiting`, or `done`.
    pub status: String,
    /// Who the item is with, from `@name`.
    pub person: String,
    /// `YYYY-MM-DD` or empty. The gantt bar starts here.
    pub start: String,
    /// `YYYY-MM-DD` or empty.
    pub due: String,
    /// `HH:MM` or empty.
    pub due_time: String,
    /// `none`, `daily`, `weekdays`, `weekly`, or `monthly`.
    pub repeat: String,
    /// Unix milliseconds.
    pub created_at: u64,
    pub done_at: u64,
    pub waiting_since: u64,
    /// Manual order within the list.
    pub order: f64,
    /// Unix milliseconds of the last edit. A newer value wins across devices.
    pub updated_at: u64,
    /// Non-zero means the item was deleted and must stay in the file.
    pub deleted_at: u64,
}

impl Default for Todo {
    fn default() -> Self {
        Self {
            id: String::new(),
            title: String::new(),
            notes: String::new(),
            project: String::new(),
            priority: 0,
            status: STATUSES[0].into(),
            person: String::new(),
            start: String::new(),
            due: String::new(),
            due_time: String::new(),
            repeat: REPEATS[0].into(),
            created_at: 0,
            done_at: 0,
            waiting_since: 0,
            order: 0.0,
            updated_at: 0,
            deleted_at: 0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Project {
    pub name: String,
    pub color: String,
    pub updated_at: u64,
    pub deleted_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct TodoPrefs {
    /// Stays on top and does not slide away on blur.
    pub pinned: bool,
    /// Panel width in logical pixels.
    pub width: f64,
    /// `today`, `list`, or `gantt`.
    pub view: String,
    /// List view: `due`, `project`, `priority`, or `status`.
    pub group_by: String,
    /// List view: `due`, `priority`, `created`, or `manual`.
    pub sort_by: String,
    /// 1 Monday, 0 Sunday.
    pub week_start: u8,
    /// `HH:MM`; the header counts down to it.
    pub off_work: String,
    pub show_done: bool,
    /// 7 or 14.
    pub gantt_days: u8,
    /// Unix milliseconds. A newer value wins across devices.
    pub updated_at: u64,
}

impl Default for TodoPrefs {
    fn default() -> Self {
        Self {
            pinned: false,
            width: 380.0,
            view: "today".into(),
            group_by: "due".into(),
            sort_by: "due".into(),
            week_start: 1,
            off_work: "18:00".into(),
            show_done: true,
            gantt_days: 7,
            updated_at: 0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct TodoStore {
    pub items: Vec<Todo>,
    pub projects: Vec<Project>,
    pub prefs: TodoPrefs,
}

static STORE: Mutex<Option<TodoStore>> = Mutex::new(None);
/// Bumped on every change; a delayed save only writes if it is still current.
static DIRTY: AtomicU64 = AtomicU64::new(0);
/// A cloud apply writes the file without counting as a local edit.
static QUIET: AtomicBool = AtomicBool::new(false);
/// The page is showing (or sliding in); cleared when it asks to hide.
static OPEN: AtomicBool = AtomicBool::new(false);
/// Bumped on each open so a stale blur check does nothing.
static OPENED: AtomicU64 = AtomicU64::new(0);

fn file<R: Runtime>(app: &AppHandle<R>) -> Option<std::path::PathBuf> {
    app.path().app_config_dir().ok().map(|dir| dir.join("todos.json"))
}

fn is_date(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes.iter().enumerate().all(|(i, b)| i == 4 || i == 7 || b.is_ascii_digit())
}

fn is_time(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 5 && bytes[2] == b':' && bytes.iter().enumerate().all(|(i, b)| i == 2 || b.is_ascii_digit())
}

/// Drop what cannot be shown and fix fields the page would trip on.
pub fn sanitize(mut store: TodoStore) -> TodoStore {
    store.items.retain(|item| !item.id.trim().is_empty());
    store.items.truncate(MAX_ITEMS);
    for item in &mut store.items {
        if !STATUSES.contains(&item.status.as_str()) {
            item.status = STATUSES[0].into();
        }
        if !REPEATS.contains(&item.repeat.as_str()) {
            item.repeat = REPEATS[0].into();
        }
        item.priority = item.priority.min(3);
        if !item.start.is_empty() && !is_date(&item.start) {
            item.start.clear();
        }
        if !item.due.is_empty() && !is_date(&item.due) {
            item.due.clear();
        }
        if !item.due_time.is_empty() && !is_time(&item.due_time) {
            item.due_time.clear();
        }
        if !item.order.is_finite() {
            item.order = 0.0;
        }
    }
    store.projects.retain(|project| !project.name.trim().is_empty());
    let prefs = &mut store.prefs;
    if !prefs.width.is_finite() {
        prefs.width = TodoPrefs::default().width;
    }
    prefs.width = prefs.width.clamp(MIN_WIDTH, MAX_WIDTH);
    if !matches!(prefs.view.as_str(), "today" | "list" | "gantt") {
        prefs.view = "today".into();
    }
    if !matches!(prefs.group_by.as_str(), "due" | "project" | "priority" | "status") {
        prefs.group_by = "due".into();
    }
    if !matches!(prefs.sort_by.as_str(), "due" | "priority" | "created" | "manual") {
        prefs.sort_by = "due".into();
    }
    if prefs.week_start > 1 {
        prefs.week_start = 1;
    }
    if !is_time(&prefs.off_work) {
        prefs.off_work = "18:00".into();
    }
    if !matches!(prefs.gantt_days, 7 | 14) {
        prefs.gantt_days = 7;
    }
    store
}

pub fn parse(body: &str) -> TodoStore {
    sanitize(serde_json::from_str::<TodoStore>(body).unwrap_or_default())
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_millis() as u64)
        .unwrap_or(0)
}

fn same_item(left: &Todo, right: &Todo) -> bool {
    left.title == right.title
        && left.notes == right.notes
        && left.project == right.project
        && left.priority == right.priority
        && left.status == right.status
        && left.person == right.person
        && left.start == right.start
        && left.due == right.due
        && left.due_time == right.due_time
        && left.repeat == right.repeat
        && left.created_at == right.created_at
        && left.done_at == right.done_at
        && left.waiting_since == right.waiting_since
        && left.order.to_bits() == right.order.to_bits()
}

/// The page never sees deleted rows. A save of the visible list turns a
/// missing row into a tombstone, and a real edit gets a new clock. An
/// unchanged row keeps the clock it already had.
fn reconcile(current: &TodoStore, incoming: &TodoStore) -> TodoStore {
    let now = now_ms();
    let mut items = Vec::new();
    for item in &incoming.items {
        if item.id.trim().is_empty() {
            continue;
        }
        if let Some(old) = current.items.iter().find(|old| old.id == item.id) {
            if old.deleted_at == 0 && same_item(old, item) {
                items.push(old.clone());
                continue;
            }
        }
        let mut next = item.clone();
        next.deleted_at = 0;
        next.updated_at = now;
        items.push(next);
    }
    for old in &current.items {
        if old.id.trim().is_empty() || items.iter().any(|item| item.id == old.id) {
            continue;
        }
        if old.deleted_at > 0 {
            items.push(old.clone());
            continue;
        }
        let mut tomb = old.clone();
        tomb.deleted_at = now;
        tomb.updated_at = now;
        items.push(tomb);
    }
    let mut projects = Vec::new();
    for project in &incoming.projects {
        if project.name.trim().is_empty() {
            continue;
        }
        if let Some(old) = current.projects.iter().find(|old| old.name == project.name) {
            if old.deleted_at == 0 && old.color == project.color {
                projects.push(old.clone());
                continue;
            }
        }
        let mut next = project.clone();
        next.deleted_at = 0;
        next.updated_at = now;
        projects.push(next);
    }
    for old in &current.projects {
        if old.name.trim().is_empty() || projects.iter().any(|project| project.name == old.name) {
            continue;
        }
        if old.deleted_at > 0 {
            projects.push(old.clone());
            continue;
        }
        let mut tomb = old.clone();
        tomb.deleted_at = now;
        tomb.updated_at = now;
        projects.push(tomb);
    }
    let prefs = if same_prefs(&current.prefs, &incoming.prefs) {
        current.prefs.clone()
    } else {
        let mut prefs = incoming.prefs.clone();
        prefs.updated_at = now;
        prefs
    };
    TodoStore { items, projects, prefs }
}

fn same_prefs(left: &TodoPrefs, right: &TodoPrefs) -> bool {
    left.pinned == right.pinned
        && left.width.to_bits() == right.width.to_bits()
        && left.view == right.view
        && left.group_by == right.group_by
        && left.sort_by == right.sort_by
        && left.week_start == right.week_start
        && left.off_work == right.off_work
        && left.show_done == right.show_done
        && left.gantt_days == right.gantt_days
}

fn visible(store: &TodoStore) -> TodoStore {
    let mut shown = store.clone();
    shown.items.retain(|item| item.deleted_at == 0);
    shown.projects.retain(|project| project.deleted_at == 0);
    shown
}

fn with_store<T, R: Runtime>(app: &AppHandle<R>, f: impl FnOnce(&mut TodoStore) -> T) -> T {
    let mut guard = STORE.lock().unwrap_or_else(|err| err.into_inner());
    let store = guard.get_or_insert_with(|| {
        file(app)
            .and_then(|path| std::fs::read_to_string(path).ok())
            .map(|body| parse(&body))
            .unwrap_or_default()
    });
    f(store)
}

fn save_now<R: Runtime>(app: &AppHandle<R>) {
    let Some(path) = file(app) else {
        return;
    };
    let Ok(body) = with_store(app, |store| serde_json::to_string_pretty(store)) else {
        return;
    };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, body).is_ok() && std::fs::rename(&tmp, &path).is_ok() && !QUIET.load(Ordering::SeqCst)
    {
        crate::sync::todo_changed(app);
    }
}

/// The todo JSON currently stored, for encryption before upload.
pub fn export_body<R: Runtime>(app: &AppHandle<R>) -> String {
    with_store(app, |store| serde_json::to_string(store).unwrap_or_else(|_| "{}".into()))
}

/// Replace todos from a decrypted snapshot. The open panel reloads itself.
pub fn replace_body<R: Runtime>(app: &AppHandle<R>, body: &str) -> Result<(), String> {
    let clean = parse(body);
    QUIET.store(true, Ordering::SeqCst);
    with_store(app, |store| *store = clean);
    save_now(app);
    QUIET.store(false, Ordering::SeqCst);
    let _ = app.emit("tip:todos-reload", ());
    Ok(())
}

/// Coalesce bursts (typing, dragging a bar) into one write.
fn save_later<R: Runtime>(app: &AppHandle<R>) {
    let generation = DIRTY.fetch_add(1, Ordering::SeqCst) + 1;
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(400));
        if DIRTY.load(Ordering::SeqCst) == generation {
            save_now(&app);
        }
    });
}

/// Build the hidden panel shortly after startup, so the first open does not
/// wait for a webview to be created and its page to load.
pub fn prewarm<R: Runtime>(app: &AppHandle<R>) {
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(3));
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || {
            if handle.get_webview_window(LABEL).is_none() {
                if let Err(err) = build(&handle) {
                    eprintln!("[tip] 待办预热: {err}");
                }
            }
        });
    });
}

/// Open the panel, or slide it away when it is already open. Building a
/// webview inside a synchronous command or the tray handler deadlocks on
/// Windows (see `notes::create_later`), so the work is queued from a worker.
pub fn toggle_later<R: Runtime>(app: &AppHandle<R>) {
    let app = app.clone();
    std::thread::spawn(move || {
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || {
            if let Err(err) = toggle(&handle) {
                eprintln!("[tip] 待办: {err}");
                if !err.is_empty() {
                    crate::window::show_toast(&handle, err, None);
                }
            }
        });
    });
}

fn toggle<R: Runtime>(app: &AppHandle<R>) -> Result<(), String> {
    if let Some(window) = app.get_webview_window(LABEL) {
        if OPEN.load(Ordering::SeqCst) && window.is_visible().unwrap_or(false) {
            let _ = window.emit("tip:todo-close", ());
            return Ok(());
        }
    }
    crate::window::pass_gate(app, false)?;
    open(app)
}

fn open<R: Runtime>(app: &AppHandle<R>) -> Result<(), String> {
    let window = match app.get_webview_window(LABEL) {
        Some(window) => window,
        None => build(app)?,
    };
    let (cx, cy) = app
        .cursor_position()
        .map(|pos| (pos.x as i32, pos.y as i32))
        .unwrap_or((0, 0));
    let (work, scale) = crate::traymenu::monitor_work(app, cx, cy);
    let width_logical = with_store(app, |store| store.prefs.width);
    let margin = (MARGIN * scale).round() as i32;
    let width = (width_logical * scale).round() as u32;
    let height = work.height.saturating_sub(2 * margin as u32).max(200);
    let x = work.x + work.width as i32 - width as i32 - margin;
    let y = work.y + margin;
    let _ = window.set_size(PhysicalSize::new(width, height));
    let _ = window.set_position(PhysicalPosition::new(x, y));
    round_corners(&window, width, height, scale);
    OPEN.store(true, Ordering::SeqCst);
    OPENED.fetch_add(1, Ordering::SeqCst);
    // DWM forgets this between a hide and the next show, so set it each time.
    crate::window::suppress_window_transitions(&window);
    dwm_frame(&window, Some(false));
    set_shadow(&window, false);
    // Shown, a window first puts up an old frame of its page (a panel part
    // way through an earlier slide) for a frame or two before WebKit paints
    // a new one. Invisible until the page says its first frame is up.
    set_alpha(&window, 0.0);
    window.show().map_err(|err| err.to_string())?;
    // tao rewrites the window style on every show, caption included.
    strip_caption(&window);
    // Put the panel in place before asking for focus: focus can take a frame.
    let _ = window.emit("tip:todo-open", ());
    let _ = window.set_focus();
    // Should the page never say so, an invisible window must not stay over
    // the screen catching clicks.
    let opened = OPENED.load(Ordering::SeqCst);
    let handle = window.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(500));
        if OPENED.load(Ordering::SeqCst) == opened && OPEN.load(Ordering::SeqCst) {
            let window = handle.clone();
            let _ = handle.run_on_main_thread(move || set_alpha(&window, 1.0));
        }
    });
    Ok(())
}

fn build<R: Runtime>(app: &AppHandle<R>) -> Result<tauri::WebviewWindow<R>, String> {
    let window = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("index.html?window=todo".into()))
        .title("待办")
        .inner_size(380.0, 720.0)
        .decorations(false)
        .transparent(true)
        // macOS computes a window's shadow from its opaque pixels once and
        // keeps it while the page slides, so the stale shadow showed through
        // as a grey slab beside the moving panel and after it had gone. It is
        // switched on only while the panel sits still (`todo_shadow`). On
        // Windows the corner region clip would cut a DWM shadow off, so the
        // page's edge does it there.
        .shadow(false)
        .resizable(false)
        .skip_taskbar(true)
        .always_on_top(true)
        .visible_on_all_workspaces(true)
        .visible(false)
        .build()
        .map_err(|err| err.to_string())?;
    crate::window::suppress_window_transitions(&window);
    strip_caption(&window);
    dwm_frame(&window, None);
    let handle = app.clone();
    window.on_window_event(move |event| match event {
        // Unpinned, losing focus slides the panel away. The check waits a
        // moment so focus bouncing inside the window (or the tray click that
        // opened it) does not close it.
        WindowEvent::Focused(false) => {
            let opened = OPENED.load(Ordering::SeqCst);
            let app = handle.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(160));
                if OPENED.load(Ordering::SeqCst) != opened || !OPEN.load(Ordering::SeqCst) {
                    return;
                }
                if with_store(&app, |store| store.prefs.pinned) {
                    return;
                }
                let Some(window) = app.get_webview_window(LABEL) else {
                    return;
                };
                if window.is_focused().unwrap_or(false) {
                    return;
                }
                let _ = window.emit("tip:todo-close", ());
            });
        }
        WindowEvent::CloseRequested { api, .. } => {
            api.prevent_close();
            if let Some(window) = handle.get_webview_window(LABEL) {
                let _ = window.emit("tip:todo-close", ());
            }
        }
        _ => {}
    });
    Ok(window)
}

/// tao keeps `WS_CAPTION` on an undecorated window and hides the title bar
/// by shrinking the non-client area to nothing. DWM still has the bar: its
/// snapshot of the hidden window drew the caption (title, minimize, maximize,
/// close) at the top of the screen for about a second after the panel closed.
/// Dropping the style bits leaves nothing for DWM to draw. tao puts them back on each show and hide, so this runs after a show and just before a hide.
fn strip_caption<R: Runtime>(window: &tauri::WebviewWindow<R>) {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GWL_STYLE, GetWindowLongPtrW, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
            SWP_NOZORDER, SetWindowLongPtrW, SetWindowPos, WS_CAPTION, WS_MAXIMIZEBOX,
            WS_MINIMIZEBOX, WS_SYSMENU, WS_THICKFRAME,
        };
        let Ok(hwnd) = window.hwnd() else {
            return;
        };
        let hwnd = hwnd.0;
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
        let bars = (WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX | WS_THICKFRAME) as isize;
        if style & bars == 0 {
            return;
        }
        SetWindowLongPtrW(hwnd, GWL_STYLE, style & !bars);
        SetWindowPos(
            hwnd,
            std::ptr::null_mut(),
            0,
            0,
            0,
            0,
            SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
    #[cfg(not(windows))]
    let _ = window;
}

/// Ask DWM to stop drawing this window's frame (`DWMWA_NCRENDERING_POLICY` =
/// disabled), and to cloak or uncloak it. A cloaked window leaves the
/// composition at once, with no snapshot left behind.
fn dwm_frame<R: Runtime>(window: &tauri::WebviewWindow<R>, cloak: Option<bool>) {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::Graphics::Dwm::{
            DWMWA_CLOAK, DWMWA_NCRENDERING_POLICY, DwmSetWindowAttribute,
        };
        let Ok(hwnd) = window.hwnd() else {
            return;
        };
        let set = |attr: i32, value: i32| {
            DwmSetWindowAttribute(
                hwnd.0,
                attr as u32,
                (&value as *const i32).cast(),
                std::mem::size_of::<i32>() as u32,
            );
        };
        // DWMNCRP_DISABLED
        set(DWMWA_NCRENDERING_POLICY, 2);
        if let Some(cloak) = cloak {
            set(DWMWA_CLOAK, cloak as i32);
        }
    }
    #[cfg(not(windows))]
    let _ = (window, cloak);
}

/// Windows clips the transparent window to the page's 14 px corners so the
/// shadowless edge does not show a square frame. macOS needs nothing.
fn round_corners<R: Runtime>(window: &tauri::WebviewWindow<R>, width: u32, height: u32, scale: f64) {
    #[cfg(windows)]
    crate::traymenu::clip_round(window, width as i32, height as i32, scale);
    #[cfg(not(windows))]
    let _ = (window, width, height, scale);
}

#[tauri::command]
pub fn todo_load(app: AppHandle) -> TodoStore {
    with_store(&app, |store| visible(store))
}

#[tauri::command]
pub fn todo_save(app: AppHandle, store: TodoStore) -> Result<(), String> {
    if store.items.len() > MAX_ITEMS {
        return Err(format!("待办最多 {MAX_ITEMS} 条"));
    }
    if store.items.iter().any(|item| item.title.len() > 2000 || item.notes.len() > 100_000) {
        return Err("待办内容太长了".into());
    }
    let clean = sanitize(store);
    let mut changed = false;
    with_store(&app, |current| {
        let next = reconcile(current, &clean);
        if *current != next {
            *current = next;
            changed = true;
        }
    });
    if changed {
        save_later(&app);
    }
    Ok(())
}

/// The page finished sliding out.
#[tauri::command(async)]
pub fn todo_hide(app: AppHandle) {
    OPEN.store(false, Ordering::SeqCst);
    // On the main thread, with DWM transitions off and one flush: a plain
    // `hide` let Windows play its close animation, which left a ghost frame of
    // the window on screen for a moment after the slide had finished.
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let Some(window) = handle.get_webview_window(LABEL) else {
            return;
        };
        set_shadow(&window, false);
        crate::window::suppress_window_transitions(&window);
        strip_caption(&window);
        dwm_frame(&window, Some(true));
        #[cfg(windows)]
        if let Ok(hwnd) = window.hwnd() {
            use windows_sys::Win32::UI::WindowsAndMessaging::{SW_HIDE, ShowWindow};
            unsafe {
                ShowWindow(hwnd.0, SW_HIDE);
            }
        }
        let _ = window.hide();
        #[cfg(windows)]
        unsafe {
            windows_sys::Win32::Graphics::Dwm::DwmFlush();
        }
    });
}

/// The page settled (`true`, after sliding in) or is about to slide out.
#[tauri::command]
pub fn todo_shadow(app: AppHandle, on: bool) {
    if let Some(window) = app.get_webview_window(LABEL) {
        set_shadow(&window, on && OPEN.load(Ordering::SeqCst));
    }
}

/// The page has painted the panel off to the right and is about to slide it
/// in: make the window visible again (see `open`).
#[tauri::command]
pub fn todo_reveal(app: AppHandle) {
    if let Some(window) = app.get_webview_window(LABEL) {
        let handle = window.clone();
        let _ = window.run_on_main_thread(move || set_alpha(&handle, 1.0));
    }
}

/// On the main thread.
fn set_alpha<R: Runtime>(window: &tauri::WebviewWindow<R>, alpha: f64) {
    #[cfg(target_os = "macos")]
    if let Ok(ns_window) = window.ns_window() {
        use cocoa::base::id;
        use objc::{msg_send, sel, sel_impl};
        unsafe {
            let _: () = msg_send![ns_window as id, setAlphaValue: alpha];
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (window, alpha);
}

fn set_shadow<R: Runtime>(window: &tauri::WebviewWindow<R>, on: bool) {
    #[cfg(target_os = "macos")]
    let _ = window.set_shadow(on);
    #[cfg(not(target_os = "macos"))]
    let _ = (window, on);
}

#[tauri::command(async)]
pub fn todo_toggle(app: AppHandle) {
    toggle_later(&app);
}

/// Change the width and keep the right edge where it is.
#[tauri::command(async)]
pub fn todo_resize(app: AppHandle, width: f64) -> Result<(), String> {
    let Some(window) = app.get_webview_window(LABEL) else {
        return Ok(());
    };
    if !width.is_finite() {
        return Err("宽度无效".into());
    }
    let scale = crate::geom::sane_scale(window.scale_factor().unwrap_or(1.0));
    let pos = window.outer_position().map_err(|err| err.to_string())?;
    let size = window.outer_size().map_err(|err| err.to_string())?;
    let next = (width.clamp(MIN_WIDTH, MAX_WIDTH) * scale).round() as u32;
    if next == size.width {
        return Ok(());
    }
    let x = pos.x + size.width as i32 - next as i32;
    window
        .set_size(PhysicalSize::new(next, size.height))
        .map_err(|err| err.to_string())?;
    window
        .set_position(PhysicalPosition::new(x, pos.y))
        .map_err(|err| err.to_string())?;
    round_corners(&window, next, size.height, scale);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_keeps_valid_items_and_fixes_fields() {
        let store = parse(
            r#"{"items":[
                {"id":"a","title":"周报","status":"later","repeat":"yearly","priority":9,"due":"2026-10-30","dueTime":"9pm","start":"soon"},
                {"title":"no id"}
            ],"projects":[{"name":"","color":"x"},{"name":"客户A","color":"teal"}],
            "prefs":{"width":5000,"view":"board","offWork":"six","ganttDays":30}}"#,
        );
        assert_eq!(store.items.len(), 1);
        let item = &store.items[0];
        assert_eq!(item.status, "todo");
        assert_eq!(item.repeat, "none");
        assert_eq!(item.priority, 3);
        assert_eq!(item.due, "2026-10-30");
        assert!(item.due_time.is_empty());
        assert!(item.start.is_empty());
        assert_eq!(store.projects.len(), 1);
        assert_eq!(store.prefs.width, MAX_WIDTH);
        assert_eq!(store.prefs.view, "today");
        assert_eq!(store.prefs.off_work, "18:00");
        assert_eq!(store.prefs.gantt_days, 7);
    }

    #[test]
    fn reconcile_stamps_an_edit_and_keeps_the_delete() {
        let mut current = TodoStore::default();
        current.items.push(Todo { id: "a".into(), title: "one".into(), updated_at: 10, ..Todo::default() });
        current.items.push(Todo { id: "b".into(), title: "two".into(), updated_at: 10, ..Todo::default() });
        let mut incoming = TodoStore::default();
        incoming.items.push(Todo { id: "a".into(), title: "edited".into(), ..Todo::default() });
        let next = reconcile(&current, &incoming);
        let edited = next.items.iter().find(|item| item.id == "a").unwrap();
        assert_eq!(edited.title, "edited");
        assert!(edited.updated_at > 10);
        assert_eq!(edited.deleted_at, 0);
        let deleted = next.items.iter().find(|item| item.id == "b").unwrap();
        assert!(deleted.deleted_at > 0);
        assert_eq!(visible(&next).items.len(), 1);
    }

    #[test]
    fn missing_or_broken_file_is_an_empty_store() {
        assert_eq!(parse("not json"), TodoStore::default());
        let store = parse("{}");
        assert!(store.items.is_empty());
        assert!(!store.prefs.pinned);
        assert_eq!(store.prefs.width, 380.0);
    }
}
