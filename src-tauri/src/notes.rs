//! 便签: sticky notes on the desktop.
//!
//! Each note is its own small borderless webview (`note-<id>`). Notes start
//! pinned (always on top); unpinning keeps the note on the desktop as a normal
//! window. Text, colour, pin state, position, and size are kept in
//! `notes.json` next to `config.json`, and every note is reopened at launch.
//!
//! A 便利贴 from the screenshot toolbar is a note with a picture instead of
//! text. The PNG sits in `notes/<id>.png` beside `notes.json`; clicking it
//! opens the screenshot editor over the picture (Windows), and 保存到便签
//! writes the result back to the same file.
//!
//! The window is transparent and the page paints a tinted glass over it, with
//! 12 px rounded corners. Windows 11 puts Mica under the glass; Windows 10
//! uses the same DWM blur as the tray menu. The round window region clips
//! both, so the frost follows the corners.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::{
    AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, Runtime, WebviewUrl, WebviewWindowBuilder,
    WindowEvent,
};

pub const PREFIX: &str = "note-";
const WIDTH: f64 = 260.0;
const HEIGHT: f64 = 240.0;
const MIN_WIDTH: f64 = 180.0;
const MIN_HEIGHT: f64 = 120.0;
/// Largest a picture is shown on its note, in CSS pixels; the editor shows it whole.
const PICTURE_MAX_W: f64 = 360.0;
const PICTURE_MAX_H: f64 = 320.0;
/// Keep in sync with `.note-picture` padding in `src/styles.css` (padding + the
/// note's 1px border).
const PICTURE_PAD: f64 = 4.0;
const COLORS: [&str; 6] = ["yellow", "green", "blue", "pink", "purple", "gray"];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Note {
    pub id: String,
    pub text: String,
    pub color: String,
    pub pinned: bool,
    /// Physical pixels, virtual-screen coordinates.
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    /// File name of the picture in `notes/`; empty for a text note.
    pub image: String,
    /// Hash of the encrypted picture. Empty until the bytes have a vault key.
    pub image_hash: String,
    /// Unix milliseconds. Each part has its own clock so a move does not
    /// overwrite the other device's text, and a delete is not undone.
    pub text_at: u64,
    pub color_at: u64,
    pub pin_at: u64,
    pub frame_at: u64,
    pub image_at: u64,
    pub updated_at: u64,
    /// Non-zero means the note was deleted and must stay in the file.
    pub deleted_at: u64,
}

impl Default for Note {
    fn default() -> Self {
        Self {
            id: String::new(),
            text: String::new(),
            color: COLORS[0].into(),
            pinned: true,
            x: 0,
            y: 0,
            width: 0,
            height: 0,
            image: String::new(),
            image_hash: String::new(),
            text_at: 0,
            color_at: 0,
            pin_at: 0,
            frame_at: 0,
            image_at: 0,
            updated_at: 0,
            deleted_at: 0,
        }
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_millis() as u64)
        .unwrap_or(0)
}

fn stamp(updated: &mut u64, slot: &mut u64) {
    let now = now_ms();
    *slot = now;
    *updated = now;
}

fn stamp_new(note: &mut Note) {
    let now = now_ms();
    note.text_at = now;
    note.color_at = now;
    note.pin_at = now;
    note.frame_at = now;
    note.image_at = now;
    note.updated_at = now;
}

/// What the screenshot editor hands over.
pub enum NoteOut {
    /// 便利贴: a new picture note over the selection. Physical pixels.
    New { png: Vec<u8>, width: u32, height: u32, x: i32, y: i32, scale: f64 },
    /// 保存到便签: the edited picture replaces the note's.
    Replace { id: String, png: Vec<u8> },
}

static NOTES: Mutex<Vec<Note>> = Mutex::new(Vec::new());
/// Bumped on every change; a delayed save only writes if it is still current.
static DIRTY: AtomicU64 = AtomicU64::new(0);
/// A cloud apply writes the file without counting as a local edit.
static QUIET: AtomicBool = AtomicBool::new(false);

