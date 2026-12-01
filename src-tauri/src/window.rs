//! Window show/hide for the translate, settings, overlay, and tray host windows.
//!
//! The overlay is declared in `tauri.conf.json` with `create: false` so a
//! fullscreen transparent webview is not spawned at launch. Phase 1 should
//! create one overlay per monitor when a capture starts.

use std::sync::Mutex;

use serde::Serialize;
use tauri::{
    AppHandle, Emitter, Manager, PhysicalPosition, Runtime, State, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder, WindowEvent,
};

pub const SAMPLE_SELECTION: &str = "The quick brown fox jumps over the lazy dog.";
const ORIGIN_SAMPLE: &str = "sample";
const TRANSLATE_EVENT: &str = "tip:translate-show";

const KNOWN: &[&str] = &["main", "translate", "settings", "overlay", "ocr"];

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TranslateShow {
    pub text: String,
    pub origin: String,
    /// Start a translation as soon as the panel shows this capture.
    pub auto_translate: bool,
}

#[derive(Default)]
pub struct TranslateBus {
    pending: Mutex<Option<TranslateShow>>,
}

impl TranslateBus {
    fn store(&self, show: TranslateShow) {
        *self.pending.lock().unwrap_or_else(|err| err.into_inner()) = Some(show);
    }

    fn take(&self) -> Option<TranslateShow> {
        self.pending
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .take()
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToastShow {
    pub message: String,
}

#[derive(Default)]
pub struct ToastBus {
    pending: Mutex<Option<String>>,
}

impl ToastBus {
    fn store(&self, message: String) {
        *self.pending.lock().unwrap_or_else(|err| err.into_inner()) = Some(message);
    }

    fn take(&self) -> Option<String> {
        self.pending
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .take()
    }
}

pub fn ensure_toast<R: Runtime>(app: &AppHandle<R>) -> Result<(), String> {
    if app.get_webview_window("toast").is_some() {
        return Ok(());
    }
    let window = WebviewWindowBuilder::new(app, "toast", WebviewUrl::App("index.html".into()))
        .title("Tip")
        .inner_size(320.0, 72.0)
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
    let _ = window.set_focusable(false);
    hide_instead_of_close(&window);
    apply_windows_backdrop(&window);
    Ok(())
}

#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsPrompt {
    pub message: String,
    pub plans: bool,
}

static SETTINGS_PROMPT: Mutex<Option<SettingsPrompt>> = Mutex::new(None);

/// Open 设置 on the account page. `plans` also opens the subscription dialog.
/// The notice is shown by that window, not the floating toast.
pub fn open_settings_prompt<R: Runtime>(app: &AppHandle<R>, message: &str, plans: bool) {
    let prompt = SettingsPrompt {
        message: message.to_string(),
        plans,
    };
    if let Ok(mut slot) = SETTINGS_PROMPT.lock() {
        *slot = Some(prompt.clone());
    }
    if let Err(err) = show(app, "settings") {
        eprintln!("[tip] 打开设置: {err}");
    }
    if let Some(window) = app.get_webview_window("settings") {
        let _ = window.emit("tip:settings-prompt", &prompt);
    }
}

/// Login, or a subscription, shown inside 设置. An empty error means the
/// prompt already moved there, so callers should not raise a toast as well.
pub fn pass_gate<R: Runtime>(app: &AppHandle<R>, subscription: bool) -> Result<(), String> {
    match crate::translate::cloud::gate(subscription) {
        crate::translate::cloud::Gate::Open => Ok(()),
        crate::translate::cloud::Gate::SignIn => {
            open_settings_prompt(app, "请先登录才能使用该功能", false);
            Err(String::new())
        }
        crate::translate::cloud::Gate::Subscribe => {
            open_settings_prompt(app, "请先订阅才能使用该功能", true);
            Err(String::new())
        }
    }
}

#[tauri::command]
pub fn pending_settings_prompt() -> Option<SettingsPrompt> {
    SETTINGS_PROMPT.lock().ok().and_then(|mut slot| slot.take())
}

pub fn show_toast<R: Runtime>(
    app: &AppHandle<R>,
    message: impl Into<String>,
    at: Option<(i32, i32)>,
) {
    let message = message.into();
    if message.trim().is_empty() {
        return;
    }
    if let Some(bus) = app.try_state::<ToastBus>() {
        bus.store(message.clone());
    }
    let Some(window) = app.get_webview_window("toast") else {
        eprintln!("[tip] {message}");
        return;
    };
    suppress_window_transitions(&window);
    if let Some((x, y)) = at {
        let _ = window.set_position(PhysicalPosition::new(x, y));
    }
    let _ = window.show();
    if let Err(err) = window.emit("tip:toast", &ToastShow { message }) {
        eprintln!("[tip] toast: {err}");
    }
    hide_toast_later(app);
}

static TOAST_GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The page hides itself after 1.7 s. If it missed the message (busy or
/// throttled), it would stay as an empty glass panel, so the core hides it too.
fn hide_toast_later<R: Runtime>(app: &AppHandle<R>) {
    use std::sync::atomic::Ordering;
    let generation = TOAST_GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(3000));
        if TOAST_GENERATION.load(Ordering::SeqCst) != generation {
            return;
        }
        if let Some(window) = app.get_webview_window("toast") {
            let _ = window.hide();
        }
    });
}

