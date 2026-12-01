//! 外观: the dark or light theme from settings.
//!
//! The pages switch on `data-theme`; this side tells the system, so native
//! parts follow too: Mica and DWM blur on Windows, the NSAppearance of
//! scrollbars, menus, and window shadows on macOS, and the [`crate::palette`]
//! the native toolbars and panels paint with.

use tauri::{AppHandle, Manager, Runtime, Theme};

fn parse(name: &str) -> Theme {
    if name == "light" { Theme::Light } else { Theme::Dark }
}

/// Apply the theme to the app and every open window.
pub fn apply<R: Runtime>(app: &AppHandle<R>, name: &str) {
    set(app, parse(name));
}

fn set<R: Runtime>(app: &AppHandle<R>, theme: Theme) {
    crate::palette::set_light(theme == Theme::Light);
    app.set_theme(Some(theme));
    for window in app.webview_windows().values() {
        let _ = window.set_theme(Some(theme));
        crate::window::apply_windows_backdrop(window);
    }
}

/// The saved theme, read from `config.json`.
pub fn current<R: Runtime>(app: &AppHandle<R>) -> Theme {
    let config = match app.path().app_config_dir() {
        Ok(dir) => crate::config::load_from(&dir.join("config.json")).unwrap_or_default(),
        Err(_) => crate::config::AppConfig::default(),
    };
    parse(&config.theme)
}

pub fn apply_saved<R: Runtime>(app: &AppHandle<R>) {
    set(app, current(app));
}

/// Windows built after startup start from the system theme; each page load
/// puts its window on the saved one.
pub fn follow<R: Runtime>(window: &tauri::Window<R>) {
    let _ = window.set_theme(Some(current(window.app_handle())));
}