fn notes() -> std::sync::MutexGuard<'static, Vec<Note>> {
    NOTES.lock().unwrap_or_else(|err| err.into_inner())
}

fn file<R: Runtime>(app: &AppHandle<R>) -> Option<std::path::PathBuf> {
    app.path().app_config_dir().ok().map(|dir| dir.join("notes.json"))
}

pub fn parse(body: &str) -> Vec<Note> {
    serde_json::from_str::<Vec<Note>>(body)
        .unwrap_or_default()
        .into_iter()
        .filter(|note| !note.id.trim().is_empty())
        .map(|mut note| {
            if !COLORS.contains(&note.color.as_str()) {
                note.color = COLORS[0].into();
            }
            if !plain_name(&note.image) {
                note.image.clear();
            }
            if !plain_hash(&note.image_hash) {
                note.image_hash.clear();
            } else {
                note.image_hash.make_ascii_lowercase();
            }
            note
        })
        .collect()
}

/// Reopen saved notes. Login is required, so a signed-out launch leaves them closed.
pub fn restore<R: Runtime>(app: &AppHandle<R>) {
    if !crate::translate::cloud::signed_in() {
        return;
    }
    let Some(path) = file(app) else {
        return;
    };
    let saved = std::fs::read_to_string(&path).map(|body| parse(&body)).unwrap_or_default();
    *notes() = saved.clone();
    for note in saved {
        if note.deleted_at > 0 {
            continue;
        }
        if let Err(err) = open_window(app, &note, false) {
            eprintln!("[tip] 便签 {}: {err}", note.id);
        }
    }
}

fn save_now<R: Runtime>(app: &AppHandle<R>) {
    let Some(path) = file(app) else {
        return;
    };
    let body = match serde_json::to_string_pretty(&*notes()) {
        Ok(body) => body,
        Err(_) => return,
    };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, body).is_ok() && std::fs::rename(&tmp, &path).is_ok() && !QUIET.load(Ordering::SeqCst)
    {
        crate::sync::note_changed(app);
    }
}

/// The notes JSON currently in memory, for encryption before upload.
pub fn export_body() -> String {
    serde_json::to_string(&*notes()).unwrap_or_else(|_| "[]".into())
}

/// Replace notes from a decrypted snapshot and reopen windows that changed.
pub fn replace_body<R: Runtime>(app: &AppHandle<R>, body: &str) -> Result<(), String> {
    let incoming = parse(body);
    let old: Vec<String> = notes().iter().map(|note| note.id.clone()).collect();
    QUIET.store(true, Ordering::SeqCst);
    *notes() = incoming.clone();
    save_now(app);
    QUIET.store(false, Ordering::SeqCst);
    for note in &incoming {
        let label = format!("{PREFIX}{}", note.id);
        if note.deleted_at > 0 {
            if let Some(window) = app.get_webview_window(&label) {
                let _ = window.destroy();
            }
            continue;
        }
        if app.get_webview_window(&label).is_some() {
            let _ = app.emit("tip:note-reload", note.id.clone());
        } else if let Err(err) = open_window(app, note, false) {
            eprintln!("[tip] 便签 {}: {err}", note.id);
        }
    }
    for id in old {
        if incoming.iter().any(|note| note.id == id) {
            continue;
        }
        if let Some(window) = app.get_webview_window(&format!("{PREFIX}{id}")) {
            let _ = window.destroy();
        }
    }
    Ok(())
}

/// Coalesce bursts (dragging, typing) into one write.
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

/// A bare file name, so a hand-edited `notes.json` cannot point outside `notes/`.
fn plain_name(name: &str) -> bool {
    !name.is_empty() && !name.contains(['/', '\\', ':']) && !name.starts_with('.')
}

