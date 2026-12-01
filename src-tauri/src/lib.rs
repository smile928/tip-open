//! Tip core. Windows, tray, hotkeys, config, selection capture, screenshot
//! OCR, and translation through a primary engine then one backup.

mod annotate;
#[cfg(target_os = "macos")]
mod annotate_mac;
mod board;
mod brand;
#[cfg(windows)]
mod annotate_win;
mod editor_icons;
mod clipboard;
mod config;
mod dock;
#[cfg(windows)]
mod dxgi;
mod geom;
mod hotkey;
mod integrity;
mod inplace;
mod installer;
#[cfg(windows)]
mod longshot;
#[cfg(target_os = "macos")]
#[path = "longshot_mac.rs"]
mod longshot;
mod mousechord;
#[cfg(windows)]
mod native_overlay;
mod notes;
mod ocr;
mod ocr_panel;
mod palette;
#[cfg(target_os = "macos")]
mod pin_mac;
mod pixels;
mod radial;
mod record_common;
#[cfg(windows)]
mod recorder;
#[cfg(target_os = "macos")]
#[path = "recorder_mac.rs"]
mod recorder;
mod screenshot;
mod shot;
mod sync;
#[cfg(any(windows, target_os = "macos"))]
mod stitch;
mod theme;
mod todo;
mod translate;
mod tray;
mod traymenu;
mod update;
mod window;
mod winlist;

pub use clipboard::{read_selection, restore_clipboard};
pub use config::AppConfig;
pub use ocr::{OcrEngine, backend as ocr_backend};
pub use screenshot::{CaptureRegion, capture};
pub use translate::{TranslateRequest, Translator, UnconfiguredTranslator};
pub use window::{show_translate, show_translate_sample};

use serde::Serialize;
use tauri::Manager;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct PingResponse {
    ok: bool,
    version: String,
}

