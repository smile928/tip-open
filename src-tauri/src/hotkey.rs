//! Global hotkeys.
//!
//! Defaults, so they do not collide:
//! macOS listens for Cmd+Shift+T (划词), Cmd+Option+A (截图), Cmd+Option+S
//! (截图翻译), Cmd+Option+D (截图原位翻译), and Cmd+Option+O (截图 OCR). Other
//! desktops use Ctrl+Shift+T, Ctrl+Alt+A, Ctrl+Alt+S, Ctrl+Alt+D, and
//! Ctrl+Alt+O. 输入翻译 and 打开设置 start unbound. An empty saved string stays
//! unbound.
//!
//! A non-empty selection or OCR capture asks the panel to translate immediately
//! when 划词后自动翻译 is on. On Windows the selection is read before the
//! translate panel is shown, so the panel cannot take focus during the copy.
//! A miss publishes empty text.
//!
//! macOS requires Accessibility permission. Without it, registration can fail
//! and selection reads miss, but the app still boots.

use std::str::FromStr;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use tauri::{AppHandle, Manager, Runtime};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

#[derive(Clone)]
struct LiveHotkeys {
    selection: Option<Shortcut>,
    annotate: Option<Shortcut>,
    screenshot: Option<Shortcut>,
    inplace: Option<Shortcut>,
    copy: Option<Shortcut>,
    type_in: Option<Shortcut>,
    settings: Option<Shortcut>,
    record: Option<Shortcut>,
    note: Option<Shortcut>,
    board: Option<Shortcut>,
    todo: Option<Shortcut>,
    radial: Option<Shortcut>,
    registered: Vec<Shortcut>,
}

static LIVE: Mutex<LiveHotkeys> = Mutex::new(LiveHotkeys {
    selection: None,
    annotate: None,
    screenshot: None,
    inplace: None,
    copy: None,
    type_in: None,
    settings: None,
    record: None,
    note: None,
    board: None,
    todo: None,
    radial: None,
    registered: Vec::new(),
});

pub fn default_selection_hotkey() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        "Cmd+Shift+T"
    }
    #[cfg(not(target_os = "macos"))]
    {
        "Ctrl+Shift+T"
    }
}

pub fn default_annotate_hotkey() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        "Cmd+Option+A"
    }
    #[cfg(not(target_os = "macos"))]
    {
        "Ctrl+Alt+A"
    }
}

pub fn default_screenshot_hotkey() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        "Cmd+Option+S"
    }
    #[cfg(not(target_os = "macos"))]
    {
        "Ctrl+Alt+S"
    }
}

pub fn default_inplace_hotkey() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        "Cmd+Option+D"
    }
    #[cfg(not(target_os = "macos"))]
    {
        "Ctrl+Alt+D"
    }
}

pub fn default_ocr_copy_hotkey() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        "Cmd+Option+O"
    }
    #[cfg(not(target_os = "macos"))]
    {
        "Ctrl+Alt+O"
    }
}

pub fn default_record_hotkey() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        "Cmd+Option+R"
    }
    #[cfg(not(target_os = "macos"))]
    {
        "Ctrl+Alt+R"
    }
}

pub fn default_note_hotkey() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        "Cmd+Option+N"
    }
    #[cfg(not(target_os = "macos"))]
    {
        "Ctrl+Alt+N"
    }
}

pub fn default_board_hotkey() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        "Cmd+Option+B"
    }
    #[cfg(not(target_os = "macos"))]
    {
        "Ctrl+Alt+B"
    }
}

/// 超级快捷键: the radial menu around the cursor.
pub fn default_radial_hotkey() -> &'static str {
    // Both platforms open the ring with a modifier plus left click: the
    // old Ctrl+Alt+Space collided with Finder on macOS and was easy to forget.
    #[cfg(target_os = "macos")]
    {
        "Cmd+Shift+Click"
    }
    #[cfg(not(target_os = "macos"))]
    {
        "Ctrl+Alt+Click"
    }
}

/// A `Cmd+Click` style trigger: modifier keys plus a mouse button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MouseChord {
    /// `CGEventFlags` modifier mask the click has to carry.
    pub flags: u64,
    /// 0 left, 1 right, 2 middle.
    pub button: u8,
}