fn plain_hash(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

pub struct PictureRef {
    pub id: String,
    pub name: String,
    pub hash: String,
    pub deleted: bool,
}

pub fn pictures() -> Vec<PictureRef> {
    notes()
        .iter()
        .map(|note| PictureRef {
            id: note.id.clone(),
            name: note.image.clone(),
            hash: note.image_hash.clone(),
            deleted: note.deleted_at > 0,
        })
        .collect()
}

pub fn read_picture<R: Runtime>(app: &AppHandle<R>, name: &str) -> Option<Vec<u8>> {
    let path = picture_path(app, name)?;
    std::fs::read(path).ok()
}

pub fn write_picture<R: Runtime>(app: &AppHandle<R>, id: &str, name: &str, png: &[u8]) -> Result<(), String> {
    if !png.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err("同步下来的图片不是 PNG".into());
    }
    let path = picture_path(app, name).ok_or("图片文件名无效")?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|err| format!("无法保存图片：{err}"))?;
    }
    let tmp = path.with_extension("png.tmp");
    std::fs::write(&tmp, png)
        .and_then(|_| std::fs::rename(&tmp, &path))
        .map_err(|err| format!("无法保存图片：{err}"))?;
    let _ = app.emit("tip:note-picture", id.to_string());
    Ok(())
}

/// Fill in the hash for a picture that is already on disk. The clock moves so
/// the other device takes this hash instead of keeping an empty one.
pub fn assign_image_hash<R: Runtime>(app: &AppHandle<R>, id: &str, hash: &str) -> bool {
    let hash = hash.to_ascii_lowercase();
    if !plain_hash(&hash) {
        return false;
    }
    let changed = {
        let mut notes = notes();
        let Some(note) = notes.iter_mut().find(|note| note.id == id && note.deleted_at == 0) else {
            return false;
        };
        if note.image_hash == hash {
            return false;
        }
        note.image_hash = hash;
        stamp(&mut note.updated_at, &mut note.image_at);
        true
    };
    if changed {
        save_now(app);
    }
    changed
}

fn picture_path<R: Runtime>(app: &AppHandle<R>, name: &str) -> Option<std::path::PathBuf> {
    if !plain_name(name) {
        return None;
    }
    app.path().app_config_dir().ok().map(|dir| dir.join("notes").join(name))
}

fn picture_of<R: Runtime>(app: &AppHandle<R>, id: &str) -> Result<std::path::PathBuf, String> {
    let name = notes()
        .iter()
        .find(|note| note.id == id)
        .map(|note| note.image.clone())
        .ok_or("便签不存在")?;
    picture_path(app, &name).ok_or_else(|| "这张便签没有图片".to_string())
}

/// Window size, in physical pixels, for a picture of `width` × `height`.
fn picture_window(width: u32, height: u32, scale: f64) -> (u32, u32) {
    let (w, h) = (f64::from(width.max(1)) / scale, f64::from(height.max(1)) / scale);
    let fit = (PICTURE_MAX_W / w).min(PICTURE_MAX_H / h).min(1.0);
    let outer_w = (w * fit + PICTURE_PAD * 2.0).max(MIN_WIDTH);
    let outer_h = (h * fit + PICTURE_PAD * 2.0).max(MIN_HEIGHT);
    ((outer_w * scale).round() as u32, (outer_h * scale).round() as u32)
}

/// Built from the event loop, as for [`create_later`]: the editor hands over
/// from inside its window procedure.
pub fn receive<R: Runtime>(app: &AppHandle<R>, out: NoteOut) {
    let app = app.clone();
    std::thread::spawn(move || {
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || {
            let result = match out {
                NoteOut::New { png, width, height, x, y, scale } => {
                    create_picture(&handle, &png, width, height, x, y, scale)
                }
                NoteOut::Replace { id, png } => replace_picture(&handle, &id, &png),
            };
            if let Err(err) = result {
                eprintln!("[tip] 便利贴: {err}");
                if !err.is_empty() {
                    crate::window::show_toast(&handle, err, None);
                }
            }
        });
    });
}

