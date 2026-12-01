//! In-place screenshot translation.
//!
//! After the selection is confirmed, a borderless window sits exactly on that
//! rectangle. Each OCR block is covered with the surrounding background color
//! and the translation is drawn in the box. Esc, a click outside, or 关闭
//! dismisses it.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use serde::Serialize;
use tauri::{
    AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, Runtime, WebviewUrl,
    WebviewWindowBuilder, WindowEvent,
};

use crate::geom::PxRect;

struct Frame {
    nonce: u64,
    bmp: Vec<u8>,
    rgba: Vec<u8>,
    width: u32,
    height: u32,
    blocks: Vec<InplaceBlock>,
    translations: Vec<String>,
}

static FRAME: Mutex<Option<Frame>> = Mutex::new(None);
static NEXT: AtomicU64 = AtomicU64::new(1);
static ARMED: AtomicBool = AtomicBool::new(false);
static HOOKED: AtomicBool = AtomicBool::new(false);
/// Nonce the window was last made visible for.
static REVEALED: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct InplaceOpen {
    nonce: u64,
    width: u32,
    height: u32,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct InplaceBlock {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    source: String,
    translation: String,
    bg: [u8; 3],
    fg: [u8; 3],
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct InplaceReady {
    nonce: u64,
    blocks: Vec<InplaceBlock>,
}

pub fn start<R: Runtime>(
    app: &AppHandle<R>,
    origin_x: i32,
    origin_y: i32,
    scale: f64,
    rect: PxRect,
    rgba: Vec<u8>,
) {
    let width = rect.width;
    let height = rect.height;
    let need = width as usize * height as usize * 4;
    if rgba.len() < need || width == 0 || height == 0 {
        crate::window::show_toast(app, "选区无效", None);
        return;
    }
    let bgra = rgba_as_bgra(&rgba);
    let Ok(bmp) = crate::pixels::encode_bmp_bgra(&bgra, width, height) else {
        crate::window::show_toast(app, "无法显示原位翻译", None);
        return;
    };
    let nonce = NEXT.fetch_add(1, Ordering::Relaxed);
    *lock() = Some(Frame {
        nonce,
        bmp,
        rgba,
        width,
        height,
        blocks: Vec::new(),
        translations: Vec::new(),
    });
    let app = app.clone();
    std::thread::spawn(move || {
        if let Err(err) = show_window(&app, origin_x, origin_y, scale, rect, nonce) {
            eprintln!("[tip] 原位翻译: {err}");
            crate::window::show_toast(&app, err, None);
            return;
        }
        fill(&app, nonce, origin_x, origin_y, rect);
    });
}

fn fill<R: Runtime>(app: &AppHandle<R>, nonce: u64, origin_x: i32, origin_y: i32, rect: PxRect) {
    let config = load_config(app);
    let dirs = runtime_dirs(app);
    let (rgba, width, height) = {
        let guard = lock();
        let Some(frame) = guard.as_ref() else {
            return;
        };
        if frame.nonce != nonce {
            return;
        }
        (frame.rgba.clone(), frame.width, frame.height)
    };
    let recognized = match crate::ocr::recognize_blocks(
        &rgba,
        width,
        height,
        &config.ocr_language,
        &config.ocr_engine,
        &dirs,
    ) {
        Ok(recognized) => recognized,
        Err(err) => {
            fail(app, nonce, err, origin_x, origin_y, rect);
            return;
        }
    };
    if let Some(notice) = recognized.notice {
        crate::window::show_toast(
            app,
            notice,
            Some((origin_x + rect.x as i32, origin_y + rect.y as i32)),
        );
    }
    let lines: Vec<_> = recognized
        .lines
        .into_iter()
        .filter(|line| !line.text.trim().is_empty())
        .filter(|line| line.width >= 2.0 && line.height >= 2.0)
        .collect();
    if lines.is_empty() {
        fail(
            app,
            nonce,
            "没有识别到文字".into(),
            origin_x,
            origin_y,
            rect,
        );
        return;
    }
    let sources: Vec<String> = lines
        .iter()
        .map(|line| line.text.trim().to_string())
        .collect();
    let translated = match translate_blocks(&config, &sources) {
        Ok(translated) => translated,
        Err(err) => {
            fail(app, nonce, err, origin_x, origin_y, rect);
            return;
        }
    };
    let blocks: Vec<InplaceBlock> = lines
        .iter()
        .zip(translated.iter())
        .map(|(line, translation)| {
            let (bg, fg) = patch_style(
                &rgba,
                width,
                height,
                line.x,
                line.y,
                line.width,
                line.height,
            );
            InplaceBlock {
                x: line.x,
                y: line.y,
                width: line.width,
                height: line.height,
                source: line.text.trim().to_string(),
                translation: translation.clone(),
                bg,
                fg,
            }
        })
        .collect();
    {
        let mut guard = lock();
        let Some(frame) = guard.as_mut() else {
            return;
        };
        if frame.nonce != nonce {
            return;
        }
        frame.translations = translated;
        frame.blocks = blocks.clone();
    }
    let Some(window) = app.get_webview_window("inplace") else {
        return;
    };
    let _ = window.emit("tip:inplace-ready", InplaceReady { nonce, blocks });
}

fn fail<R: Runtime>(
    app: &AppHandle<R>,
    nonce: u64,
    message: String,
    origin_x: i32,
    origin_y: i32,
    rect: PxRect,
) {
    let current = lock().as_ref().map(|frame| frame.nonce);
    if current != Some(nonce) {
        return;
    }
    crate::window::show_toast(
        app,
        message,
        Some((origin_x + rect.x as i32, origin_y + rect.y as i32)),
    );
    dismiss(app);
}

fn show_window<R: Runtime>(
    app: &AppHandle<R>,
    origin_x: i32,
    origin_y: i32,
    scale: f64,
    rect: PxRect,
    nonce: u64,
) -> Result<(), String> {
    let scale = crate::geom::sane_scale(scale);
    let x = origin_x + rect.x as i32;
    let y = origin_y + rect.y as i32;
    let window = if let Some(window) = app.get_webview_window("inplace") {
        window
    } else {
        let window = WebviewWindowBuilder::new(
            app,
            "inplace",
            WebviewUrl::App("index.html?window=inplace".into()),
        )
        .title("Tip")
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .visible(false)
        .focused(false)
        .inner_size(rect.width as f64 / scale, rect.height as f64 / scale)
        .build()
        .map_err(|err| err.to_string())?;
        hook_dismiss(&window);
        window
    };
    crate::window::suppress_window_transitions(&window);
    // Size before position: macOS resizes about the bottom-left corner, so
    // resizing after placing moved the top edge by the change in height.
    let _ = window.set_size(PhysicalSize::new(rect.width, rect.height));
    let _ = window.set_position(PhysicalPosition::new(x, y));
    ARMED.store(false, Ordering::SeqCst);
    // Shown transparent until the page reports the new frame painted
    // (`inplace_painted`). Shown opaque, it first flashes the previous result.
    set_alpha(&window, 0.0);
    let _ = window.emit(
        "tip:inplace-open",
        InplaceOpen {
            nonce,
            width: rect.width,
            height: rect.height,
        },
    );
    window.show().map_err(|err| err.to_string())?;
    let _ = window.set_focus();
    let fallback = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(800));
        reveal(&fallback, nonce);
    });
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_millis(400));
        ARMED.store(true, Ordering::SeqCst);
    });
    Ok(())
}