/// Parse `Cmd+Click`. None means "not a mouse chord", so callers fall back to
/// the keyboard path.
pub(crate) fn parse_mouse_chord(raw: &str) -> Option<MouseChord> {
    let mut flags = 0u64;
    let mut button = None;
    for part in raw.split('+').map(str::trim).filter(|part| !part.is_empty()) {
        match part {
            "Ctrl" | "Control" => flags |= 1 << 18,
            "Alt" | "Option" => flags |= 1 << 19,
            "Shift" => flags |= 1 << 17,
            "Cmd" | "Command" | "Super" => flags |= 1 << 20,
            "Click" => button = Some(0),
            "RightClick" => button = Some(1),
            "MiddleClick" => button = Some(2),
            _ => return None,
        }
    }
    let button = button?;
    if flags == 0 {
        return None;
    }
    Some(MouseChord { flags, button })
}

pub fn live_hotkey_label() -> &'static str {
    default_selection_hotkey()
}

pub fn parse_shortcut(raw: &str) -> Result<Shortcut, String> {
    let trimmed = raw.trim();
    Shortcut::from_str(trimmed)
        .map_err(|_| format!("快捷键「{trimmed}」无法识别。示例：Ctrl+Alt+S"))
}

#[cfg(test)]
mod mouse_chord_tests {
    use super::*;

    #[test]
    fn a_cmd_click_parses_and_needs_a_modifier() {
        let chord = parse_mouse_chord("Cmd+Click").expect("Cmd+Click is a chord");
        assert_eq!(chord.flags, 1 << 20);
        let shifted = parse_mouse_chord("Cmd+Shift+Click").expect("Cmd+Shift+Click is a chord");
        assert_eq!(shifted.flags, (1 << 20) | (1 << 17));
        assert_eq!(chord.button, 0);
        assert!(parse_mouse_chord("Click").is_none(), "a bare click would fire constantly");
        assert!(parse_mouse_chord("Cmd+A").is_none(), "that is a keyboard combo");
        let both = parse_mouse_chord("Ctrl+Shift+Click").expect("Ctrl+Shift+Click is a chord");
        assert_eq!(both.flags, (1 << 18) | (1 << 17));
    }
}

pub fn plugin<R: Runtime>() -> tauri::plugin::TauriPlugin<R> {
    tauri_plugin_global_shortcut::Builder::<R>::new()
        .with_handler(|app, shortcut, event| {
            if event.state != ShortcutState::Pressed {
                return;
            }
            let action = {
                let Ok(live) = LIVE.lock() else {
                    return;
                };
                if live.selection.as_ref() == Some(shortcut) {
                    Action::Selection
                } else if live.annotate.as_ref() == Some(shortcut) {
                    Action::Annotate
                } else if live.screenshot.as_ref() == Some(shortcut) {
                    Action::Screenshot
                } else if live.inplace.as_ref() == Some(shortcut) {
                    Action::InPlace
                } else if live.copy.as_ref() == Some(shortcut) {
                    Action::Copy
                } else if live.type_in.as_ref() == Some(shortcut) {
                    Action::Type
                } else if live.settings.as_ref() == Some(shortcut) {
                    Action::Settings
                } else if live.record.as_ref() == Some(shortcut) {
                    Action::Record
                } else if live.note.as_ref() == Some(shortcut) {
                    Action::Note
                } else if live.board.as_ref() == Some(shortcut) {
                    Action::Board
                } else if live.todo.as_ref() == Some(shortcut) {
                    Action::Todo
                } else if live.radial.as_ref() == Some(shortcut) {
                    Action::Radial
                } else {
                    return;
                }
            };
            let app = app.clone();
            match action {
                // Copy on this background thread. The panel is shown only after
                // the read returns, so it cannot take focus during Ctrl+C.
                Action::Selection => spawn_selection(app),
                Action::Annotate => dispatch_shot(app, crate::shot::ShotMode::Annotate),
                Action::Screenshot => dispatch_shot(app, crate::shot::ShotMode::Translate),
                Action::InPlace => dispatch_shot(app, crate::shot::ShotMode::InPlace),
                Action::Copy => dispatch_shot(app, crate::shot::ShotMode::Copy),
                Action::Type => {
                    let app = app.clone();
                    if let Err(err) = app.clone().run_on_main_thread(move || open_type(&app)) {
                        eprintln!("[tip] hotkey dispatch: {err}");
                    }
                }
                Action::Settings => {
                    let app = app.clone();
                    if let Err(err) = app.clone().run_on_main_thread(move || open_settings(&app)) {
                        eprintln!("[tip] hotkey dispatch: {err}");
                    }
                }
                Action::Record => {
                    let app = app.clone();
                    if let Err(err) = app.clone().run_on_main_thread(move || open_record(&app)) {
                        eprintln!("[tip] hotkey dispatch: {err}");
                    }
                }
                Action::Note => {
                    let app = app.clone();
                    if let Err(err) = app.clone().run_on_main_thread(move || open_note(&app)) {
                        eprintln!("[tip] hotkey dispatch: {err}");
                    }
                }
                Action::Board => {
                    let app = app.clone();
                    if let Err(err) = app.clone().run_on_main_thread(move || toggle_board(&app)) {
                        eprintln!("[tip] hotkey dispatch: {err}");
                    }
                }
                Action::Todo => open_todo(&app),
                Action::Radial => {
                    let app = app.clone();
                    if let Err(err) = app.clone().run_on_main_thread(move || open_radial(&app)) {
                        eprintln!("[tip] hotkey dispatch: {err}");
                    }
                }
            }
        })
        .build()
}