fn create_picture<R: Runtime>(
    app: &AppHandle<R>,
    png: &[u8],
    width: u32,
    height: u32,
    x: i32,
    y: i32,
    scale: f64,
) -> Result<(), String> {
    crate::window::pass_gate(app, false)?;
    let scale = crate::geom::sane_scale(scale);
    let id = new_id();
    let image = format!("{id}.png");
    let path = picture_path(app, &image).ok_or("找不到便签目录")?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|err| format!("无法保存便利贴：{err}"))?;
    }
    std::fs::write(&path, png).map_err(|err| format!("无法保存便利贴：{err}"))?;
    let (outer_w, outer_h) = picture_window(width, height, scale);
    // The picture lands where it was captured.
    let pad = (PICTURE_PAD * scale).round() as i32;
    let mut note = Note { id, x: x - pad, y: y - pad, width: outer_w, height: outer_h, image, ..Note::default() };
    stamp_new(&mut note);
    note.image_hash = crate::sync::picture_hash(app, png);
    notes().push(note.clone());
    save_later(app);
    open_window(app, &note, false)
}

fn replace_picture<R: Runtime>(app: &AppHandle<R>, id: &str, png: &[u8]) -> Result<(), String> {
    let path = picture_of(app, id)?;
    let tmp = path.with_extension("png.tmp");
    std::fs::write(&tmp, png)
        .and_then(|_| std::fs::rename(&tmp, &path))
        .map_err(|err| format!("无法保存到便签：{err}"))?;
    let hash = crate::sync::picture_hash(app, png);
    if let Some(note) = notes().iter_mut().find(|note| note.id == id && note.deleted_at == 0) {
        note.image_hash = hash;
        stamp(&mut note.updated_at, &mut note.image_at);
    }
    save_later(app);
    let _ = app.emit("tip:note-picture", id.to_string());
    Ok(())
}

fn new_id() -> String {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_millis() as u64)
        .unwrap_or(0);
    format!("{millis:x}{:02x}", SEQ.fetch_add(1, Ordering::SeqCst) & 0xff)
}

/// `create` from any context. Building a webview inside a synchronous
/// command (the tray menu, a note's + button) deadlocks on Windows, and
/// `run_on_main_thread` runs inline when already on the main thread, so the
/// build is always queued from a worker thread instead.
pub fn create_later<R: Runtime>(app: &AppHandle<R>) {
    let app = app.clone();
    std::thread::spawn(move || {
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || {
            if let Err(err) = create(&handle) {
                eprintln!("[tip] 便签: {err}");
                if !err.is_empty() {
                    crate::window::show_toast(&handle, err, None);
                }
            }
        });
    });
}

/// Close every open note without deleting what is saved on disk.
pub fn close_all<R: Runtime>(app: &AppHandle<R>) {
    let labels: Vec<String> = notes().iter().map(|note| format!("{PREFIX}{}", note.id)).collect();
    for label in labels {
        if let Some(window) = app.get_webview_window(&label) {
            let _ = window.destroy();
        }
    }
}

/// A new, pinned, empty note near the cursor, opened in edit mode.
fn create<R: Runtime>(app: &AppHandle<R>) -> Result<(), String> {
    crate::window::pass_gate(app, false)?;
    let (cx, cy) = app
        .cursor_position()
        .map(|pos| (pos.x as i32, pos.y as i32))
        .unwrap_or((200, 200));
    // Matched on physical bounds: on macOS `monitor_from_point` compares the
    // physical cursor with display bounds in points, misses on Retina, and the
    // note came out at half size.
    let scale = app
        .available_monitors()
        .ok()
        .and_then(|monitors| {
            monitors.into_iter().find(|monitor| {
                let (pos, size) = (monitor.position(), monitor.size());
                cx >= pos.x && cy >= pos.y && cx < pos.x + size.width as i32 && cy < pos.y + size.height as i32
            })
        })
        .or_else(|| app.monitor_from_point(cx as f64, cy as f64).ok().flatten())
        .map(|monitor| crate::geom::sane_scale(monitor.scale_factor()))
        .unwrap_or(1.0);
    let width = (WIDTH * scale).round() as u32;
    let height = (HEIGHT * scale).round() as u32;
    // Cascade so several new notes do not stack exactly.
    let alive = notes().iter().filter(|note| note.deleted_at == 0).count() as i32;
    let offset = (alive % 6) * (24.0 * scale) as i32;
    let mut note = Note {
        id: new_id(),
        x: cx - width as i32 / 2 + offset,
        y: cy - (40.0 * scale) as i32 + offset,
        width,
        height,
        ..Note::default()
    };
    stamp_new(&mut note);
    notes().push(note.clone());
    save_later(app);
    open_window(app, &note, true)
}

