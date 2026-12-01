//! 置顶 on macOS: a borderless always-on-top webview holding a screenshot.
//!
//! Same behaviour as the Windows pin (`annotate_win::pin`): drag to move, the
//! wheel zooms, ⌘+wheel or the bar on the right sets the transparency,
//! double-click, Esc or the close button closes it, ⌘C / ⌘S copy and save,
//! and the right-click menu sets the border, its colour and the transparency.
//! The page (`PinView`) draws the image and the border and fades them; the
//! window itself stays opaque to the mouse, so a fully transparent pin can
//! still be dragged and its bar still shows. This side owns the pixels and
//! the window size.

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::Serialize;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::{
    AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, Runtime, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder, Window,
};

/// Where a pin opens: the image's top-left in the monitor's physical pixels,
/// that monitor's scale, and the largest size it may open at, in points.
#[derive(Clone, Copy)]
pub struct Place {
    pub x: i32,
    pub y: i32,
    pub scale: f64,
    pub max_w: f64,
    pub max_h: f64,
}

struct Pin {
    rgba: Vec<u8>,
    w: u32,
    h: u32,
    /// Device-pixel ratio the pixels were captured at; zoom 1 shows them 1:1.
    scale: f64,
    zoom: f64,
    /// Border width in points.
    border: i32,
    color: u32,
    /// Transparency in percent, 0..=100; 100 shows nothing but the controls.
    transparency: u32,
    max_w: f64,
    max_h: f64,
}

#[derive(Clone, Copy)]
struct Style {
    border: i32,
    color: u32,
}

static PINS: Mutex<Option<HashMap<String, Pin>>> = Mutex::new(None);
/// The last border choice is reused for the next pin, as on Windows.
static STYLE: Mutex<Style> = Mutex::new(Style { border: 2, color: 0x00f5_9e42 });
static NEXT: AtomicU64 = AtomicU64::new(1);

const BORDER_STEPS: [(i32, &str); 4] = [(0, "无"), (1, "细"), (2, "中"), (4, "粗")];
const BORDER_COLORS: [(u32, &str); 6] = [
    (0x00f5_9e42, "橙"),
    (0x003b_82f6, "蓝"),
    (0x00ef_4444, "红"),
    (0x0022_c55e, "绿"),
    (0x00ff_ffff, "白"),
    (0x0018_181b, "黑"),
];
const MENU_TRANSPARENCY: [u32; 4] = [0, 20, 40, 60];
/// `NSFloatingWindowLevel`: above ordinary windows, below the screenshot overlay.
const LEVEL: isize = 3;

fn with_pins<T>(body: impl FnOnce(&mut HashMap<String, Pin>) -> T) -> T {
    let mut guard = PINS.lock().unwrap_or_else(|err| err.into_inner());
    body(guard.get_or_insert_with(HashMap::new))
}

