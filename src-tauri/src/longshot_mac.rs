//! 长截图 (scrolling capture) for the macOS screenshot editor.
//!
//! Same flow as Windows (`longshot.rs`): the editor closes, an orange
//! click-through frame marks the selection, and the `longbar` webview beside
//! it shows the stitched preview with 复制 / 保存 / 置顶 / 取消 while the user
//! scrolls the window underneath. Frames come from a ScreenCaptureKit stream
//! of just the selection whose filter leaves out every Tip window, so the
//! frame and the panel never end up in the image. Stitching is in
//! [`crate::stitch`].

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AllocAnyThread, DefinedClass, define_class, msg_send};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_core_media::{CMSampleBuffer, CMTime};
use objc2_core_video::{
    CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow, CVPixelBufferGetHeight, CVPixelBufferGetWidth,
    CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress,
};
use objc2_foundation::NSError;
use objc2_screen_capture_kit::{SCStream, SCStreamConfiguration, SCStreamDelegate, SCStreamOutput, SCStreamOutputType};
use serde::Serialize;
use tauri::{AppHandle, Manager, PhysicalPosition, PhysicalSize, Runtime, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

use crate::board::Area;
use crate::recorder::frame;
use crate::stitch::{Step, Stitcher};

const BAR: &str = "longbar";
const PANEL_W: f64 = 232.0;
const PANEL_H: f64 = 420.0;
const FPS: i32 = 15;

/// Filled by ScreenCaptureKit's queue, read by the panel.
struct Shared {
    stitcher: Mutex<Stitcher>,
    status: Mutex<Step>,
    /// Bumped whenever the preview changes.
    version: AtomicU64,
    stop: AtomicBool,
    failure: Mutex<Option<String>>,
}

struct Long {
    shared: Arc<Shared>,
    frame: frame::Frame,
    monitor: Area,
    /// The region in global physical pixels.
    x: i32,
    y: i32,
    stream: Option<Live>,
}

struct Live {
    stream: Retained<SCStream>,
    _output: Retained<Output>,
}

// SAFETY: SCStream is thread-safe; it is only started and stopped here.
unsafe impl Send for Live {}

static LONG: Mutex<Option<Long>> = Mutex::new(None);

fn long() -> MutexGuard<'static, Option<Long>> {
    LONG.lock().unwrap_or_else(|err| err.into_inner())
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|err| err.into_inner())
}

fn escape() -> Shortcut {
    Shortcut::new(None, tauri_plugin_global_shortcut::Code::Escape)
}

/// `rect` is in the monitor's physical pixels. Main thread.
pub fn start<R: Runtime>(app: &AppHandle<R>, monitor: Area, rect: crate::geom::PxRect) -> Result<(), String> {
    let (w, h) = (rect.width, rect.height);
    if w < 16 || h < 48 {
        return Err("选区太小，无法长截图".into());
    }
    if long().is_some() {
        return Err("长截图正在进行".into());
    }
    let x = monitor.x + rect.x as i32;
    let y = monitor.y + rect.y as i32;
    let shared = Arc::new(Shared {
        stitcher: Mutex::new(Stitcher::new(w, h, monitor.scale)),
        status: Mutex::new(Step::Lost),
        version: AtomicU64::new(0),
        stop: AtomicBool::new(false),
        failure: Mutex::new(None),
    });
    let frame = frame::create(monitor, x, y, w as i32, h as i32, crate::palette::hex(crate::palette::CAPTURE));
    *long() = Some(Long { shared: shared.clone(), frame, monitor, x, y, stream: None });
    if let Err(err) = open_bar(app, monitor, x, y, w as i32) {
        eprintln!("[tip] 长截图面板: {err}");
    }
    let handle = app.clone();
    let registered = app.global_shortcut().on_shortcut(escape(), move |_, _, event| {
        if event.state == ShortcutState::Pressed {
            finish(handle.clone(), "cancel".into());
        }
    });
    if let Err(err) = registered {
        crate::shot::log_note(&format!("long esc: {err}"));
    }
    let app = app.clone();
    std::thread::Builder::new()
        .name("tip-long".into())
        .spawn(move || {
            let opened = autoreleasepool(|_| open_stream(&shared, monitor, x, y, w, h));
            match opened {
                Ok(live) => match long().as_mut() {
                    Some(state) if Arc::ptr_eq(&state.shared, &shared) => state.stream = Some(live),
                    // Finished while the stream was starting.
                    _ => stop_stream(live),
                },
                Err(err) => {
                    *lock(&shared.failure) = Some(err.clone());
                    crate::window::show_toast(&app, err, None);
                    finish(app.clone(), "cancel".into());
                }
            }
        })
        .map_err(|err| err.to_string())?;
    crate::shot::log_note(&format!("long start {w}x{h} at {x},{y}"));
    Ok(())
}