fn open_window<R: Runtime>(app: &AppHandle<R>, note: &Note, editing: bool) -> Result<(), String> {
    let label = format!("{PREFIX}{}", note.id);
    if let Some(window) = app.get_webview_window(&label) {
        let _ = window.show();
        let _ = window.set_focus();
        return Ok(());
    }
    let url = format!("index.html?window={label}{}", if editing { "&edit=1" } else { "" });

    let window = WebviewWindowBuilder::new(app, &label, WebviewUrl::App(url.into()))
        .title("便签")
        .inner_size(WIDTH, HEIGHT)
        .min_inner_size(MIN_WIDTH, MIN_HEIGHT)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .resizable(true)
        .skip_taskbar(true)
        .always_on_top(note.pinned)
        .visible(false)
        .build()
        .map_err(|err| err.to_string())?;
    if note.width > 0 && note.height > 0 {
        let _ = window.set_size(PhysicalSize::new(note.width, note.height));
    }
    glass(&window);
    round_corners(&window);
    let _ = window.set_position(PhysicalPosition::new(note.x, note.y));
    crate::window::suppress_window_transitions(&window);
    let id = note.id.clone();
    let handle = app.clone();
    let rounded = window.clone();
    window.on_window_event(move |event| match event {
        WindowEvent::Moved(pos) => {
            if let Some(note) = notes().iter_mut().find(|note| note.id == id) {
                if note.x != pos.x || note.y != pos.y {
                    note.x = pos.x;
                    note.y = pos.y;
                    stamp(&mut note.updated_at, &mut note.frame_at);
                    save_later(&handle);
                }
            }
        }
        WindowEvent::ScaleFactorChanged { .. } => round_corners(&rounded),
        WindowEvent::Resized(size) if size.width > 0 && size.height > 0 => {
            round_corners(&rounded);
            if let Some(note) = notes().iter_mut().find(|note| note.id == id) {
                if note.width != size.width || note.height != size.height {
                    note.width = size.width;
                    note.height = size.height;
                    stamp(&mut note.updated_at, &mut note.frame_at);
                    save_later(&handle);
                }
            }
        }
        _ => {}
    });
    window.show().map_err(|err| err.to_string())?;
    round_corners(&window);
    if editing {
        let _ = window.set_focus();
    }
    Ok(())
}

#[cfg(windows)]
fn glass<R: Runtime>(window: &tauri::WebviewWindow<R>) {
    crate::window::apply_windows_backdrop(window);
    if !crate::window::is_windows_11() {
        return;
    }
    if let Ok(hwnd) = window.hwnd() {
        use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
        // DWMWA_WINDOW_CORNER_PREFERENCE = DWMWCP_ROUND
        let round: i32 = 2;
        unsafe { DwmSetWindowAttribute(hwnd.0, 33, (&round as *const i32).cast(), 4) };
    }
}

#[cfg(target_os = "macos")]
fn glass<R: Runtime>(window: &tauri::WebviewWindow<R>) {
    // Frosted pane of whatever is behind the note, even while another window is focused.
    let _ = window_vibrancy::apply_vibrancy(
        window,
        window_vibrancy::NSVisualEffectMaterial::UnderWindowBackground,
        Some(window_vibrancy::NSVisualEffectState::Active),
        Some(12.0),
    );
}

#[cfg(not(any(windows, target_os = "macos")))]
fn glass<R: Runtime>(_window: &tauri::WebviewWindow<R>) {}