#[tauri::command]
pub fn pending_toast(bus: State<'_, ToastBus>) -> Option<String> {
    bus.take()
}

pub fn install_hide_on_close<R: Runtime>(app: &AppHandle<R>) -> Result<(), String> {
    for label in ["main", "translate", "settings"] {
        if let Some(window) = app.get_webview_window(label) {
            hide_instead_of_close(&window);
            // Settings, translate, and the tray host use `data-tauri-drag-region`
            // on their headers. That region is what drags a transparent window
            // on Windows, where the overlay title bar has no traffic lights.
            apply_windows_backdrop(&window);
        }
    }
    Ok(())
}

/// First Windows 11 build. Mica exists here. Acrylic is never used: on
/// Windows 10 1903+ and Windows 11 22000 it makes window drags hitch.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
const WINDOWS_11_BUILD: u32 = 22000;

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn windows_backdrop_is_mica(build: u32) -> bool {
    build >= WINDOWS_11_BUILD
}

/// Mica on Windows 11. Older builds get classic DWM blur-behind.
/// `RtlGetVersion` reports the real build; `GetVersionEx` follows the manifest.
#[cfg(target_os = "windows")]
fn windows_build_number() -> u32 {
    #[repr(C)]
    struct OsVersionInfoW {
        size: u32,
        major: u32,
        minor: u32,
        build: u32,
        platform_id: u32,
        service_pack: [u16; 128],
    }

    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn RtlGetVersion(info: *mut OsVersionInfoW) -> i32;
    }

    let mut info = OsVersionInfoW {
        size: std::mem::size_of::<OsVersionInfoW>() as u32,
        major: 0,
        minor: 0,
        build: 0,
        platform_id: 0,
        service_pack: [0; 128],
    };
    if unsafe { RtlGetVersion(&mut info) } < 0 {
        return 0;
    }
    info.build
}

/// Windows 11 or later (Mica, system-rounded corners).
#[cfg(target_os = "windows")]
pub(crate) fn is_windows_11() -> bool {
    windows_backdrop_is_mica(windows_build_number())
}

#[cfg(target_os = "windows")]
pub(crate) fn apply_windows_backdrop<R: Runtime>(window: &WebviewWindow<R>) {
    let label = window.label();
    if label == "overlay" || label.starts_with("overlay-") {
        return;
    }
    let build = windows_build_number();
    if windows_backdrop_is_mica(build) && window_vibrancy::apply_mica(window, None).is_ok() {
        return;
    }
    // Windows 10 paints the caption with untinted blur, a white wash. On the
    // dark settings window the title “设置” disappears into it. A near-opaque
    // tint the same colour as the sheet keeps the glass, and the letters readable.
    let dark = crate::theme::current(window.app_handle()) == tauri::Theme::Dark;
    let tint = settings_caption_tint(label, dark);
    if label == "settings" {
        set_caption_dark(window, dark);
    }
    match window_vibrancy::apply_blur(window, tint) {
        Ok(()) => {
            eprintln!("[tip] 使用 DWM 模糊（build {build}）/ using DWM blur");
        }
        Err(err) => {
            eprintln!(
                "[tip] 窗口特效不可用，保持半透明 / window effect unavailable, staying translucent: {err}"
            );
        }
    }
}

#[cfg(not(target_os = "windows"))]
pub(crate) fn apply_windows_backdrop<R: Runtime>(_window: &WebviewWindow<R>) {}