fn open_bar<R: Runtime>(app: &AppHandle<R>, monitor: Area, x: i32, y: i32, w: i32) -> Result<(), String> {
    let bar = WebviewWindowBuilder::new(app, BAR, WebviewUrl::App("index.html?window=longbar".into()))
        .title("长截图")
        .decorations(false)
        .transparent(true)
        .shadow(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .focused(false)
        .accept_first_mouse(true)
        .visible(false)
        .build()
        .map_err(|err| err.to_string())?;
    crate::window::suppress_window_transitions(&bar);
    let pw = (PANEL_W * monitor.scale).round() as i32;
    let ph = (PANEL_H * monitor.scale).round() as i32;
    let gap = (12.0 * monitor.scale).round() as i32;
    let (px, py) = panel_origin(monitor, x, y, w, pw, ph, gap);
    // Size first: macOS resizes about the bottom-left corner.
    let _ = bar.set_size(PhysicalSize::new(pw as u32, ph as u32));
    let _ = bar.set_position(PhysicalPosition::new(px, py));
    if let Ok(window) = bar.ns_window() {
        let window = window as *mut AnyObject;
        unsafe {
            let _: () = msg_send![window, setLevel: crate::recorder::LEVEL];
            let _: () = msg_send![window, setCollectionBehavior: frame::ALL_SPACES];
        }
    }
    bar.show().map_err(|err| err.to_string())
}

/// Right of the region when it fits on that monitor, else left, else inside
/// the region's bottom-right corner (the panel is left out of the capture).
fn panel_origin(monitor: Area, x: i32, y: i32, w: i32, pw: i32, ph: i32, gap: i32) -> (i32, i32) {
    let left = monitor.x;
    let right = monitor.x + monitor.width as i32;
    let top = monitor.y;
    let bottom = monitor.work_bottom.min(monitor.y + monitor.height as i32);
    let px = if x + w + gap + pw <= right {
        x + w + gap
    } else if x - gap - pw >= left {
        x - gap - pw
    } else {
        (x + w - pw - gap).max(left)
    };
    let py = y.min(bottom - ph).max(top);
    (px, py)
}

fn open_stream(shared: &Arc<Shared>, monitor: Area, x: i32, y: i32, w: u32, h: u32) -> Result<Live, String> {
    let content = crate::recorder::shareable_content()?;
    let filter = crate::recorder::content_filter(&content, monitor, None)?;
    let scale = monitor.scale;
    unsafe {
        let config = SCStreamConfiguration::new();
        // The region's own pixels, so frames match the stitcher 1:1.
        config.setWidth(w as usize);
        config.setHeight(h as usize);
        config.setSourceRect(CGRect::new(
            CGPoint::new((x - monitor.x) as f64 / scale, (y - monitor.y) as f64 / scale),
            CGSize::new(w as f64 / scale, h as f64 / scale),
        ));
        config.setMinimumFrameInterval(CMTime::new(1, FPS));
        config.setPixelFormat(u32::from_be_bytes(*b"BGRA"));
        config.setShowsCursor(false);
        config.setQueueDepth(4);
        let output = Output::new(shared.clone());
        let stream = SCStream::initWithFilter_configuration_delegate(
            SCStream::alloc(),
            &filter,
            &config,
            Some(ProtocolObject::from_ref(&*output)),
        );
        stream
            .addStreamOutput_type_sampleHandlerQueue_error(
                ProtocolObject::from_ref(&*output),
                SCStreamOutputType::Screen,
                None,
            )
            .map_err(|err| format!("无法读取屏幕画面：{}", err.localizedDescription()))?;
        crate::recorder::wait_for(|done| stream.startCaptureWithCompletionHandler(Some(&done)))
            .map_err(|err| format!("无法开始长截图：{err}"))?;
        crate::shot::log_note("long stream running");
        Ok(Live { stream, _output: output })
    }
}

fn stop_stream(live: Live) {
    let stopped = crate::recorder::wait_for(|done| unsafe { live.stream.stopCaptureWithCompletionHandler(Some(&done)) });
    if let Err(err) = stopped {
        crate::shot::log_note(&format!("long stream stop: {err}"));
    }
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements, and Output has no Drop.
    #[unsafe(super(NSObject))]
    #[name = "TipLongOutput"]
    #[ivars = Arc<Shared>]
    struct Output;

    unsafe impl NSObjectProtocol for Output {}

    unsafe impl SCStreamOutput for Output {
        #[unsafe(method(stream:didOutputSampleBuffer:ofType:))]
        fn did_output(&self, _stream: &SCStream, sample: &CMSampleBuffer, kind: SCStreamOutputType) {
            if kind == SCStreamOutputType::Screen {
                on_frame(self.ivars(), sample);
            }
        }
    }

    unsafe impl SCStreamDelegate for Output {
        #[unsafe(method(stream:didStopWithError:))]
        fn did_stop(&self, _stream: &SCStream, error: &NSError) {
            let text = error.localizedDescription().to_string();
            crate::shot::log_note(&format!("long stream stopped: {text}"));
            let shared = self.ivars();
            if !shared.stop.load(Ordering::SeqCst) {
                *lock(&shared.failure) = Some(text);
            }
        }
    }
);

impl Output {
    fn new(shared: Arc<Shared>) -> Retained<Self> {
        let this = Self::alloc().set_ivars(shared);
        unsafe { msg_send![super(this), init] }
    }
}

/// ScreenCaptureKit's queue. Idle frames (nothing changed) carry no picture.
fn on_frame(shared: &Shared, sample: &CMSampleBuffer) {
    if shared.stop.load(Ordering::SeqCst) {
        return;
    }
    let Some(image) = (unsafe { sample.image_buffer() }) else {
        return;
    };
    let mut stitcher = lock(&shared.stitcher);
    let width = stitcher.width() as usize;
    let Some(frame) = (unsafe { read_bgra(&image, width) }) else {
        return;
    };
    let step = stitcher.push(&frame);
    drop(stitcher);
    if step == Step::Same {
        return;
    }
    let mut status = lock(&shared.status);
    let changed = step != *status || matches!(step, Step::Added(_) | Step::First);
    *status = step;
    drop(status);
    if changed {
        shared.version.fetch_add(1, Ordering::SeqCst);
    }
}

/// The picture as tight BGRA rows of `width` pixels. `None` when it is narrower.
unsafe fn read_bgra(image: &objc2_core_video::CVPixelBuffer, width: usize) -> Option<Vec<u8>> {
    unsafe {
        if CVPixelBufferLockBaseAddress(image, CVPixelBufferLockFlags::ReadOnly) != 0 {
            return None;
        }
        let base = CVPixelBufferGetBaseAddress(image) as *const u8;
        let stride = CVPixelBufferGetBytesPerRow(image);
        let (w, h) = (CVPixelBufferGetWidth(image), CVPixelBufferGetHeight(image));
        let row = width * 4;
        let out = (!base.is_null() && w >= width && stride >= row).then(|| {
            let mut out = vec![0u8; row * h];
            for (y, line) in out.chunks_exact_mut(row).enumerate() {
                line.copy_from_slice(std::slice::from_raw_parts(base.add(y * stride), row));
            }
            out
        });
        CVPixelBufferUnlockBaseAddress(image, CVPixelBufferLockFlags::ReadOnly);
        out
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LongState {
    active: bool,
    width: u32,
    rows: u32,
    /// `ready`, `lost`, `full`, or `scrolling`.
    status: &'static str,
    version: u64,
}

#[tauri::command(async)]
pub fn long_state() -> LongState {
    let guard = long();
    let Some(state) = guard.as_ref() else {
        return LongState { active: false, width: 0, rows: 0, status: "ready", version: 0 };
    };
    let shared = &state.shared;
    let (width, rows) = {
        let stitcher = lock(&shared.stitcher);
        (stitcher.width(), stitcher.rows() as u32)
    };
    let status = match *lock(&shared.status) {
        Step::Lost if rows > 0 => "lost",
        Step::Lost => "ready",
        Step::Full => "full",
        _ => "scrolling",
    };
    LongState { active: true, width, rows, status, version: shared.version.load(Ordering::SeqCst) }
}

/// The newest rows scaled into `width × height`, as RGBA after an 8-byte
/// header holding the image's width and height (u32 LE).
#[tauri::command(async)]
pub fn long_preview(width: u32, height: u32) -> Result<tauri::ipc::Response, String> {
    let shared = long().as_ref().map(|state| state.shared.clone()).ok_or("长截图已经结束")?;
    let stitcher = lock(&shared.stitcher);
    let (out_w, out_h, rgba) = preview(stitcher.image(), stitcher.width() as usize, stitcher.rows(), width, height);
    drop(stitcher);
    let mut body = Vec::with_capacity(8 + rgba.len());
    body.extend_from_slice(&out_w.to_le_bytes());
    body.extend_from_slice(&out_h.to_le_bytes());
    body.extend_from_slice(&rgba);
    Ok(tauri::ipc::Response::new(body))
}

/// Box-filtered downscale of the bottom of `bgra` into at most `box_w × box_h`.
fn preview(bgra: &[u8], width: usize, rows: usize, box_w: u32, box_h: u32) -> (u32, u32, Vec<u8>) {
    if width == 0 || rows == 0 || box_w == 0 || box_h == 0 {
        return (0, 0, Vec::new());
    }
    let zoom = (f64::from(box_w) / width as f64).min(1.0);
    let shown = ((f64::from(box_h) / zoom).floor() as usize).clamp(1, rows);
    let out_w = ((width as f64 * zoom).round() as usize).max(1);
    let out_h = ((shown as f64 * zoom).round() as usize).max(1);
    let first = rows - shown;
    let mut out = vec![0u8; out_w * out_h * 4];
    for oy in 0..out_h {
        let y0 = first + oy * shown / out_h;
        let y1 = (first + (oy + 1) * shown / out_h).max(y0 + 1).min(rows);
        for ox in 0..out_w {
            let x0 = ox * width / out_w;
            let x1 = ((ox + 1) * width / out_w).max(x0 + 1).min(width);
            let mut sum = [0u32; 3];
            for y in y0..y1 {
                let line = &bgra[(y * width + x0) * 4..(y * width + x1) * 4];
                for px in line.chunks_exact(4) {
                    sum[0] += u32::from(px[0]);
                    sum[1] += u32::from(px[1]);
                    sum[2] += u32::from(px[2]);
                }
            }
            let count = ((y1 - y0) * (x1 - x0)) as u32;
            let at = (oy * out_w + ox) * 4;
            out[at] = (sum[2] / count) as u8;
            out[at + 1] = (sum[1] / count) as u8;
            out[at + 2] = (sum[0] / count) as u8;
            out[at + 3] = 255;
        }
    }
    (out_w as u32, out_h as u32, out)
}

/// `copy`, `save`, `pin`, or `cancel`.
#[tauri::command(async)]
pub fn long_finish(app: AppHandle, action: String) {
    finish(app, action);
}

fn finish<R: Runtime>(app: AppHandle<R>, action: String) {
    let Some(mut state) = long().take() else {
        return;
    };
    state.shared.stop.store(true, Ordering::SeqCst);
    let _ = app.global_shortcut().unregister(escape());
    let frame = state.frame;
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        frame::destroy(frame);
        if let Some(bar) = handle.get_webview_window(BAR) {
            let _ = bar.destroy();
        }
    });
    // Off the main thread: stopping waits for ScreenCaptureKit.
    std::thread::spawn(move || {
        if let Some(live) = state.stream.take() {
            stop_stream(live);
        }
        let stitcher = lock(&state.shared.stitcher);
        let (width, rows) = (stitcher.width(), stitcher.rows() as u32);
        let rgba: Vec<u8> = stitcher
            .image()
            .chunks_exact(4)
            .flat_map(|px| [px[2], px[1], px[0], 255])
            .collect();
        drop(stitcher);
        crate::shot::log_note(&format!("long end action={action} size={width}x{rows}"));
        if rows == 0 || rgba.is_empty() {
            return;
        }
        let size = format!("{width}×{rows}");
        match action.as_str() {
            "copy" => {
                let copied = crate::pixels::encode_png(&rgba, width, rows).and_then(|png| crate::clipboard::write_png(&png));
                let message = match copied {
                    Ok(()) => format!("长截图已复制 {size}"),
                    Err(err) => err,
                };
                crate::window::show_toast(&app, message, None);
            }
            "save" => {
                let png = match crate::pixels::encode_png(&rgba, width, rows) {
                    Ok(png) => png,
                    Err(err) => {
                        crate::window::show_toast(&app, err, None);
                        return;
                    }
                };
                let handle = app.clone();
                let _ = app.run_on_main_thread(move || {
                    if let Some(message) = save(&handle, &png, &size) {
                        crate::window::show_toast(&handle, message, None);
                    }
                });
            }
            "pin" => {
                let monitor = state.monitor;
                let place = crate::pin_mac::Place {
                    x: state.x,
                    y: state.y,
                    scale: monitor.scale,
                    max_w: f64::from(monitor.width) / monitor.scale * 0.9,
                    max_h: f64::from(monitor.height) / monitor.scale * 0.9,
                };
                let handle = app.clone();
                let _ = app.run_on_main_thread(move || {
                    if let Err(err) = crate::pin_mac::open(&handle, rgba, width, rows, place) {
                        crate::window::show_toast(&handle, err, None);
                    }
                });
            }
            _ => {}
        }
    });
}

/// The save panel, then the file. The toast text, or `None` when cancelled.
/// Main thread.
fn save<R: Runtime>(app: &AppHandle<R>, png: &[u8], size: &str) -> Option<String> {
    let dir = crate::annotate_mac::save_dir(app);
    let _ = std::fs::create_dir_all(&dir);
    // A menu-bar app is not active; the panel would open behind other apps.
    unsafe {
        let ns_app: *mut AnyObject = msg_send![objc2::class!(NSApplication), sharedApplication];
        let _: () = msg_send![ns_app, activateIgnoringOtherApps: true];
    }
    let name = crate::annotate_mac::stamp_name().replacen("Tip-", "Tip长截图-", 1);
    let path = crate::annotate_mac::choose_save_path(&dir, &name, "保存长截图", "png")?;
    if let Err(err) = std::fs::write(&path, png) {
        return Some(format!("保存失败：{err}"));
    }
    if let Some(parent) = path.parent() {
        crate::annotate_mac::remember_dir(app, parent);
    }
    Some(format!("长截图已保存 {size}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area() -> Area {
        Area { x: 0, y: 0, width: 2000, height: 1200, scale: 2.0, work_bottom: 1200 }
    }

    #[test]
    fn the_panel_goes_right_then_left_then_inside() {
        assert_eq!(panel_origin(area(), 100, 100, 400, 464, 840, 24), (524, 100));
        assert_eq!(panel_origin(area(), 1400, 100, 500, 464, 840, 24), (912, 100));
        assert_eq!(panel_origin(area(), 0, 500, 2000, 464, 840, 24), (1512, 360));
    }

    #[test]
    fn the_preview_shows_the_newest_rows_scaled_down() {
        // 4 px wide, 8 rows; row y is grey level y * 10, as BGRA.
        let bgra: Vec<u8> = (0..8u8).flat_map(|y| [y * 10, y * 10, y * 10, 255].repeat(4)).collect();
        let (w, h, rgba) = preview(&bgra, 4, 8, 2, 2);
        assert_eq!((w, h), (2, 2));
        // Zoom 0.5 shows the last 4 rows, two per output row.
        assert_eq!(rgba[0], 45);
        assert_eq!(rgba[8], 65);
    }

    /// Streams a region of the main display into the stitcher for a second:
    /// `cargo test --lib longshot::tests::stream_smoke -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn stream_smoke() {
        use core_graphics::display::CGDisplay;
        let display = CGDisplay::main();
        let scale = display.pixels_wide() as f64 / display.bounds().size.width;
        let monitor = Area {
            x: 0,
            y: 0,
            width: display.pixels_wide() as u32,
            height: display.pixels_high() as u32,
            scale,
            work_bottom: display.pixels_high() as i32,
        };
        let (w, h) = (601, 401);
        let shared = Arc::new(Shared {
            stitcher: Mutex::new(Stitcher::new(w, h, scale)),
            status: Mutex::new(Step::Lost),
            version: AtomicU64::new(0),
            stop: AtomicBool::new(false),
            failure: Mutex::new(None),
        });
        let live = open_stream(&shared, monitor, 101, 99, w, h).unwrap();
        std::thread::sleep(std::time::Duration::from_secs(1));
        shared.stop.store(true, Ordering::SeqCst);
        stop_stream(live);
        let stitcher = lock(&shared.stitcher);
        eprintln!("stitched {}x{} status={:?}", stitcher.width(), stitcher.rows(), *lock(&shared.status));
        assert_eq!(stitcher.rows(), h as usize, "no frame from ScreenCaptureKit");
        assert_eq!(stitcher.image().len(), (w * h * 4) as usize);
    }
}