/// Clip to rounded corners at the window's current size. The size comes from
/// `GetWindowRect`: right after `set_size`, Tauri can still report the old
/// size, and a region that is too small cuts off the buttons and colours.
fn round_corners<R: Runtime>(window: &tauri::WebviewWindow<R>) {
    let scale = window.scale_factor().unwrap_or(1.0);
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::RECT;
        use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowRect;
        let Ok(hwnd) = window.hwnd() else {
            return;
        };
        let mut rect = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        if unsafe { GetWindowRect(hwnd.0, &mut rect) } == 0 {
            return;
        }
        crate::traymenu::clip_round(window, rect.right - rect.left, rect.bottom - rect.top, scale);
    }
    #[cfg(not(windows))]
    {
        let _ = scale;
    }
}

fn id_of(label: &str) -> &str {
    label.strip_prefix(PREFIX).unwrap_or(label)
}

#[tauri::command]
pub fn note_get(label: String) -> Option<Note> {
    let id = id_of(&label);
    notes().iter().find(|note| note.id == id && note.deleted_at == 0).cloned()
}

#[tauri::command]
pub fn note_update(app: AppHandle, id: String, text: Option<String>, color: Option<String>) -> Result<(), String> {
    {
        let mut notes = notes();
        let note = notes.iter_mut().find(|note| note.id == id).ok_or("便签不存在")?;
        let mut changed = false;
        if let Some(text) = text {
            if text != note.text {
                if text.len() > 200_000 {
                    return Err("便签太长了".into());
                }
                note.text = text;
                stamp(&mut note.updated_at, &mut note.text_at);
                changed = true;
            }
        }
        if let Some(color) = color {
            if COLORS.contains(&color.as_str()) && color != note.color {
                note.color = color;
                stamp(&mut note.updated_at, &mut note.color_at);
                changed = true;
            }
        }
        if !changed {
            return Ok(());
        }
    }
    save_later(&app);
    Ok(())
}

#[tauri::command(async)]
pub fn note_set_pinned(app: AppHandle, id: String, pinned: bool) -> Result<(), String> {
    if let Some(note) = notes().iter_mut().find(|note| note.id == id && note.pinned != pinned) {
        note.pinned = pinned;
        stamp(&mut note.updated_at, &mut note.pin_at);
    }
    if let Some(window) = app.get_webview_window(&format!("{PREFIX}{id}")) {
        window.set_always_on_top(pinned).map_err(|err| err.to_string())?;
    }
    save_later(&app);
    Ok(())
}

#[tauri::command(async)]
pub fn note_create(app: AppHandle) {
    create_later(&app);
}

#[tauri::command(async)]
pub fn note_delete(app: AppHandle, id: String) -> Result<(), String> {
    let picture = picture_of(&app, &id).ok();
    if let Some(note) = notes().iter_mut().find(|note| note.id == id) {
        let now = now_ms();
        note.deleted_at = now;
        note.updated_at = now;
    }
    DIRTY.fetch_add(1, Ordering::SeqCst);
    save_now(&app);
    if let Some(path) = picture {
        let _ = std::fs::remove_file(path);
    }
    if let Some(window) = app.get_webview_window(&format!("{PREFIX}{id}")) {
        let _ = window.destroy();
    }
    Ok(())
}

/// The note's picture as PNG bytes.
#[tauri::command]
pub fn note_picture(app: AppHandle, id: String) -> Result<tauri::ipc::Response, String> {
    let path = picture_of(&app, &id)?;
    let png = std::fs::read(&path).map_err(|err| format!("读不到便签图片：{err}"))?;
    Ok(tauri::ipc::Response::new(png))
}