/// Tint for the settings caption. `None` leaves other windows on untinted blur.
#[cfg(target_os = "windows")]
fn settings_caption_tint(label: &str, dark: bool) -> Option<(u8, u8, u8, u8)> {
    if label != "settings" {
        return None;
    }
    // Matches `--fill` in styles.css. High alpha keeps the caption from washing out.
    Some(if dark { (22, 20, 18, 242) } else { (250, 248, 245, 242) })
}

/// Light title text on the dark caption, dark text on the light one.
#[cfg(target_os = "windows")]
fn set_caption_dark<R: Runtime>(window: &WebviewWindow<R>, dark: bool) {
    use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
    let Ok(hwnd) = window.hwnd() else {
        return;
    };
    let value: u32 = if dark { 1 } else { 0 };
    unsafe {
        // DWMWA_USE_IMMERSIVE_DARK_MODE. Present since Windows 10 1903.
        DwmSetWindowAttribute(hwnd.0, 20, (&value as *const u32).cast(), 4);
    }
}

pub(crate) fn hide_instead_of_close<R: Runtime>(window: &WebviewWindow<R>) {
    let window = window.clone();
    window.clone().on_window_event(move |event| {
        if let WindowEvent::CloseRequested { api, .. } = event {
            api.prevent_close();
            let _ = window.hide();
        }
    });
}

/// WebKit renders pages at about 60 fps even on a 120 Hz ProMotion display
/// (`PreferPageRenderingUpdatesNear60FPSEnabled`, on by default through
/// macOS 15). The pointer is drawn by the window server at the display rate,
/// so a crosshair drawn by the page visibly trails it. This turns the cap off
/// for one webview through the same feature switch Safari's Develop menu uses.
/// When this WebKit has no such switch, nothing changes.
#[cfg(target_os = "macos")]
pub(crate) fn render_at_display_rate<R: Runtime>(window: &WebviewWindow<R>) {
    let label = window.label().to_string();
    let result = window.with_webview(move |webview| {
        use cocoa::base::{BOOL, NO, YES, id};
        use objc::{class, msg_send, sel, sel_impl};

        const KEY: &str = "PreferPageRenderingUpdatesNear60FPSEnabled";
        let view = webview.inner() as id;
        if view.is_null() {
            return;
        }
        unsafe {
            let config: id = msg_send![view, configuration];
            let prefs: id = msg_send![config, preferences];
            let listed: BOOL = msg_send![class!(WKPreferences), respondsToSelector: sel!(_features)];
            let settable: BOOL = msg_send![prefs, respondsToSelector: sel!(_setEnabled:forFeature:)];
            if prefs.is_null() || listed != YES || settable != YES {
                eprintln!("[tip] {label}: WebKit has no feature switches, frame rate unchanged");
                return;
            }
            let features: id = msg_send![class!(WKPreferences), _features];
            let count: usize = msg_send![features, count];
            for position in 0..count {
                let feature: id = msg_send![features, objectAtIndex: position];
                let key: id = msg_send![feature, key];
                let utf8: *const std::os::raw::c_char = msg_send![key, UTF8String];
                if utf8.is_null() || std::ffi::CStr::from_ptr(utf8).to_bytes() != KEY.as_bytes() {
                    continue;
                }
                let _: () = msg_send![prefs, _setEnabled: NO forFeature: feature];
                eprintln!("[tip] {label}: page frame rate follows the display");
                return;
            }
            eprintln!("[tip] {label}: no {KEY} in this WebKit, frame rate unchanged");
        }
    });
    if let Err(err) = result {
        eprintln!("[tip] frame rate: {err}");
    }
}

/// Stop DWM from scaling a window in or out on show/hide.
///
/// Without this, hiding the fullscreen capture plays a shrink animation that
/// looks like the frozen screenshot zooms into the translate panel.
pub fn suppress_window_transitions<R: Runtime>(window: &WebviewWindow<R>) {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Graphics::Dwm::{
            DWMWA_TRANSITIONS_FORCEDISABLED, DwmSetWindowAttribute,
        };
        let Ok(hwnd) = window.hwnd() else {
            return;
        };
        let disabled: i32 = 1;
        unsafe {
            DwmSetWindowAttribute(
                hwnd.0,
                DWMWA_TRANSITIONS_FORCEDISABLED as u32,
                (&disabled as *const i32).cast(),
                std::mem::size_of::<i32>() as u32,
            );
        }
    }
    #[cfg(not(windows))]
    {
        let _ = window;
    }
}