fn hook_dismiss<R: Runtime>(window: &tauri::WebviewWindow<R>) {
    if HOOKED.swap(true, Ordering::SeqCst) {
        return;
    }
    let window = window.clone();
    window.clone().on_window_event(move |event| match event {
        WindowEvent::CloseRequested { api, .. } => {
            api.prevent_close();
            crate::window::suppress_window_transitions(&window);
            let _ = window.hide();
        }
        WindowEvent::Focused(false) if ARMED.load(Ordering::SeqCst) => {
            crate::window::suppress_window_transitions(&window);
            let _ = window.hide();
        }
        _ => {}
    });
}

fn reveal<R: Runtime>(app: &AppHandle<R>, nonce: u64) {
    let current = lock().as_ref().map(|frame| frame.nonce);
    if current != Some(nonce) || REVEALED.swap(nonce, Ordering::SeqCst) == nonce {
        return;
    }
    if let Some(window) = app.get_webview_window("inplace") {
        set_alpha(&window, 1.0);
    }
}

/// WebKit keeps an ordered-out window's last picture and shows it on the next
/// `show` before the page paints again. Alpha hides that frame.
#[cfg(target_os = "macos")]
fn set_alpha<R: Runtime>(window: &tauri::WebviewWindow<R>, alpha: f64) {
    use cocoa::base::id;
    use objc::{msg_send, sel, sel_impl};

    let Ok(ns_window) = window.ns_window() else {
        return;
    };
    let ns_window = ns_window as usize;
    let _ = window.run_on_main_thread(move || unsafe {
        let _: () = msg_send![ns_window as id, setAlphaValue: alpha];
    });
}

#[cfg(not(target_os = "macos"))]
fn set_alpha<R: Runtime>(_window: &tauri::WebviewWindow<R>, _alpha: f64) {}