fn with_pin<T>(label: &str, body: impl FnOnce(&mut Pin) -> T) -> Result<T, String> {
    with_pins(|pins| pins.get_mut(label).map(body)).ok_or_else(|| "置顶窗口已经关闭".to_string())
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PinInfo {
    width: u32,
    height: u32,
    border: i32,
    color: u32,
    transparency: u32,
}

fn info(pin: &Pin) -> PinInfo {
    PinInfo { width: pin.w, height: pin.h, border: pin.border, color: pin.color, transparency: pin.transparency }
}

/// Image size in points at the pin's zoom, plus the border on each side.
fn outer_size(pin: &Pin) -> (f64, f64) {
    let border = f64::from(pin.border.max(0)) * 2.0;
    let w = (f64::from(pin.w) / pin.scale * pin.zoom).round().max(32.0);
    let h = (f64::from(pin.h) / pin.scale * pin.zoom).round().max(32.0);
    (w + border, h + border)
}

/// Zoom that fits `w × h` pixels into the place, never above 1.
fn fit_zoom(w: u32, h: u32, place: &Place) -> f64 {
    let w_pt = f64::from(w) / place.scale;
    let h_pt = f64::from(h) / place.scale;
    (place.max_w / w_pt).min(place.max_h / h_pt).clamp(0.05, 1.0)
}

/// Opens a pin of straight-RGBA `rgba`. Main thread: it sets the AppKit window level.
pub fn open<R: Runtime>(app: &AppHandle<R>, rgba: Vec<u8>, w: u32, h: u32, place: Place) -> Result<(), String> {
    if w == 0 || h == 0 || rgba.len() < w as usize * h as usize * 4 {
        return Err("截图数据无效".into());
    }
    let scale = crate::geom::sane_scale(place.scale);
    let place = Place { scale, ..place };
    let style = *STYLE.lock().unwrap_or_else(|err| err.into_inner());
    let pin = Pin {
        rgba,
        w,
        h,
        scale,
        zoom: fit_zoom(w, h, &place),
        border: style.border,
        color: style.color,
        transparency: 0,
        max_w: place.max_w,
        max_h: place.max_h,
    };
    let (outer_w, outer_h) = outer_size(&pin);
    let border = f64::from(pin.border);
    let label = format!("pin-{}", NEXT.fetch_add(1, Ordering::SeqCst));
    with_pins(|pins| pins.insert(label.clone(), pin));
    let built = WebviewWindowBuilder::new(app, &label, WebviewUrl::App("index.html?window=pin".into()))
        .title("Tip 置顶")
        .decorations(false)
        .transparent(true)
        .shadow(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .accept_first_mouse(true)
        .inner_size(outer_w, outer_h)
        .position(f64::from(place.x) / scale - border, f64::from(place.y) / scale - border)
        .visible(false)
        .on_menu_event(on_menu)
        .build();
    let window = match built {
        Ok(window) => window,
        Err(err) => {
            with_pins(|pins| pins.remove(&label));
            return Err(format!("无法置顶截图：{err}"));
        }
    };
    crate::window::suppress_window_transitions(&window);
    let gone = label.clone();
    window.on_window_event(move |event| {
        if matches!(event, tauri::WindowEvent::Destroyed) {
            with_pins(|pins| pins.remove(&gone));
        }
    });
    if let Ok(ns) = window.ns_window() {
        use objc::{msg_send, sel, sel_impl};
        let ns = ns as cocoa::base::id;
        unsafe {
            let _: () = msg_send![ns, setLevel: LEVEL];
            // canJoinAllSpaces | fullScreenAuxiliary: stays put across Spaces.
            let _: () = msg_send![ns, setCollectionBehavior: 1usize | 256usize];
            // Clear pixels would otherwise let clicks through to the window below.
            let _: () = msg_send![ns, setIgnoresMouseEvents: cocoa::base::NO];
        }
    }
    crate::shot::log_note(&format!("pin open {label} {w}x{h}"));
    Ok(())
}

/// The page shows itself once the image is drawn, so it never flashes empty.
#[tauri::command]
pub fn pin_info(window: WebviewWindow) -> Result<PinInfo, String> {
    with_pin(window.label(), |pin| info(pin))
}

/// The pixels as straight RGBA, `width × height`.
#[tauri::command]
pub fn pin_bitmap(window: WebviewWindow) -> Result<tauri::ipc::Response, String> {
    with_pin(window.label(), |pin| tauri::ipc::Response::new(pin.rgba.clone()))
}

/// Multiply the zoom by `factor`, keeping the window's centre. The new zoom in percent.
#[tauri::command]
pub fn pin_zoom(window: WebviewWindow, factor: f64) -> Result<u32, String> {
    if !factor.is_finite() || factor <= 0.0 {
        return Err("缩放比例无效".into());
    }
    let percent = with_pin(window.label(), |pin| {
        pin.zoom = (pin.zoom * factor).clamp(0.05, 8.0);
        // Never more than twice the screen, as on Windows.
        let w_pt = f64::from(pin.w) / pin.scale;
        let h_pt = f64::from(pin.h) / pin.scale;
        let cap = (pin.max_w * 2.0 / w_pt).min(pin.max_h * 2.0 / h_pt);
        if pin.zoom > cap {
            pin.zoom = cap.max(0.05);
        }
        (pin.zoom * 100.0).round() as u32
    })?;
    resize(&window)?;
    Ok(percent)
}

/// Transparency in percent, 0..=100. Returns the value applied.
#[tauri::command]
pub fn pin_transparency(window: WebviewWindow, value: u32) -> Result<u32, String> {
    let value = value.min(100);
    with_pin(window.label(), |pin| pin.transparency = value)?;
    set_shadow(window.ns_window(), value);
    Ok(value)
}

#[tauri::command]
pub fn pin_copy(window: WebviewWindow) -> Result<(), String> {
    copy(window.label())
}

/// `false` when the save panel was cancelled.
#[tauri::command]
pub fn pin_save(app: AppHandle, window: WebviewWindow) -> Result<bool, String> {
    save(&app, window.label())
}

#[tauri::command]
pub fn pin_close(window: WebviewWindow) {
    let _ = window.destroy();
}

#[tauri::command]
pub fn pin_menu(window: WebviewWindow) -> Result<(), String> {
    let menu = build_menu(&window)?;
    window.popup_menu(&menu).map_err(|err| err.to_string())
}

fn copy(label: &str) -> Result<(), String> {
    let png = with_pin(label, |pin| crate::pixels::encode_png(&pin.rgba, pin.w, pin.h))??;
    crate::clipboard::write_png(&png)
}

fn save<R: Runtime>(app: &AppHandle<R>, label: &str) -> Result<bool, String> {
    let png = with_pin(label, |pin| crate::pixels::encode_png(&pin.rgba, pin.w, pin.h))??;
    let dir = crate::annotate_mac::save_dir(app);
    let _ = std::fs::create_dir_all(&dir);
    let name = crate::annotate_mac::stamp_name();
    let Some(path) = crate::annotate_mac::choose_save_path(&dir, &name, "保存截图", "png") else {
        return Ok(false);
    };
    std::fs::write(&path, &png).map_err(|err| format!("保存失败：{err}"))?;
    if let Some(parent) = path.parent() {
        crate::annotate_mac::remember_dir(app, parent);
    }
    Ok(true)
}

/// Apply the zoom and border to the window, keeping its centre.
fn resize<R: Runtime>(window: &WebviewWindow<R>) -> Result<(), String> {
    let (w, h) = with_pin(window.label(), |pin| outer_size(pin))?;
    let scale = window.scale_factor().map_err(|err| err.to_string())?;
    let pos = window.outer_position().map_err(|err| err.to_string())?.to_logical::<f64>(scale);
    let size = window.outer_size().map_err(|err| err.to_string())?.to_logical::<f64>(scale);
    let cx = pos.x + size.width / 2.0;
    let cy = pos.y + size.height / 2.0;
    // Size first: macOS resizes about the bottom-left corner.
    window.set_size(LogicalSize::new(w, h)).map_err(|err| err.to_string())?;
    window
        .set_position(LogicalPosition::new((cx - w / 2.0).round(), (cy - h / 2.0).round()))
        .map_err(|err| err.to_string())
}

/// The shadow follows the window's pixels and would outline a faded pin, so
/// only an opaque pin has one.
fn set_shadow(ns: tauri::Result<*mut std::ffi::c_void>, transparency: u32) {
    use objc::{msg_send, sel, sel_impl};
    if let Ok(ns) = ns {
        let ns = ns as cocoa::base::id;
        let shadow = if transparency == 0 { cocoa::base::YES } else { cocoa::base::NO };
        unsafe {
            let _: () = msg_send![ns, setHasShadow: shadow];
        }
    }
}

/// Item ids are `<label>|<command>`: every window's menu listener sees every
/// menu event, so each pin acts only on its own.
fn build_menu<R: Runtime>(window: &WebviewWindow<R>) -> Result<Menu<R>, String> {
    let label = window.label();
    let (border, color, transparency) = with_pin(label, |pin| (pin.border, pin.color, pin.transparency))?;
    let id = |command: String| format!("{label}|{command}");
    let err = |err: tauri::Error| err.to_string();
    let app = window.app_handle();
    let copy = MenuItem::with_id(app, id("copy".into()), "复制", true, Some("CmdOrCtrl+C")).map_err(err)?;
    let save = MenuItem::with_id(app, id("save".into()), "保存…", true, Some("CmdOrCtrl+S")).map_err(err)?;
    let close = MenuItem::with_id(app, id("close".into()), "关闭", true, Some("Escape")).map_err(err)?;
    let borders = Submenu::with_id(app, id("borders".into()), "边框", true).map_err(err)?;
    for (dip, name) in BORDER_STEPS {
        let item = CheckMenuItem::with_id(app, id(format!("border:{dip}")), name, true, border == dip, None::<&str>)
            .map_err(err)?;
        borders.append(&item).map_err(err)?;
    }
    let colors = Submenu::with_id(app, id("colors".into()), "颜色", true).map_err(err)?;
    for (rgb, name) in BORDER_COLORS {
        let checked = border > 0 && color == rgb;
        let item = CheckMenuItem::with_id(app, id(format!("color:{rgb:06x}")), name, true, checked, None::<&str>)
            .map_err(err)?;
        colors.append(&item).map_err(err)?;
    }
    let clears = Submenu::with_id(app, id("clears".into()), "透明度", true).map_err(err)?;
    for value in MENU_TRANSPARENCY {
        let checked = transparency == value;
        let item = CheckMenuItem::with_id(app, id(format!("clear:{value}")), format!("{value}%"), true, checked, None::<&str>)
            .map_err(err)?;
        clears.append(&item).map_err(err)?;
    }
    let sep = || PredefinedMenuItem::separator(app).map_err(err);
    Menu::with_items(app, &[&copy, &save, &sep()?, &borders, &colors, &clears, &sep()?, &close]).map_err(err)
}

#[derive(Clone, Serialize)]
struct Hint {
    text: String,
}

fn on_menu<R: Runtime>(window: &Window<R>, event: tauri::menu::MenuEvent) {
    let Some((label, command)) = event.id.as_ref().split_once('|') else {
        return;
    };
    if label != window.label() {
        return;
    }
    let Some(webview) = window.app_handle().get_webview_window(label) else {
        return;
    };
    let hint = |text: &str| {
        let _ = webview.emit_to(label, "tip:pin-hint", Hint { text: text.into() });
    };
    match command {
        "copy" => match copy(label) {
            Ok(()) => hint("已复制"),
            Err(err) => hint(&err),
        },
        "save" => match save(window.app_handle(), label) {
            Ok(true) => hint("已保存"),
            Ok(false) => {}
            Err(err) => hint(&err),
        },
        "close" => {
            let _ = webview.destroy();
        }
        _ => {
            if let Some(value) = command.strip_prefix("clear:").and_then(|value| value.parse::<u32>().ok()) {
                let value = value.min(100);
                if with_pin(label, |pin| pin.transparency = value).is_ok() {
                    set_shadow(window.ns_window(), value);
                    hint(&format!("透明度 {value}%"));
                }
                emit_style(&webview);
                return;
            }
            let border = command.strip_prefix("border:").and_then(|value| value.parse::<i32>().ok());
            let color = command.strip_prefix("color:").and_then(|value| u32::from_str_radix(value, 16).ok());
            if border.is_none() && color.is_none() {
                return;
            }
            let styled = with_pin(label, |pin| {
                if let Some(border) = border {
                    pin.border = border;
                }
                if let Some(color) = color {
                    pin.color = color;
                    // Picking a colour on a borderless pin shows the border.
                    if pin.border == 0 {
                        pin.border = 2;
                    }
                }
                Style { border: pin.border, color: pin.color }
            });
            if let Ok(style) = styled {
                *STYLE.lock().unwrap_or_else(|err| err.into_inner()) = style;
                let _ = resize(&webview);
                emit_style(&webview);
            }
        }
    }
}

fn emit_style<R: Runtime>(window: &WebviewWindow<R>) {
    if let Ok(info) = with_pin(window.label(), |pin| info(pin)) {
        let _ = window.emit_to(window.label(), "tip:pin-style", info);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pin(w: u32, h: u32, scale: f64, zoom: f64, border: i32) -> Pin {
        Pin {
            rgba: Vec::new(),
            w,
            h,
            scale,
            zoom,
            border,
            color: 0,
            transparency: 0,
            max_w: 1000.0,
            max_h: 800.0,
        }
    }

    #[test]
    fn a_retina_pin_opens_at_its_point_size_plus_the_border() {
        assert_eq!(outer_size(&pin(400, 200, 2.0, 1.0, 2)), (204.0, 104.0));
        assert_eq!(outer_size(&pin(400, 200, 2.0, 0.5, 0)), (100.0, 50.0));
    }

    #[test]
    fn a_tall_long_screenshot_is_fitted_to_the_screen() {
        let place = Place { x: 0, y: 0, scale: 2.0, max_w: 1000.0, max_h: 800.0 };
        assert_eq!(fit_zoom(400, 200, &place), 1.0);
        assert!((fit_zoom(800, 16_000, &place) - 0.1).abs() < 1e-9);
    }
}