pub(crate) fn ensure_known<R: Runtime>(app: &AppHandle<R>, label: &str) -> Result<WebviewWindow<R>, String> {
    if !KNOWN.contains(&label) {
        return Err(format!("unknown window `{label}`"));
    }
    if let Some(window) = app.get_webview_window(label) {
        let _ = window.unminimize();
        apply_windows_backdrop(&window);
        return Ok(window);
    }
    let config = app
        .config()
        .app
        .windows
        .iter()
        .find(|window| window.label == label)
        .cloned()
        .ok_or_else(|| format!("window `{label}` is not defined"))?;
    let window = WebviewWindowBuilder::from_config(app, &config)
        .map_err(|err| err.to_string())?
        .build()
        .map_err(|err| err.to_string())?;
    hide_instead_of_close(&window);
    apply_windows_backdrop(&window);
    Ok(window)
}

pub fn show<R: Runtime>(app: &AppHandle<R>, label: &str) -> Result<(), String> {
    let window = ensure_known(app, label)?;
    window.show().map_err(|err| err.to_string())?;
    window.set_focus().map_err(|err| err.to_string())?;
    Ok(())
}

/// Show the translate panel already at its final position.
///
/// Position is applied while the window is hidden, and DWM transitions are
/// forced off, so the panel does not scale in from the screenshot.
pub fn show_translate_at<R: Runtime>(
    app: &AppHandle<R>,
    text: String,
    origin: impl Into<String>,
    auto_translate: bool,
    physical_position: Option<(i32, i32)>,
) -> Result<(), String> {
    let payload = TranslateShow {
        text,
        origin: origin.into(),
        auto_translate,
    };
    if let Some(bus) = app.try_state::<TranslateBus>() {
        bus.store(payload.clone());
    }
    let window = ensure_known(app, "translate")?;
    suppress_window_transitions(&window);
    if let Some((x, y)) = physical_position {
        if let Err(err) = window.set_position(PhysicalPosition::new(x, y)) {
            eprintln!("[tip] translate position: {err}");
        }
    }
    // The page swaps in the new text before it is shown, not after, so the
    // previous result does not flash first.
    if let Err(err) = window.emit(TRANSLATE_EVENT, &payload) {
        eprintln!("[tip] emit {TRANSLATE_EVENT}: {err}");
    }
    window.show().map_err(|err| err.to_string())?;
    window.set_focus().map_err(|err| err.to_string())?;
    Ok(())
}

/// Show the translate panel with this text. Empty text clears the panel.
pub fn show_translate<R: Runtime>(
    app: &AppHandle<R>,
    text: String,
    origin: impl Into<String>,
    auto_translate: bool,
) -> Result<(), String> {
    let payload = TranslateShow {
        text,
        origin: origin.into(),
        auto_translate,
    };
    if let Some(bus) = app.try_state::<TranslateBus>() {
        bus.store(payload.clone());
    }
    let window = ensure_known(app, "translate")?;
    if let Err(err) = window.emit(TRANSLATE_EVENT, &payload) {
        eprintln!("[tip] emit {TRANSLATE_EVENT}: {err}");
    }
    window.show().map_err(|err| err.to_string())?;
    window.set_focus().map_err(|err| err.to_string())?;
    Ok(())
}

/// Explicit sample for a preview. The live hotkey does not call this.
pub fn show_translate_sample<R: Runtime>(app: &AppHandle<R>) -> Result<(), String> {
    show_translate(app, SAMPLE_SELECTION.to_string(), ORIGIN_SAMPLE, false)
}

#[tauri::command]
pub fn show_window(app: AppHandle, label: String) -> Result<(), String> {
    show(&app, &label)
}

#[tauri::command]
pub fn pending_translate(bus: State<'_, TranslateBus>) -> Option<TranslateShow> {
    bus.take()
}

#[cfg(test)]
mod tests {
    use super::windows_backdrop_is_mica;

    #[test]
    fn win10_19044_does_not_use_mica() {
        assert!(!windows_backdrop_is_mica(19044));
        assert!(!windows_backdrop_is_mica(21999));
        assert!(windows_backdrop_is_mica(22000));
    }
}