/// The page drew this capture. Make the window visible.
#[tauri::command]
pub fn inplace_painted(app: AppHandle, nonce: u64) {
    reveal(&app, nonce);
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InplaceState {
    nonce: u64,
    width: u32,
    height: u32,
    blocks: Vec<InplaceBlock>,
}

#[tauri::command]
pub fn inplace_state() -> Option<InplaceState> {
    let guard = lock();
    let frame = guard.as_ref()?;
    Some(InplaceState {
        nonce: frame.nonce,
        width: frame.width,
        height: frame.height,
        blocks: frame.blocks.clone(),
    })
}

#[tauri::command]
pub fn inplace_bmp(nonce: u64) -> Result<tauri::ipc::Response, String> {
    let guard = lock();
    let frame = guard
        .as_ref()
        .ok_or_else(|| "原位翻译已经关闭".to_string())?;
    if frame.nonce != nonce {
        return Err("原位翻译已经关闭".into());
    }
    Ok(tauri::ipc::Response::new(frame.bmp.clone()))
}

#[tauri::command]
pub fn inplace_copy(app: AppHandle) -> Result<(), String> {
    let text = {
        let guard = lock();
        let frame = guard
            .as_ref()
            .ok_or_else(|| "原位翻译已经关闭".to_string())?;
        frame
            .translations
            .iter()
            .filter(|line| !line.trim().is_empty())
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    };
    if text.is_empty() {
        return Err("还没有译文".into());
    }
    crate::clipboard::write_text(&text)?;
    crate::window::show_toast(&app, "已复制译文", None);
    Ok(())
}

#[tauri::command]
pub fn dismiss_inplace(app: AppHandle) -> Result<(), String> {
    dismiss(&app);
    Ok(())
}

pub fn dismiss<R: Runtime>(app: &AppHandle<R>) {
    ARMED.store(false, Ordering::SeqCst);
    if let Some(window) = app.get_webview_window("inplace") {
        crate::window::suppress_window_transitions(&window);
        let _ = window.hide();
    }
}

fn lock() -> std::sync::MutexGuard<'static, Option<Frame>> {
    FRAME.lock().unwrap_or_else(|err| err.into_inner())
}

fn rgba_as_bgra(rgba: &[u8]) -> Vec<u8> {
    let mut bgra = rgba.to_vec();
    for pixel in bgra.chunks_exact_mut(4) {
        pixel.swap(0, 2);
        pixel[3] = 255;
    }
    bgra
}

fn translate_blocks(
    config: &crate::config::AppConfig,
    sources: &[String],
) -> Result<Vec<String>, String> {
    if sources.is_empty() {
        return Ok(Vec::new());
    }
    let mut out = Vec::with_capacity(sources.len());
    for chunk in sources.chunks(24) {
        let translated = translate_chunk(config, chunk)?;
        out.extend(translated);
    }
    Ok(out)
}

fn translate_chunk(
    config: &crate::config::AppConfig,
    sources: &[String],
) -> Result<Vec<String>, String> {
    if sources.len() == 1 {
        let response = crate::translate::translate_with(config, &sources[0])?;
        return Ok(vec![response.text]);
    }
    let mut body = String::new();
    for (index, source) in sources.iter().enumerate() {
        body.push_str(&format!("[[TIP{index}]]\n{source}\n"));
    }
    match crate::translate::translate_with(config, &body) {
        Ok(response) => {
            if let Some(parts) = split_batch(&response.text, sources.len()) {
                return Ok(parts);
            }
        }
        Err(err) => {
            eprintln!("[tip] 原位批量翻译失败，改为逐条：{err}");
        }
    }
    let mut parts = Vec::with_capacity(sources.len());
    for source in sources {
        let response = crate::translate::translate_with(config, source)?;
        parts.push(response.text);
    }
    Ok(parts)
}

fn split_batch(translated: &str, count: usize) -> Option<Vec<String>> {
    let mut slots = vec![String::new(); count];
    let mut seen = vec![false; count];
    let mut current: Option<usize> = None;
    for line in translated.lines() {
        let trimmed = line.trim();
        if let Some(index) = marker_index(trimmed) {
            if index < count {
                current = Some(index);
                seen[index] = true;
                continue;
            }
        }
        if let Some(index) = current {
            if !slots[index].is_empty() {
                slots[index].push('\n');
            }
            slots[index].push_str(line.trim_end());
        }
    }
    if seen.iter().all(|flag| *flag) {
        Some(
            slots
                .into_iter()
                .map(|text| text.trim().to_string())
                .collect(),
        )
    } else {
        None
    }
}

fn marker_index(line: &str) -> Option<usize> {
    let rest = line.strip_prefix("[[TIP")?;
    let (number, tail) = rest.split_once("]]")?;
    if !tail.is_empty() {
        return None;
    }
    number.parse().ok()
}