/// Open the picture full size: on Windows in the screenshot editor, on the
/// monitor the note is on; on macOS as a 置顶 picture.
#[tauri::command(async)]
pub fn note_view_picture(app: AppHandle, id: String) -> Result<(), String> {
    let path = picture_of(&app, &id)?;
    let png = std::fs::read(&path).map_err(|err| format!("读不到便签图片：{err}"))?;
    let (rgba, width, height) = crate::pixels::decode_png_rgba(&png)?;
    let window = app.get_webview_window(&format!("{PREFIX}{id}"));
    let center = window.as_ref().and_then(|window| {
        let pos = window.outer_position().ok()?;
        let size = window.outer_size().ok()?;
        Some((pos.x + size.width as i32 / 2, pos.y + size.height as i32 / 2))
    });
    #[cfg(windows)]
    {
        let _ = window;
        let mut bgra = rgba;
        for pixel in bgra.chunks_exact_mut(4) {
            pixel.swap(0, 2);
            pixel[3] = 255;
        }
        let handle = app.clone();
        app.run_on_main_thread(move || {
            if let Err(err) = crate::native_overlay::open_note(&handle, id, bgra, width, height, center) {
                crate::window::show_toast(&handle, err, None);
            }
        })
        .map_err(|err| err.to_string())
    }
    #[cfg(target_os = "macos")]
    {
        let monitor = window.as_ref().and_then(|window| window.current_monitor().ok().flatten());
        let (x, y) = center.unwrap_or((0, 0));
        let (scale, max_w, max_h) = monitor
            .map(|monitor| {
                let scale = crate::geom::sane_scale(monitor.scale_factor());
                let size = monitor.size();
                (scale, f64::from(size.width) / scale * 0.9, f64::from(size.height) / scale * 0.9)
            })
            .unwrap_or((1.0, 1200.0, 800.0));
        let place = crate::pin_mac::Place {
            x: x - (f64::from(width) / 2.0) as i32,
            y: y - (f64::from(height) / 2.0) as i32,
            scale,
            max_w,
            max_h,
        };
        let handle = app.clone();
        app.run_on_main_thread(move || {
            if let Err(err) = crate::pin_mac::open(&handle, rgba, width, height, place) {
                crate::window::show_toast(&handle, err, None);
            }
        })
        .map_err(|err| err.to_string())
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = (window, center, rgba, width, height);
        Err("这个系统还不能查看便签图片".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_keeps_valid_notes_and_fixes_colours() {
        let notes = parse(r#"[{"id":"a","text":"hi","color":"teal","pinned":false,"x":5,"y":6},{"text":"no id"}]"#);
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].text, "hi");
        assert_eq!(notes[0].color, "yellow");
        assert!(!notes[0].pinned);
        assert_eq!((notes[0].x, notes[0].y), (5, 6));
        assert!(parse("not json").is_empty());
    }

    #[test]
    fn missing_fields_default_to_a_pinned_yellow_note() {
        let notes = parse(r#"[{"id":"b"}]"#);
        assert!(notes[0].pinned);
        assert_eq!(notes[0].color, "yellow");
        assert!(notes[0].image.is_empty());
        assert!(notes[0].image_hash.is_empty());
    }

    #[test]
    fn a_picture_hash_must_be_64_hex_characters() {
        let notes = parse(r#"[{"id":"a","imageHash":"ABCD"},{"id":"b","imageHash":"ab"}]"#);
        assert!(notes[0].image_hash.is_empty());
        let ok = "ab".repeat(32);
        let notes = parse(&format!(r#"[{{"id":"c","imageHash":"{ok}"}}]"#));
        assert_eq!(notes[0].image_hash, ok);
    }

    #[test]
    fn a_picture_name_cannot_leave_the_notes_folder() {
        let notes = parse(r#"[{"id":"a","image":"a.png"},{"id":"b","image":"../config.json"},{"id":"c","image":"C:\\x.png"}]"#);
        assert_eq!(notes[0].image, "a.png");
        assert!(notes[1].image.is_empty());
        assert!(notes[2].image.is_empty());
    }

    #[test]
    fn a_picture_note_fits_its_picture_inside_the_padding() {
        // 200×100 CSS px at 2×: shown whole, 4 px padding each side, at least the minimum size.
        assert_eq!(picture_window(400, 200, 2.0), (416, 240));
        // A full-screen capture is scaled down to the cap.
        let (w, h) = picture_window(3840, 2160, 2.0);
        assert_eq!(w, ((PICTURE_MAX_W + PICTURE_PAD * 2.0) * 2.0) as u32);
        assert!(h < ((PICTURE_MAX_H + PICTURE_PAD * 2.0) * 2.0) as u32);
    }
}