#[tauri::command]
fn ping() -> PingResponse {
    PingResponse {
        ok: true,
        version: env!("CARGO_PKG_VERSION").to_string(),
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg(windows)]
    {
        // Alpha 0 is the transparent WebView2 default. Set before any webview exists
        // so the capture overlay does not flash white.
        // set_var is unsafe on recent toolchains because it races other threads.
        // This runs before the app starts any of its own threads.
        unsafe { std::env::set_var("WEBVIEW2_DEFAULT_BACKGROUND_COLOR", "#00000000") };
    }
    let builder = tauri::Builder::default();
    // A menu-bar app does not take focus at launch. macOS 14+ holds even a
    // polite request until the first click on the app, which was the first
    // tray click: Tip came to the front and the menu closed as it opened.
    // Upstream tao still asked with `false`; vendor/tao skips the request.
    #[cfg(target_os = "macos")]
    let builder = builder.activate_ignoring_other_apps(false);
    #[cfg_attr(not(target_os = "macos"), allow(unused_mut))]
    let mut app = builder
        .plugin(hotkey::plugin())
        .on_page_load(|webview, payload| {
            if matches!(payload.event(), tauri::webview::PageLoadEvent::Started) {
                theme::follow(&webview.window());
            }
        })
        .setup(|app| {
            app.manage(window::TranslateBus::default());
            app.manage(window::ToastBus::default());
            theme::apply_saved(app.handle());
            integrity::install(app.handle());
            translate::cloud::init(app.handle());
            translate::local_free::init(app.handle());
            sync::start(app.handle());
            if let Err(err) = update::install(app.handle()) {
                eprintln!("[tip] update: {err}");
            }
            window::install_hide_on_close(app.handle())?;
            if let Err(err) = window::ensure_toast(app.handle()) {
                eprintln!("[tip] toast window: {err}");
            }
            shot::prewarm(app.handle());
            notes::restore(app.handle());
            board::prewarm(app.handle());
            todo::prewarm(app.handle());
            hotkey::apply(app.handle())?;
            if let Err(err) = traymenu::ensure(app.handle()) {
                eprintln!("[tip] 托盘菜单窗口: {err}");
            }
            if let Err(err) = radial::ensure(app.handle()) {
                eprintln!("[tip] 超级快捷键窗口: {err}");
            }
            if let Err(err) = tray::install(app.handle()) {
                eprintln!("[tip] tray unavailable: {err}");
            }
            if let Ok(label) = std::env::var("TIP_OPEN") {
                let label = label.trim();
                if !label.is_empty() {
                    if let Err(err) = window::show(app.handle(), label) {
                        eprintln!("[tip] TIP_OPEN={label}: {err}");
                    }
                }
            }
            eprintln!("[tip] ready");
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            ping,
            clipboard::open_accessibility_settings,
            config::load_config,
            config::save_config,
            window::show_window,
            window::pending_translate,
            translate::translate_text,
            translate::test_profile,
            translate::cloud::cloud_account,
            translate::cloud::cloud_sign_in,
            translate::cloud::cloud_sms_captcha,
            translate::cloud::cloud_sms_send,
            translate::cloud::cloud_sms_login,
            translate::cloud::cloud_login_captcha,
            translate::cloud::cloud_password_login,
            translate::cloud::cloud_phone_register,
            translate::cloud::cloud_password_reset,
            translate::cloud::cloud_update_profile,
            translate::cloud::cloud_update_avatar,
            translate::cloud::cloud_avatar,
            translate::cloud::cloud_sign_out,
            translate::cloud::cloud_usage,
            translate::cloud::cloud_plans,
            translate::cloud::cloud_redeem,
            translate::cloud::cloud_change_password,
            translate::cloud::cloud_delete_account,
            translate::cloud::cloud_feedback_unread,
            translate::cloud::cloud_feedback_list,
            translate::cloud::cloud_feedback_seen,
            translate::cloud::cloud_feedback_submit,
            translate::cloud::cloud_feedback_follow,
            sync::sync_status,
            sync::sync_export_key,
            sync::sync_import_key,
            sync::sync_remove_device,
            shot::begin_screenshot,
            shot::cancel_screenshot,
            shot::shot_copy_color,
            shot::editor_key_debug,
            shot::overlay_arm,
            shot::overlay_bmp,
            shot::overlay_note,
            shot::overlay_ready,
            shot::complete_screenshot,
            #[cfg(target_os = "macos")]
            annotate_mac::edit_begin,
            #[cfg(target_os = "macos")]
            annotate_mac::edit_pointer,
            #[cfg(target_os = "macos")]
            annotate_mac::edit_key,
            #[cfg(target_os = "macos")]
            annotate_mac::edit_text,
            #[cfg(target_os = "macos")]
            annotate_mac::edit_color,
            #[cfg(target_os = "macos")]
            annotate_mac::edit_glyphs,
            #[cfg(target_os = "macos")]
            annotate_mac::edit_focus,
            #[cfg(target_os = "macos")]
            annotate_mac::edit_choose_save,
            #[cfg(target_os = "macos")]
            annotate_mac::edit_export,
            #[cfg(target_os = "macos")]
            pin_mac::pin_info,
            #[cfg(target_os = "macos")]
            pin_mac::pin_bitmap,
            #[cfg(target_os = "macos")]
            pin_mac::pin_zoom,
            #[cfg(target_os = "macos")]
            pin_mac::pin_transparency,
            #[cfg(target_os = "macos")]
            pin_mac::pin_copy,
            #[cfg(target_os = "macos")]
            pin_mac::pin_save,
            #[cfg(target_os = "macos")]
            pin_mac::pin_close,
            #[cfg(target_os = "macos")]
            pin_mac::pin_menu,
            #[cfg(target_os = "macos")]
            longshot::long_state,
            #[cfg(target_os = "macos")]
            longshot::long_preview,
            #[cfg(target_os = "macos")]
            longshot::long_finish,
            ocr_panel::ocr_pending,
            ocr_panel::ocr_pin,
            ocr_panel::ocr_reread,
            ocr_panel::ocr_copy,
            ocr_panel::ocr_side,
            inplace::inplace_state,
            inplace::inplace_bmp,
            inplace::inplace_copy,
            inplace::inplace_painted,
            inplace::dismiss_inplace,
            window::pending_toast,
            window::pending_settings_prompt,
            update::check_update,
            update::pending_update,
            update::update_open_link,
            update::update_download,
            update::update_download_state,
            update::update_install,
            traymenu::tray_menu_ready,
            traymenu::tray_menu_snapshot,
            traymenu::tray_menu_dismiss,
            traymenu::tray_menu_choose,
            radial::radial_ready,
            radial::radial_snapshot,
            radial::radial_dismiss,
            radial::radial_choose,
            notes::note_get,
            notes::note_update,
            notes::note_set_pinned,
            notes::note_create,
            notes::note_delete,
            notes::note_picture,
            notes::note_view_picture,
            todo::todo_load,
            todo::todo_save,
            todo::todo_hide,
            todo::todo_shadow,
            todo::todo_reveal,
            todo::todo_toggle,
            todo::todo_resize,
            board::board_toggle,
            board::board_close,
            board::board_passthrough,
            #[cfg(any(windows, target_os = "macos"))]
            recorder::recorder_state,
            #[cfg(any(windows, target_os = "macos"))]
            recorder::recorder_pause,
            #[cfg(any(windows, target_os = "macos"))]
            recorder::recorder_audio,
            #[cfg(any(windows, target_os = "macos"))]
            recorder::recorder_stop,
            #[cfg(all(any(windows, target_os = "macos"), debug_assertions))]
            recorder::recorder_debug_start,
        ])
        .build(tauri::generate_context!())
        .expect("error while running Tip");
    // A menu-bar utility: no Dock icon or app switcher entry. Set before the
    // loop starts: tao applies its policy at launch, ahead of the config
    // windows. Set in `setup`, those webviews were made as a Regular
    // app and each asked to activate (see vendor/wry).
    #[cfg(target_os = "macos")]
    app.set_activation_policy(tauri::ActivationPolicy::Accessory);
    app.run(|_app, event| {
        #[cfg(windows)]
        if matches!(event, tauri::RunEvent::Exit) {
            dock::shutdown();
        }
        #[cfg(not(windows))]
        let _ = event;
    });
}