/// Median color just outside the text box, and a contrasting ink color.
pub fn patch_style(
    rgba: &[u8],
    width: u32,
    height: u32,
    x: f32,
    y: f32,
    box_w: f32,
    box_h: f32,
) -> ([u8; 3], [u8; 3]) {
    let width = width as i32;
    let height = height as i32;
    let x0 = x.floor() as i32;
    let y0 = y.floor() as i32;
    let x1 = (x + box_w).ceil() as i32;
    let y1 = (y + box_h).ceil() as i32;
    let mut ring = Vec::new();
    for py in (y0 - 3)..(y1 + 3) {
        for px in (x0 - 3)..(x1 + 3) {
            let outside = px < x0 || py < y0 || px >= x1 || py >= y1;
            let near = px >= x0 - 3 && py >= y0 - 3 && px < x1 + 3 && py < y1 + 3;
            if outside && near {
                if let Some(color) = pixel(rgba, width, height, px, py) {
                    ring.push(color);
                }
            }
        }
    }
    let bg = median_color(&ring).unwrap_or([255, 255, 255]);
    let mut ink = Vec::new();
    for py in y0..y1 {
        for px in x0..x1 {
            if let Some(color) = pixel(rgba, width, height, px, py) {
                if color_distance(color, bg) >= 48 {
                    ink.push(color);
                }
            }
        }
    }
    let mut fg = median_color(&ink).unwrap_or_else(|| contrast_ink(bg));
    if contrast_ratio(fg, bg) < 2.2 {
        fg = contrast_ink(bg);
    }
    (bg, fg)
}

fn pixel(rgba: &[u8], width: i32, height: i32, x: i32, y: i32) -> Option<[u8; 3]> {
    if x < 0 || y < 0 || x >= width || y >= height {
        return None;
    }
    let index = ((y as usize) * (width as usize) + (x as usize)) * 4;
    rgba.get(index..index + 3).map(|px| [px[0], px[1], px[2]])
}

fn median_color(colors: &[[u8; 3]]) -> Option<[u8; 3]> {
    if colors.is_empty() {
        return None;
    }
    let mut red: Vec<u8> = colors.iter().map(|color| color[0]).collect();
    let mut green: Vec<u8> = colors.iter().map(|color| color[1]).collect();
    let mut blue: Vec<u8> = colors.iter().map(|color| color[2]).collect();
    Some([
        median_channel(&mut red),
        median_channel(&mut green),
        median_channel(&mut blue),
    ])
}

fn median_channel(values: &mut [u8]) -> u8 {
    values.sort_unstable();
    values[values.len() / 2]
}

fn color_distance(a: [u8; 3], b: [u8; 3]) -> i32 {
    let dr = a[0] as i32 - b[0] as i32;
    let dg = a[1] as i32 - b[1] as i32;
    let db = a[2] as i32 - b[2] as i32;
    dr.abs() + dg.abs() + db.abs()
}

fn luminance(color: [u8; 3]) -> f32 {
    0.2126 * color[0] as f32 + 0.7152 * color[1] as f32 + 0.0722 * color[2] as f32
}

fn contrast_ink(bg: [u8; 3]) -> [u8; 3] {
    if luminance(bg) > 150.0 {
        [20, 24, 32]
    } else {
        [248, 249, 252]
    }
}

fn contrast_ratio(a: [u8; 3], b: [u8; 3]) -> f32 {
    let l1 = (luminance(a) / 255.0 + 0.05).max(luminance(b) / 255.0 + 0.05);
    let l2 = (luminance(a) / 255.0 + 0.05).min(luminance(b) / 255.0 + 0.05);
    l1 / l2
}

fn load_config<R: Runtime>(app: &AppHandle<R>) -> crate::config::AppConfig {
    let Ok(dir) = app.path().app_config_dir() else {
        return crate::config::AppConfig::default();
    };
    crate::config::load_from(&dir.join("config.json")).unwrap_or_default()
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn batch_markers_keep_order_and_a_missing_marker_is_rejected() {
        let text = "[[TIP1]]\n世界\n[[TIP0]]\n你好\n";
        let parts = split_batch(text, 2).unwrap();
        assert_eq!(parts, vec!["你好".to_string(), "世界".to_string()]);
        assert!(split_batch("[[TIP0]]\nonly", 2).is_none());
    }

    #[test]
    fn patch_uses_the_ring_and_the_dark_ink() {
        let width = 12u32;
        let height = 12u32;
        let mut rgba = vec![255u8; (width * height * 4) as usize];
        for y in 4..8 {
            for x in 4..8 {
                let index = ((y * width + x) * 4) as usize;
                rgba[index] = 10;
                rgba[index + 1] = 12;
                rgba[index + 2] = 16;
            }
        }
        let (bg, fg) = patch_style(&rgba, width, height, 4.0, 4.0, 4.0, 4.0);
        assert!(bg[0] > 200 && bg[1] > 200 && bg[2] > 200);
        assert!(fg[0] < 40 && fg[1] < 40);
    }
}