#[derive(Clone, Copy)]
enum Action {
    Selection,
    Annotate,
    Screenshot,
    InPlace,
    Copy,
    Type,
    Settings,
    Record,
    Note,
    Board,
    Todo,
    Radial,
}

fn dispatch_shot<R: Runtime>(app: AppHandle<R>, mode: crate::shot::ShotMode) {
    if let Err(err) = app
        .clone()
        .run_on_main_thread(move || start_shot(&app, mode))
    {
        eprintln!("[tip] hotkey dispatch: {err}");
    }
}

pub(crate) fn run_selection<R: Runtime>(app: AppHandle<R>) {
    spawn_selection(app);
}

pub(crate) fn open_type<R: Runtime>(app: &AppHandle<R>) {
    if let Err(err) = crate::window::show_translate(app, String::new(), "type".to_string(), false) {
        eprintln!("[tip] 输入翻译: {err}");
    }
}

pub(crate) fn open_settings<R: Runtime>(app: &AppHandle<R>) {
    if let Err(err) = crate::window::show(app, "settings") {
        eprintln!("[tip] 打开设置: {err}");
    }
}

/// 录屏: a running recording stops; otherwise pick a region first.
pub(crate) fn open_record<R: Runtime>(app: &AppHandle<R>) {
    #[cfg(any(windows, target_os = "macos"))]
    {
        if crate::recorder::is_recording() {
            crate::recorder::stop(app.clone(), true);
            return;
        }
        if crate::window::pass_gate(app, false).is_err() {
            return;
        }
        start_shot(app, crate::shot::ShotMode::Record);
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    crate::window::show_toast(app, "录屏只支持 Windows 和 macOS", None);
}

pub(crate) fn open_note<R: Runtime>(app: &AppHandle<R>) {
    crate::notes::create_later(app);
}

/// 待办: slide the panel in, or away when it is already open.
pub(crate) fn open_todo<R: Runtime>(app: &AppHandle<R>) {
    crate::todo::toggle_later(app);
}

/// 超级快捷键: a press while the ring is open closes it.
pub(crate) fn open_radial<R: Runtime>(app: &AppHandle<R>) {
    if let Err(err) = crate::radial::toggle(app) {
        eprintln!("[tip] 超级快捷键: {err}");
        crate::window::show_toast(app, err, None);
    }
}

pub(crate) fn toggle_board<R: Runtime>(app: &AppHandle<R>) {
    if let Err(err) = crate::board::toggle(app) {
        eprintln!("[tip] 屏幕画板: {err}");
        if !err.is_empty() {
            crate::window::show_toast(app, err, None);
        }
    }
}

fn start_shot<R: Runtime>(app: &AppHandle<R>, mode: crate::shot::ShotMode) {
    if let Err(err) = crate::shot::begin(app, mode) {
        eprintln!("[tip] 截图: {err}");
        crate::window::show_toast(app, err, None);
    }
}

static SELECTION_BUSY: AtomicBool = AtomicBool::new(false);

/// Read the selection off the hotkey window thread, then show the panel.
/// A second press while a read is in flight is ignored so a synthetic key-up
/// followed by Ctrl+C cannot re-fire Ctrl+Shift+T into another copy.
fn spawn_selection<R: Runtime>(app: AppHandle<R>) {
    if SELECTION_BUSY.swap(true, Ordering::SeqCst) {
        eprintln!("[tip] 划词仍在读取上一次选区，已忽略这次快捷键");
        crate::clipboard::note_selection_log("ignored: capture already running");
        return;
    }
    std::thread::spawn(move || {
        struct BusyGuard;
        impl Drop for BusyGuard {
            fn drop(&mut self) {
                // Injected Ctrl can re-post the hotkey while Shift and T are
                // still physically down. Keep ignoring that echo briefly.
                std::thread::sleep(std::time::Duration::from_millis(300));
                SELECTION_BUSY.store(false, Ordering::SeqCst);
            }
        }
        let _busy = BusyGuard;
        crate::clipboard::pin_selection_target();
        let disarm = app.clone();
        if let Err(err) = app.clone().run_on_main_thread(move || {
            set_translate_focusable(&disarm, false);
        }) {
            eprintln!("[tip] hotkey dispatch: {err}");
        }
        let captured = crate::clipboard::read_selection();
        let show = app.clone();
        if let Err(err) = app.run_on_main_thread(move || {
            set_translate_focusable(&show, true);
            present_selection(&show, captured);
        }) {
            eprintln!("[tip] hotkey dispatch: {err}");
        }
    });
}

fn set_translate_focusable<R: Runtime>(app: &AppHandle<R>, focusable: bool) {
    let Some(window) = app.get_webview_window("translate") else {
        return;
    };
    if let Err(err) = window.set_focusable(focusable) {
        eprintln!("[tip] translate focusable={focusable}: {err}");
    }
}

fn present_selection<R: Runtime>(
    app: &AppHandle<R>,
    captured: Result<crate::clipboard::CapturedSelection, String>,
) {
    eprintln!("[tip] hotkey selection");
    // A miss caused by missing Accessibility has its own origin, so the panel
    // can explain which permission to grant instead of showing a bare empty box.
    let miss_origin = || {
        if crate::clipboard::accessibility_trusted() {
            "empty".to_string()
        } else {
            "empty-no-accessibility".to_string()
        }
    };
    let (text, origin) = match captured {
        Ok(captured) if !captured.text.trim().is_empty() => {
            (captured.text, captured.origin.to_string())
        }
        Ok(_) => {
            eprintln!("[tip] 没有读到选中的文字 / selection miss");
            (String::new(), miss_origin())
        }
        Err(err) => {
            eprintln!(
                "[tip] 没有读到选中的文字 / selection miss: {err} (log: %APPDATA%\\app.tip.translate\\logs\\selection.log)"
            );
            (String::new(), miss_origin())
        }
    };
    let enabled = selection_auto_translate_enabled(app);
    let auto = should_auto_translate(enabled, &text, &origin);
    if let Err(err) = crate::window::show_translate(app, text, origin, auto) {
        eprintln!("[tip] could not show translate window: {err}");
    }
}

fn selection_auto_translate_enabled<R: Runtime>(app: &AppHandle<R>) -> bool {
    let Ok(dir) = app.path().app_config_dir() else {
        return true;
    };
    match crate::config::load_from(&dir.join("config.json")) {
        Ok(config) => config.auto_translate_on_selection,
        Err(err) => {
            eprintln!("[tip] 读不到自动翻译开关，按打开处理 / auto-translate defaults on: {err}");
            true
        }
    }
}

/// Non-empty selection, clipboard fallback, or OCR text, and only when the switch is on.
pub fn should_auto_translate(enabled: bool, text: &str, origin: &str) -> bool {
    enabled
        && !text.trim().is_empty()
        && matches!(origin, "selection" | "clipboard-fallback" | "ocr")
}

/// Load the saved shortcuts and register them. A parse or OS failure is logged
/// and does not stop the app. Call again after the config is saved.
pub fn apply<R: Runtime>(app: &AppHandle<R>) -> Result<(), String> {
    let config = match app.path().app_config_dir() {
        Ok(dir) => crate::config::load_from(&dir.join("config.json")).unwrap_or_default(),
        Err(_) => crate::config::AppConfig::default(),
    };
    let mut live = LiveHotkeys {
        selection: None,
        annotate: None,
        screenshot: None,
        inplace: None,
        copy: None,
        type_in: None,
        settings: None,
        record: None,
        note: None,
        board: None,
        todo: None,
        radial: None,
        registered: Vec::new(),
    };
    unregister_current(app);
    register_one(
        app,
        &config.hotkey,
        &mut live.selection,
        &mut live.registered,
    );
    register_one(
        app,
        &config.annotate_hotkey,
        &mut live.annotate,
        &mut live.registered,
    );
    register_one(
        app,
        &config.screenshot_hotkey,
        &mut live.screenshot,
        &mut live.registered,
    );
    register_one(
        app,
        &config.inplace_hotkey,
        &mut live.inplace,
        &mut live.registered,
    );
    register_one(
        app,
        &config.ocr_copy_hotkey,
        &mut live.copy,
        &mut live.registered,
    );
    register_one(
        app,
        &config.type_hotkey,
        &mut live.type_in,
        &mut live.registered,
    );
    register_one(
        app,
        &config.settings_hotkey,
        &mut live.settings,
        &mut live.registered,
    );
    register_one(app, &config.record_hotkey, &mut live.record, &mut live.registered);
    register_one(app, &config.note_hotkey, &mut live.note, &mut live.registered);
    register_one(app, &config.board_hotkey, &mut live.board, &mut live.registered);
    register_one(app, &config.todo_hotkey, &mut live.todo, &mut live.registered);
    // 超级快捷键 may be a mouse chord such as Cmd+Click; everything else is a
    // keyboard combo.
    let radial_click = parse_mouse_chord(&config.radial_hotkey);
    if radial_click.is_none() {
        register_one(app, &config.radial_hotkey, &mut live.radial, &mut live.registered);
    }
    *LIVE.lock().unwrap_or_else(|err| err.into_inner()) = live;
    crate::mousechord::apply(app, radial_click);
    crate::tray::rebuild(app);
    Ok(())
}

fn unregister_current<R: Runtime>(app: &AppHandle<R>) {
    let registered = {
        let mut live = LIVE.lock().unwrap_or_else(|err| err.into_inner());
        std::mem::take(&mut live.registered)
    };
    for shortcut in registered {
        if let Err(err) = app.global_shortcut().unregister(shortcut) {
            eprintln!("[tip] hotkey unregister: {err}");
        }
    }
}

fn register_one<R: Runtime>(
    app: &AppHandle<R>,
    raw: &str,
    slot: &mut Option<Shortcut>,
    registered: &mut Vec<Shortcut>,
) {
    if raw.trim().is_empty() {
        return;
    }
    let shortcut = match parse_shortcut(raw) {
        Ok(shortcut) => shortcut,
        Err(err) => {
            eprintln!("[tip] {err}");
            return;
        }
    };
    if registered.contains(&shortcut) {
        eprintln!("[tip] 快捷键「{raw}」和另一项重复，已跳过");
        return;
    }
    match app.global_shortcut().register(shortcut) {
        Ok(()) => {
            eprintln!("[tip] registered {raw}");
            registered.push(shortcut);
            *slot = Some(shortcut);
        }
        Err(err) => {
            eprintln!("[tip] hotkey registration failed for {raw}: {err}");
            #[cfg(target_os = "macos")]
            {
                eprintln!(
                    "[tip] 辅助功能未授权。打开「系统设置 → 隐私与安全性 → 辅助功能」，勾选 Tip。开发时勾选 src-tauri/target/debug/tip 和启动它的终端，然后重新运行 npm run tauri dev。"
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn label_matches_this_platform() {
        let label = live_hotkey_label();
        #[cfg(target_os = "macos")]
        assert_eq!(label, "Cmd+Shift+T");
        #[cfg(not(target_os = "macos"))]
        assert_eq!(label, "Ctrl+Shift+T");
        assert_ne!(default_selection_hotkey(), default_screenshot_hotkey());
        assert_ne!(default_screenshot_hotkey(), default_ocr_copy_hotkey());
        assert_ne!(default_screenshot_hotkey(), default_inplace_hotkey());
        assert_ne!(default_annotate_hotkey(), default_screenshot_hotkey());
    }

    #[test]
    fn shortcuts_parse_and_the_defaults_differ() {
        let selection = parse_shortcut(default_selection_hotkey()).unwrap();
        let annotate = parse_shortcut(default_annotate_hotkey()).unwrap();
        let shot = parse_shortcut(default_screenshot_hotkey()).unwrap();
        let inplace = parse_shortcut(default_inplace_hotkey()).unwrap();
        let copy = parse_shortcut(default_ocr_copy_hotkey()).unwrap();
        let unique = [selection, annotate, shot, inplace, copy];
        for (index, shortcut) in unique.iter().enumerate() {
            assert!(!unique[..index].contains(shortcut));
        }
        assert!(parse_shortcut("Cmd+Option+D").is_ok());
        assert!(parse_shortcut("Ctrl+Alt+O").is_ok());
        assert!(parse_shortcut("not a hotkey").is_err());
    }

    #[test]
    fn auto_translate_only_for_a_real_capture() {
        assert!(should_auto_translate(true, "Hello", "selection"));
        assert!(should_auto_translate(true, "Hello", "clipboard-fallback"));
        assert!(should_auto_translate(true, "你好", "ocr"));
        assert!(!should_auto_translate(false, "Hello", "selection"));
        assert!(!should_auto_translate(false, "你好", "ocr"));
        assert!(!should_auto_translate(true, "   ", "selection"));
        assert!(!should_auto_translate(true, "", "empty"));
        assert!(!should_auto_translate(true, "Hello", "empty"));
        assert!(!should_auto_translate(true, "Hello", "sample"));
    }
}
