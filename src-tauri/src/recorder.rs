//! 录屏 for Windows.
//!
//! The region comes from the screenshot overlay (`ShotMode::Record`): drag a
//! rectangle, or click once for the whole monitor. A red click-through frame
//! marks the region and a small control bar (`recbar`) sits beside it; both
//! are excluded from capture. Frames come from the warm DXGI duplication, so
//! everything composited on screen is recorded, including 屏幕画板 marks,
//! with the cursor drawn on top. Video is H.264 and audio AAC in an MP4
//! written by the Media Foundation sink writer. System audio (WASAPI
//! loopback) and the microphone are opened lazily when switched on and mixed
//! into one stereo 48 kHz track that follows the wall clock, so silence and
//! pauses stay in sync with the picture.
//!
//! A 3-second countdown is shown in the middle of the region before the
//! first frame. 完成 asks where to save; the default is `Videos\Tip`.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Manager, PhysicalPosition, PhysicalSize, Runtime, WebviewUrl, WebviewWindowBuilder};
use windows::Win32::Media::Audio::{
    AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK, IAudioCaptureClient, IAudioClient, IMMDeviceEnumerator,
    MMDeviceEnumerator, WAVEFORMATEX, eCapture, eConsole, eRender,
};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree};
use windows::core::{GUID, HSTRING};

use crate::board::Area;
use crate::record_common::{Resampler, Settings, output_size};

const RATE: u32 = 48_000;
const MF_VERSION: u32 = 0x0002_0070;
const HNS: i64 = 10_000_000;
const BAR: &str = "recbar";
const BAR_W: f64 = 404.0;
const BAR_H: f64 = 48.0;
/// The selection overlay needs a frame or two to leave the screen.
const SETTLE: Duration = Duration::from_millis(220);
const COUNTDOWN: u32 = 3;

#[derive(Default)]
struct Shared {
    stop: AtomicBool,
    keep: AtomicBool,
    paused: AtomicBool,
    system: AtomicBool,
    mic: AtomicBool,
    /// Recorded media time, excluding pauses.
    media_ms: AtomicU64,
    /// Seconds left before recording starts; 0 once it runs.
    countdown: AtomicU64,
}

struct Rec {
    shared: Arc<Shared>,
    frame: isize,
    monitor: Area,
    region: crate::board::Anchor,
}

static REC: Mutex<Option<Rec>> = Mutex::new(None);
/// Last choice for the two audio switches.
static WANT_SYSTEM: AtomicBool = AtomicBool::new(true);
static WANT_MIC: AtomicBool = AtomicBool::new(false);

fn rec() -> std::sync::MutexGuard<'static, Option<Rec>> {
    REC.lock().unwrap_or_else(|err| err.into_inner())
}

pub fn is_recording() -> bool {
    rec().is_some()
}

/// Recorded monitor and region, for placing 屏幕画板's tool strip.
pub fn placement<R: Runtime>(_app: &AppHandle<R>) -> Option<(Area, crate::board::Anchor)> {
    rec().as_ref().map(|rec| (rec.monitor, rec.region))
}

/// Start recording `region` (physical, relative to the monitor's origin).
pub fn start<R: Runtime>(app: &AppHandle<R>, monitor: Area, region: crate::geom::PxRect) -> Result<(), String> {
    if is_recording() {
        return Err("已经在录屏".into());
    }
    // H.264 wants even dimensions.
    let w = (region.width & !1).max(2);
    let h = (region.height & !1).max(2);
    if w < 16 || h < 16 {
        return Err("录屏区域太小".into());
    }
    let x = monitor.x + region.x as i32;
    let y = monitor.y + region.y as i32;
    let path = output_path()?;
    let settings = Settings::load(app);
    let shared = Arc::new(Shared::default());
    shared.countdown.store(COUNTDOWN as u64, Ordering::SeqCst);
    shared.system.store(WANT_SYSTEM.load(Ordering::SeqCst), Ordering::SeqCst);
    shared.mic.store(WANT_MIC.load(Ordering::SeqCst), Ordering::SeqCst);
    let frame = frame::create(x, y, w as i32, h as i32, monitor.scale).unwrap_or(0);
    let region = crate::board::Anchor { x, y, width: w as i32, height: h as i32 };
    *rec() = Some(Rec { shared: shared.clone(), frame, monitor, region });
    if let Err(err) = open_bar(app, monitor, x, y, w as i32, h as i32) {
        eprintln!("[tip] 录屏控制条: {err}");
    }
    let app = app.clone();
    std::thread::Builder::new()
        .name("tip-record".into())
        .spawn(move || {
            std::thread::sleep(SETTLE);
            let counted = countdown(&shared, frame);
            let result = if counted {
                let (out_w, out_h) = output_size(w, h, settings.short_side);
                let bitrate = settings.bitrate(out_w, out_h);
                crate::shot::log_note(&format!(
                    "record output {out_w}x{out_h} fps={} bitrate={bitrate}",
                    settings.fps
                ));
                let target = Target { monitor, x, y, w, h, out_w, out_h, fps: settings.fps, bitrate };
                record(&app, &shared, target, &path).map(|()| true)
            } else {
                Ok(false)
            };
            let keep = shared.keep.load(Ordering::SeqCst);
            crate::shot::log_note(&format!("record thread done result={result:?} keep={keep}"));
            let handle = app.clone();
            let _ = app.run_on_main_thread(move || finish(&handle, result, path, keep));
        })
        .map_err(|err| err.to_string())?;
    crate::shot::log_note(&format!("record start {w}x{h} at {x},{y}"));
    Ok(())
}

/// 3, 2, 1 in the middle of the region. `false` when stopped meanwhile.
fn countdown(shared: &Shared, frame: isize) -> bool {
    for left in (1..=COUNTDOWN).rev() {
        shared.countdown.store(left as u64, Ordering::SeqCst);
        frame::show_count(frame, left);
        for _ in 0..20 {
            if shared.stop.load(Ordering::SeqCst) {
                frame::show_count(frame, 0);
                return false;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    shared.countdown.store(0, Ordering::SeqCst);
    frame::show_count(frame, 0);
    true
}

/// Ask the recording thread to stop. `keep` false deletes the file.
pub fn stop<R: Runtime>(_app: AppHandle<R>, keep: bool) {
    crate::shot::log_note(&format!("record stop keep={keep} active={}", is_recording()));
    if let Some(rec) = rec().as_ref() {
        rec.shared.keep.store(keep, Ordering::SeqCst);
        rec.shared.stop.store(true, Ordering::SeqCst);
    }
}

/// Keep the control bar above the board and other topmost windows.
pub fn raise_bar<R: Runtime>(app: &AppHandle<R>) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos,
    };
    if let Some(bar) = app.get_webview_window(BAR) {
        if let Ok(hwnd) = bar.hwnd() {
            unsafe { SetWindowPos(hwnd.0, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) };
        }
    }
}

fn finish<R: Runtime>(app: &AppHandle<R>, result: Result<bool, String>, path: PathBuf, keep: bool) {
    let taken = rec().take();
    if let Some(rec) = taken {
        frame::destroy(rec.frame);
    }
    if let Some(bar) = app.get_webview_window(BAR) {
        let _ = bar.destroy();
    }
    crate::board::close(app);
    match result {
        Ok(false) => {
            let _ = std::fs::remove_file(&path);
            crate::window::show_toast(app, "已取消录屏", None);
        }
        Ok(true) if keep => {
            // Let the event loop finish destroying the board and bars first, so
            // nothing topmost is left over the dialog; then ask on the main
            // thread and toast once the file is in place.
            let app = app.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(200));
                let handle = app.clone();
                let _ = app.run_on_main_thread(move || {
                    crate::shot::log_note("record save dialog");
                    let target = choose_target(&path);
                    // Moving can wait for a scanner to let go of the file, so it
                    // runs off the event loop.
                    std::thread::spawn(move || {
                        let message = match place(&path, &target) {
                            Ok(saved) => {
                                crate::shot::log_note(&format!("record saved {}", saved.display()));
                                format!("录屏已保存到 {}", short(&saved))
                            }
                            Err(err) => {
                                crate::shot::log_note(&format!("record save failed {}: {err}", target.display()));
                                format!("没能保存到 {}，文件在 {}", short(&target), short(&path))
                            }
                        };
                        crate::window::show_toast(&handle, message, None);
                    });
                });
            });
        }
        Ok(true) => {
            let _ = std::fs::remove_file(&path);
            crate::window::show_toast(app, "已放弃这段录屏", None);
        }
        Err(err) => {
            let _ = std::fs::remove_file(&path);
            eprintln!("[tip] 录屏: {err}");
            crate::window::show_toast(app, format!("录屏失败：{err}"), None);
        }
    }
}

static LAST_DIR: Mutex<Option<PathBuf>> = Mutex::new(None);

/// `Videos\Tip`, the default place for recordings.
fn default_dir() -> PathBuf {
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_default();
    home.join("Videos").join("Tip")
}

/// Where the finished file should go. Cancel means `Videos\Tip`.
fn choose_target(path: &std::path::Path) -> PathBuf {
    let name = path.file_name().map(|name| name.to_string_lossy().to_string()).unwrap_or_default();
    let dir = LAST_DIR.lock().unwrap_or_else(|err| err.into_inner()).clone().unwrap_or_else(default_dir);
    let _ = std::fs::create_dir_all(&dir);
    match crate::annotate_win::choose_save_as(
        std::ptr::null_mut(),
        &dir.to_string_lossy(),
        &name,
        "MP4 视频 (*.mp4)\0*.mp4\0\0",
        "mp4",
        "保存录屏",
    ) {
        Some(target) => {
            if let Some(parent) = target.parent() {
                *LAST_DIR.lock().unwrap_or_else(|err| err.into_inner()) = Some(parent.to_path_buf());
            }
            target
        }
        None => default_dir().join(name),
    }
}

/// Move the recording from its temporary folder to `target`. A freshly
/// written video is often held open for a moment (thumbnailer, antivirus), so
/// this retries for a few seconds before giving up.
fn place(path: &std::path::Path, target: &std::path::Path) -> Result<PathBuf, String> {
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(|err| err.to_string())?;
    }
    let mut last = String::new();
    for _ in 0..40 {
        if target.exists() {
            let _ = std::fs::remove_file(target);
        }
        match std::fs::rename(path, target) {
            Ok(()) => return Ok(target.to_path_buf()),
            Err(err) => last = err.to_string(),
        }
        // Another volume, or the source is still shared: copy, then clean up.
        if std::fs::copy(path, target).is_ok() {
            for _ in 0..20 {
                if std::fs::remove_file(path).is_ok() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(150));
            }
            return Ok(target.to_path_buf());
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    Err(last)
}

/// `文件夹\文件名` for a toast that fits on one or two lines.
fn short(path: &std::path::Path) -> String {
    let name = path.file_name().map(|name| name.to_string_lossy().to_string()).unwrap_or_default();
    match path.parent().and_then(|parent| parent.file_name()) {
        Some(folder) => format!("{}\\{name}", folder.to_string_lossy()),
        None => path.display().to_string(),
    }
}

/// Recordings are written to a temporary folder first, so the save dialog
/// never shows (and thumbnails) the very file it is about to move.
fn output_path() -> Result<PathBuf, String> {
    let dir = std::env::temp_dir().join("Tip-record");
    std::fs::create_dir_all(&dir).map_err(|err| format!("无法创建 {}：{err}", dir.display()))?;
    let stamp = crate::annotate_win::stamp_name();
    let stamp = stamp.trim_start_matches("Tip-").trim_end_matches(".png");
    Ok(dir.join(format!("Tip录屏-{stamp}.mp4")))
}

fn open_bar<R: Runtime>(app: &AppHandle<R>, monitor: Area, x: i32, y: i32, w: i32, h: i32) -> Result<(), String> {
    let bar = WebviewWindowBuilder::new(app, BAR, WebviewUrl::App("index.html?window=recbar".into()))
        .title("录屏")
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .focused(false)
        .visible(false)
        .build()
        .map_err(|err| err.to_string())?;
    crate::window::suppress_window_transitions(&bar);
    crate::board::exclude_from_capture(&bar);
    let bw = (BAR_W * monitor.scale).round() as i32;
    let bh = (BAR_H * monitor.scale).round() as i32;
    let gap = (10.0 * monitor.scale).round() as i32;
    let bx = (x + (w - bw) / 2).clamp(monitor.x, monitor.x + monitor.width as i32 - bw);
    // Below the region when it fits on the monitor, otherwise just inside its
    // bottom edge (the bar is not recorded). Never off screen.
    let bottom = monitor.work_bottom.min(monitor.y + monitor.height as i32);
    let by = if y + h + gap + bh <= bottom { y + h + gap } else { (y + h).min(bottom) - gap - bh };
    let by = by.max(monitor.y);
    let _ = bar.set_size(PhysicalSize::new(bw as u32, bh as u32));
    let _ = bar.set_position(PhysicalPosition::new(bx, by));
    bar.show().map_err(|err| err.to_string())?;
    Ok(())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecorderState {
    recording: bool,
    elapsed_ms: u64,
    paused: bool,
    system: bool,
    mic: bool,
    countdown: u64,
}

// Async so the bar keeps working even while the main thread is busy.
#[tauri::command(async)]
pub fn recorder_state() -> RecorderState {
    match rec().as_ref() {
        Some(rec) => RecorderState {
            recording: true,
            countdown: rec.shared.countdown.load(Ordering::SeqCst),
            elapsed_ms: rec.shared.media_ms.load(Ordering::SeqCst),
            paused: rec.shared.paused.load(Ordering::SeqCst),
            system: rec.shared.system.load(Ordering::SeqCst),
            mic: rec.shared.mic.load(Ordering::SeqCst),
        },
        None => RecorderState { recording: false, elapsed_ms: 0, paused: false, system: false, mic: false, countdown: 0 },
    }
}

#[tauri::command(async)]
pub fn recorder_pause(paused: bool) {
    crate::shot::log_note(&format!("record pause={paused}"));
    if let Some(rec) = rec().as_ref() {
        rec.shared.paused.store(paused, Ordering::SeqCst);
    }
}

#[tauri::command(async)]
pub fn recorder_audio(system: Option<bool>, mic: Option<bool>) {
    if let Some(rec) = rec().as_ref() {
        if let Some(on) = system {
            rec.shared.system.store(on, Ordering::SeqCst);
            WANT_SYSTEM.store(on, Ordering::SeqCst);
        }
        if let Some(on) = mic {
            rec.shared.mic.store(on, Ordering::SeqCst);
            WANT_MIC.store(on, Ordering::SeqCst);
        }
    }
}

#[tauri::command(async)]
pub fn recorder_stop(app: AppHandle, keep: bool) {
    stop(app, keep);
}

/// Debug builds only: record a region without the selection overlay, so the
/// bar can be exercised from devtools.
#[cfg(debug_assertions)]
#[tauri::command(async)]
pub fn recorder_debug_start(app: AppHandle, x: u32, y: u32, width: u32, height: u32) -> Result<(), String> {
    let monitor = app
        .primary_monitor()
        .ok()
        .flatten()
        .map(|monitor| crate::board::area_of(&monitor))
        .ok_or("找不到显示器")?;
    let handle = app.clone();
    app.run_on_main_thread(move || {
        let rect = crate::geom::PxRect { x, y, width, height };
        if let Err(err) = start(&handle, monitor, rect) {
            eprintln!("[tip] 录屏: {err}");
        }
    })
    .map_err(|err| err.to_string())
}

// ------------------------------------------------------------ recording

#[derive(Clone, Copy)]
struct Target {
    monitor: Area,
    x: i32,
    y: i32,
    w: u32,
    h: u32,
    /// Encoded size; Media Foundation scales the region down to it.
    out_w: u32,
    out_h: u32,
    fps: u32,
    bitrate: u32,
}

fn record<R: Runtime>(app: &AppHandle<R>, shared: &Shared, target: Target, path: &std::path::Path) -> Result<(), String> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        MFStartup(MF_VERSION, MFSTARTUP_FULL).map_err(|err| format!("Media Foundation 不可用：{err}"))?;
    }
    let result = record_inner(app, shared, target, path);
    unsafe {
        let _ = MFShutdown();
    }
    result
}

fn record_inner<R: Runtime>(
    app: &AppHandle<R>,
    shared: &Shared,
    target: Target,
    path: &std::path::Path,
) -> Result<(), String> {
    let writer = Writer::new(path, (target.w, target.h), (target.out_w, target.out_h), target.fps, target.bitrate)?;
    let encoder = Encoder::spawn(writer, target)?;
    let mut layer = cursor::Layer::new(target.w, target.h)?;
    // Default timer ticks are ~15.6 ms; 60 fps needs 1 ms sleeps.
    let _timer = TimerResolution::new();
    let mut sys: Option<Capture> = None;
    let mut mic: Option<Capture> = None;
    let mut sys_failed = false;
    let mut mic_failed = false;
    let frame_hns = HNS / target.fps as i64;
    let started = Instant::now();
    let mut paused_total = Duration::ZERO;
    let mut paused_at: Option<Instant> = None;
    let mut next_video: i64 = 0;
    let mut audio_written: u64 = 0;
    let mut last_raise = Instant::now();
    let frame_len = target.w as usize * target.h as usize * 4;
    // Newest pixels the encoder has not taken yet (its queue was full).
    let mut pending: Option<Vec<u8>> = None;
    let mut last_time: i64 = -1;
    let mut frames: u64 = 0;
    crate::shot::log_note("record loop running");
    while !shared.stop.load(Ordering::SeqCst) && !encoder.failed() {
        let want_sys = shared.system.load(Ordering::SeqCst);
        let want_mic = shared.mic.load(Ordering::SeqCst);
        if want_sys && sys.is_none() && !sys_failed {
            match Capture::open(true) {
                Ok(capture) => sys = Some(capture),
                Err(err) => {
                    sys_failed = true;
                    crate::shot::log_note(&format!("record system audio: {err}"));
                }
            }
        }
        if want_mic && mic.is_none() && !mic_failed {
            match Capture::open(false) {
                Ok(capture) => mic = Some(capture),
                Err(err) => {
                    mic_failed = true;
                    crate::window::show_toast(app, "没有可用的麦克风", None);
                    crate::shot::log_note(&format!("record mic: {err}"));
                }
            }
        }
        let paused = shared.paused.load(Ordering::SeqCst);
        if paused {
            paused_at.get_or_insert_with(Instant::now);
        } else if let Some(at) = paused_at.take() {
            paused_total += at.elapsed();
        }
        // Drain the devices every turn so a pause does not replay old sound.
        let keep_audio = !paused;
        if let Some(capture) = sys.as_mut() {
            capture.drain(keep_audio && want_sys);
        }
        if let Some(capture) = mic.as_mut() {
            capture.drain(keep_audio && want_mic);
        }
        if paused {
            std::thread::sleep(Duration::from_millis(15));
            continue;
        }
        let media = started.elapsed().saturating_sub(paused_total);
        let media_hns = (media.as_nanos() / 100) as i64;
        shared.media_ms.store(media.as_millis() as u64, Ordering::SeqCst);

        if media_hns >= next_video {
            // Stamp with the real capture time so playback keeps the pace of
            // the screen even when a turn runs late; never step backwards.
            let time = media_hns.max(last_time + 1);
            let buffer = encoder.buffer(frame_len);
            let (buffer, fresh) = grab(target, &mut layer, buffer);
            let newest = if fresh {
                if let Some(old) = pending.take() {
                    encoder.recycle(old);
                }
                Some(buffer)
            } else {
                encoder.recycle(buffer);
                pending.take()
            };
            pending = match newest {
                Some(pixels) => encoder.frame(pixels, time),
                None => {
                    encoder.repeat(time);
                    None
                }
            };
            last_time = time;
            next_video += frame_hns;
            if next_video < media_hns {
                next_video = media_hns;
            }
            frames += 1;
            if frames == 1 || frames % 300 == 0 {
                crate::shot::log_note(&format!("record frames={frames} media_ms={}", media.as_millis()));
            }
        }

        let due = (media_hns as u128 * RATE as u128 / HNS as u128) as u64;
        if due > audio_written + RATE as u64 / 50 {
            let count = (due - audio_written) as usize;
            let mut pcm = Vec::with_capacity(count * 2);
            for _ in 0..count {
                let mut left = 0.0f32;
                let mut right = 0.0f32;
                for capture in [sys.as_mut(), mic.as_mut()].into_iter().flatten() {
                    if let Some([l, r]) = capture.queue.pop_front() {
                        left += l;
                        right += r;
                    }
                }
                pcm.push((left.clamp(-1.0, 1.0) * 32767.0) as i16);
                pcm.push((right.clamp(-1.0, 1.0) * 32767.0) as i16);
            }
            let time = (audio_written as i64) * HNS / RATE as i64;
            let duration = count as i64 * HNS / RATE as i64;
            encoder.audio(pcm, time, duration);
            audio_written = due;
            // Device clocks drift a little; never let a queue lag far behind.
            for capture in [sys.as_mut(), mic.as_mut()].into_iter().flatten() {
                let limit = RATE as usize / 4;
                if capture.queue.len() > limit {
                    let extra = capture.queue.len() - RATE as usize / 20;
                    capture.queue.drain(..extra);
                }
            }
        }

        if last_raise.elapsed() > Duration::from_millis(800) && crate::board::is_open(app) {
            last_raise = Instant::now();
            let handle = app.clone();
            let _ = app.run_on_main_thread(move || raise_bar(&handle));
        }
        let now_hns = (started.elapsed().saturating_sub(paused_total).as_nanos() / 100) as i64;
        let wait = ((next_video - now_hns) / 10_000).clamp(0, 10) as u64;
        if wait > 0 {
            std::thread::sleep(Duration::from_millis(wait));
        }
    }
    crate::shot::log_note(&format!("record finalize frames={frames}"));
    encoder.finish()
}

enum Msg {
    Frame(Vec<u8>, i64),
    /// The desktop did not change: write the previous frame again.
    Repeat(i64),
    Audio(Vec<i16>, i64, i64),
}

struct SendWriter(Writer);
// Media Foundation sink writers are free-threaded.
unsafe impl Send for SendWriter {}

/// Encoding on its own thread, so capture and encode overlap and 60 fps fits.
/// Frame buffers travel back through `free` and are reused.
struct Encoder {
    tx: Option<std::sync::mpsc::SyncSender<Msg>>,
    free: std::sync::mpsc::Receiver<Vec<u8>>,
    failed: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<Result<(), String>>>,
}

impl Encoder {
    fn spawn(writer: Writer, target: Target) -> Result<Self, String> {
        let (tx, rx) = std::sync::mpsc::sync_channel::<Msg>(3);
        let (free_tx, free) = std::sync::mpsc::channel::<Vec<u8>>();
        let failed = Arc::new(AtomicBool::new(false));
        let flag = failed.clone();
        let writer = SendWriter(writer);
        let frame_hns = HNS / target.fps as i64;
        let thread = std::thread::Builder::new()
            .name("tip-encode".into())
            .spawn(move || {
                unsafe {
                    let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                }
                let writer = writer;
                let mut last: Option<Vec<u8>> = None;
                let mut result = Ok(());
                for msg in rx {
                    let step = match msg {
                        Msg::Frame(pixels, time) => {
                            let wrote = writer.0.video(&pixels, target.w, target.h, time, frame_hns);
                            if let Some(old) = last.replace(pixels) {
                                let _ = free_tx.send(old);
                            }
                            wrote
                        }
                        Msg::Repeat(time) => match last.as_ref() {
                            Some(pixels) => writer.0.video(pixels, target.w, target.h, time, frame_hns),
                            None => Ok(()),
                        },
                        Msg::Audio(pcm, time, duration) => writer.0.audio(&pcm, time, duration),
                    };
                    if let Err(err) = step {
                        flag.store(true, Ordering::SeqCst);
                        result = Err(err);
                        break;
                    }
                }
                let finished = writer.0.finish();
                result.and(finished)
            })
            .map_err(|err| err.to_string())?;
        Ok(Self { tx: Some(tx), free, failed, thread: Some(thread) })
    }

    fn failed(&self) -> bool {
        self.failed.load(Ordering::SeqCst)
    }

    fn buffer(&self, len: usize) -> Vec<u8> {
        self.free.try_recv().unwrap_or_else(|_| vec![0u8; len])
    }

    /// A buffer that was not sent is just dropped; the encoder hands back the
    /// ones it has finished with, which is enough to avoid steady allocation.
    fn recycle(&self, _buffer: Vec<u8>) {}

    /// Queue a frame. When the encoder is behind, the pixels come back so the
    /// caller can send them with the next tick instead of losing them.
    fn frame(&self, pixels: Vec<u8>, time: i64) -> Option<Vec<u8>> {
        let tx = self.tx.as_ref()?;
        match tx.try_send(Msg::Frame(pixels, time)) {
            Ok(()) => None,
            Err(std::sync::mpsc::TrySendError::Full(Msg::Frame(pixels, _))) => Some(pixels),
            Err(_) => None,
        }
    }

    fn repeat(&self, time: i64) {
        if let Some(tx) = self.tx.as_ref() {
            let _ = tx.try_send(Msg::Repeat(time));
        }
    }

    /// Audio is never dropped; this waits if the queue is full.
    fn audio(&self, pcm: Vec<i16>, time: i64, duration: i64) {
        if let Some(tx) = self.tx.as_ref() {
            let _ = tx.send(Msg::Audio(pcm, time, duration));
        }
    }

    fn finish(mut self) -> Result<(), String> {
        self.tx.take();
        match self.thread.take().map(|thread| thread.join()) {
            Some(Ok(result)) => result,
            Some(Err(_)) => Err("编码线程意外退出".into()),
            None => Ok(()),
        }
    }
}

/// Region pixels into `buffer`, top-down BGRA, cursor drawn in. `false`
/// means the desktop did not change (DXGI also reports pointer moves as
/// changes), so the previous frame can be repeated and the buffer is stale.
fn grab(target: Target, layer: &mut cursor::Layer, buffer: Vec<u8>) -> (Vec<u8>, bool) {
    let m = target.monitor;
    let region = ((target.x - m.x).max(0) as u32, (target.y - m.y).max(0) as u32, target.w, target.h);
    let len = buffer.len();
    let mut pixels = match crate::dxgi::try_crop(m.x, m.y, m.width, m.height, region, buffer) {
        Some(crate::dxgi::Crop::Unchanged(pixels)) => return (pixels, false),
        Some(crate::dxgi::Crop::Fresh(pixels)) if pixels.len() == len => pixels,
        _ => {
            let mut pixels = vec![0u8; len];
            if let Ok(bgra) = crate::screenshot::blit_monitor(target.x, target.y, target.w, target.h) {
                if bgra.len() >= len {
                    pixels.copy_from_slice(&bgra[..len]);
                }
            }
            pixels
        }
    };
    layer.draw(&mut pixels, target.x, target.y);
    (pixels, true)
}

/// `timeBeginPeriod(1)` for the life of a recording.
struct TimerResolution;

impl TimerResolution {
    fn new() -> Self {
        unsafe { windows::Win32::Media::timeBeginPeriod(1) };
        Self
    }
}

impl Drop for TimerResolution {
    fn drop(&mut self) {
        unsafe { windows::Win32::Media::timeEndPeriod(1) };
    }
}

// ------------------------------------------------------------ writer

struct Writer {
    sink: IMFSinkWriter,
    video: u32,
    audio: u32,
}

fn pack(hi: u32, lo: u32) -> u64 {
    ((hi as u64) << 32) | lo as u64
}

impl Writer {
    /// Frames come in at `in_w`×`in_h`; the encoder writes `out_w`×`out_h`.
    /// The sink writer's video processor scales between them.
    fn new(path: &std::path::Path, input_size: (u32, u32), output_size: (u32, u32), fps: u32, bitrate: u32) -> Result<Self, String> {
        let (in_w, in_h) = input_size;
        let (w, h) = output_size;
        let fail = |what: &str, err: windows::core::Error| format!("{what}：{err}");
        unsafe {
            let mut attrs: Option<IMFAttributes> = None;
            MFCreateAttributes(&mut attrs, 2).map_err(|err| fail("无法创建编码器", err))?;
            let attrs = attrs.ok_or("无法创建编码器")?;
            attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1).ok();
            attrs.SetUINT32(&MF_SINK_WRITER_DISABLE_THROTTLING, 1).ok();
            let url = HSTRING::from(path.as_os_str());
            let sink = MFCreateSinkWriterFromURL(&url, None, &attrs).map_err(|err| fail("无法创建视频文件", err))?;

            let out = MFCreateMediaType().map_err(|err| fail("视频格式", err))?;
            out.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).ok();
            out.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264).ok();
            out.SetUINT32(&MF_MT_AVG_BITRATE, bitrate).ok();
            out.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32).ok();
            out.SetUINT64(&MF_MT_FRAME_SIZE, pack(w, h)).ok();
            out.SetUINT64(&MF_MT_FRAME_RATE, pack(fps, 1)).ok();
            out.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack(1, 1)).ok();
            let video = sink.AddStream(&out).map_err(|err| fail("视频编码器不可用", err))?;

            let input = MFCreateMediaType().map_err(|err| fail("视频格式", err))?;
            input.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).ok();
            input.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32).ok();
            input.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32).ok();
            input.SetUINT64(&MF_MT_FRAME_SIZE, pack(in_w, in_h)).ok();
            input.SetUINT64(&MF_MT_FRAME_RATE, pack(fps, 1)).ok();
            input.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack(1, 1)).ok();
            sink.SetInputMediaType(video, &input, None).map_err(|err| fail("视频编码器不接受这个尺寸", err))?;

            let aout = MFCreateMediaType().map_err(|err| fail("音频格式", err))?;
            aout.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio).ok();
            aout.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_AAC).ok();
            aout.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16).ok();
            aout.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, RATE).ok();
            aout.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2).ok();
            aout.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, 24_000).ok();
            let audio = sink.AddStream(&aout).map_err(|err| fail("音频编码器不可用", err))?;

            let ain = MFCreateMediaType().map_err(|err| fail("音频格式", err))?;
            ain.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio).ok();
            ain.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM).ok();
            ain.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16).ok();
            ain.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, RATE).ok();
            ain.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2).ok();
            ain.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 4).ok();
            ain.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, RATE * 4).ok();
            sink.SetInputMediaType(audio, &ain, None).map_err(|err| fail("音频编码器", err))?;

            sink.BeginWriting().map_err(|err| fail("无法开始写入", err))?;
            Ok(Self { sink, video, audio })
        }
    }

    /// `bgra` is top-down. MF's RGB32 default is bottom-up, so rows are flipped.
    fn video(&self, bgra: &[u8], w: u32, h: u32, time: i64, duration: i64) -> Result<(), String> {
        let stride = w as usize * 4;
        let len = stride * h as usize;
        self.write(self.video, len, time, duration, |dst| {
            for row in 0..h as usize {
                let src = &bgra[(h as usize - 1 - row) * stride..][..stride];
                dst[row * stride..(row + 1) * stride].copy_from_slice(src);
            }
        })
    }

    fn audio(&self, pcm: &[i16], time: i64, duration: i64) -> Result<(), String> {
        let len = pcm.len() * 2;
        self.write(self.audio, len, time, duration, |dst| {
            for (chunk, value) in dst.chunks_exact_mut(2).zip(pcm) {
                chunk.copy_from_slice(&value.to_le_bytes());
            }
        })
    }

    fn write(&self, stream: u32, len: usize, time: i64, duration: i64, fill: impl FnOnce(&mut [u8])) -> Result<(), String> {
        unsafe {
            let buffer = MFCreateMemoryBuffer(len as u32).map_err(|err| err.to_string())?;
            let mut ptr: *mut u8 = std::ptr::null_mut();
            buffer.Lock(&mut ptr, None, None).map_err(|err| err.to_string())?;
            fill(std::slice::from_raw_parts_mut(ptr, len));
            buffer.Unlock().map_err(|err| err.to_string())?;
            buffer.SetCurrentLength(len as u32).map_err(|err| err.to_string())?;
            let sample = MFCreateSample().map_err(|err| err.to_string())?;
            sample.AddBuffer(&buffer).map_err(|err| err.to_string())?;
            sample.SetSampleTime(time).map_err(|err| err.to_string())?;
            sample.SetSampleDuration(duration).map_err(|err| err.to_string())?;
            self.sink.WriteSample(stream, &sample).map_err(|err| format!("写入失败：{err}"))
        }
    }

    fn finish(self) -> Result<(), String> {
        unsafe { self.sink.Finalize().map_err(|err| format!("无法完成视频文件：{err}")) }
    }
}

// ------------------------------------------------------------ audio

const IEEE_FLOAT: GUID = GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);

struct Capture {
    client: IAudioClient,
    capture: IAudioCaptureClient,
    channels: usize,
    float: bool,
    bits: u16,
    resampler: Resampler,
    queue: VecDeque<[f32; 2]>,
}

impl Capture {
    /// `loopback` records what the speakers play; otherwise the default mic.
    fn open(loopback: bool) -> Result<Self, String> {
        unsafe {
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).map_err(|err| err.to_string())?;
            let flow = if loopback { eRender } else { eCapture };
            let device = enumerator.GetDefaultAudioEndpoint(flow, eConsole).map_err(|err| err.to_string())?;
            let client: IAudioClient = device.Activate(CLSCTX_ALL, None).map_err(|err| err.to_string())?;
            let format = client.GetMixFormat().map_err(|err| err.to_string())?;
            let fmt: WAVEFORMATEX = std::ptr::read_unaligned(format);
            let mut float = fmt.wFormatTag == 3;
            if fmt.wFormatTag == 0xFFFE && fmt.cbSize >= 22 {
                // WAVEFORMATEXTENSIBLE: SubFormat follows 18 + 2 + 4 bytes.
                let sub = std::ptr::read_unaligned((format as *const u8).add(24) as *const GUID);
                float = sub == IEEE_FLOAT;
            }
            let flags = if loopback { AUDCLNT_STREAMFLAGS_LOOPBACK } else { 0 };
            let init = client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 2_000_000, 0, format, None);
            CoTaskMemFree(Some(format as *const _));
            init.map_err(|err| err.to_string())?;
            let capture: IAudioCaptureClient = client.GetService().map_err(|err| err.to_string())?;
            client.Start().map_err(|err| err.to_string())?;
            Ok(Self {
                client,
                capture,
                channels: fmt.nChannels.max(1) as usize,
                float,
                bits: fmt.wBitsPerSample,
                resampler: Resampler::new(fmt.nSamplesPerSec, RATE),
                queue: VecDeque::new(),
            })
        }
    }

    /// Read every pending packet. `keep` false throws the sound away.
    fn drain(&mut self, keep: bool) {
        let mut frames_in = Vec::new();
        unsafe {
            loop {
                let Ok(size) = self.capture.GetNextPacketSize() else {
                    break;
                };
                if size == 0 {
                    break;
                }
                let mut data: *mut u8 = std::ptr::null_mut();
                let mut count = 0u32;
                let mut flags = 0u32;
                if self.capture.GetBuffer(&mut data, &mut count, &mut flags, None, None).is_err() {
                    break;
                }
                if keep {
                    let silent = flags & 2 != 0 || data.is_null();
                    let bytes = self.bits as usize / 8;
                    let frame_bytes = bytes * self.channels;
                    for index in 0..count as usize {
                        if silent {
                            frames_in.push([0.0, 0.0]);
                            continue;
                        }
                        let base = data.add(index * frame_bytes);
                        let read = |channel: usize| -> f32 {
                            let p = base.add(channel.min(self.channels - 1) * bytes);
                            match (self.float, self.bits) {
                                (true, 32) => std::ptr::read_unaligned(p as *const f32),
                                (false, 16) => std::ptr::read_unaligned(p as *const i16) as f32 / 32768.0,
                                (false, 32) => std::ptr::read_unaligned(p as *const i32) as f32 / 2_147_483_648.0,
                                (false, 24) => {
                                    let v = (*p as i32) | ((*p.add(1) as i32) << 8) | ((*p.add(2) as i8 as i32) << 16);
                                    v as f32 / 8_388_608.0
                                }
                                _ => 0.0,
                            }
                        };
                        frames_in.push([read(0), read(1)]);
                    }
                }
                let _ = self.capture.ReleaseBuffer(count);
            }
        }
        if keep && !frames_in.is_empty() {
            self.resampler.push(&frames_in, &mut self.queue);
        }
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        unsafe {
            let _ = self.client.Stop();
        }
    }
}

// ------------------------------------------------------------ cursor

mod cursor {
    use windows_sys::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC,
        DeleteObject, HBITMAP, HDC, HGDIOBJ, SelectObject,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CURSORINFO, CURSOR_SHOWING, DI_NORMAL, DrawIconEx, GetCursorInfo, GetIconInfo, ICONINFO,
    };

    /// Side of the patch the cursor is drawn in. Covers large accessibility
    /// cursors at 200%.
    const PATCH: u32 = 256;

    /// A small DIB: the pixels under the cursor are copied in, the cursor is
    /// drawn with GDI, and the patch is copied back. The frame itself is
    /// never copied as a whole.
    pub struct Layer {
        dc: HDC,
        bmp: HBITMAP,
        old: HGDIOBJ,
        bits: *mut u8,
        w: u32,
        h: u32,
    }

    impl Layer {
        pub fn new(w: u32, h: u32) -> Result<Self, String> {
            let (region_w, region_h) = (w, h);
            let (w, h) = (PATCH, PATCH);
            unsafe {
                let dc = CreateCompatibleDC(std::ptr::null_mut());
                if dc.is_null() {
                    return Err("无法创建画面缓冲".into());
                }
                let mut info: BITMAPINFO = std::mem::zeroed();
                info.bmiHeader = BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w as i32,
                    biHeight: -(h as i32),
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    ..std::mem::zeroed()
                };
                let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
                let bmp = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
                if bmp.is_null() || bits.is_null() {
                    DeleteDC(dc);
                    return Err("无法创建画面缓冲".into());
                }
                let old = SelectObject(dc, bmp as HGDIOBJ);
                Ok(Self { dc, bmp, old, bits: bits.cast(), w: region_w, h: region_h })
            }
        }

        /// Draw the cursor into `frame` (top-down BGRA of the region at x, y).
        pub fn draw(&mut self, frame: &mut [u8], x: i32, y: i32) {
            unsafe {
                let mut info: CURSORINFO = std::mem::zeroed();
                info.cbSize = std::mem::size_of::<CURSORINFO>() as u32;
                if GetCursorInfo(&mut info) == 0 || info.flags & CURSOR_SHOWING == 0 || info.hCursor.is_null() {
                    return;
                }
                let mut icon: ICONINFO = std::mem::zeroed();
                let (hx, hy) = if GetIconInfo(info.hCursor, &mut icon) != 0 {
                    if !icon.hbmMask.is_null() {
                        DeleteObject(icon.hbmMask as HGDIOBJ);
                    }
                    if !icon.hbmColor.is_null() {
                        DeleteObject(icon.hbmColor as HGDIOBJ);
                    }
                    (icon.xHotspot as i32, icon.yHotspot as i32)
                } else {
                    (0, 0)
                };
                let cx = info.ptScreenPos.x - x - hx;
                let cy = info.ptScreenPos.y - y - hy;
                let p = PATCH as i32;
                // Part of the patch that lies inside the region.
                let x0 = cx.max(0);
                let y0 = cy.max(0);
                let x1 = (cx + p).min(self.w as i32);
                let y1 = (cy + p).min(self.h as i32);
                if x0 >= x1 || y0 >= y1 || frame.len() < self.w as usize * self.h as usize * 4 {
                    return;
                }
                let stride = self.w as usize * 4;
                let patch_stride = PATCH as usize * 4;
                let span = (x1 - x0) as usize * 4;
                for row in y0..y1 {
                    let src = row as usize * stride + x0 as usize * 4;
                    let dst = (row - cy) as usize * patch_stride + (x0 - cx) as usize * 4;
                    std::ptr::copy_nonoverlapping(frame.as_ptr().add(src), self.bits.add(dst), span);
                }
                DrawIconEx(self.dc, 0, 0, info.hCursor, 0, 0, 0, std::ptr::null_mut(), DI_NORMAL);
                for row in y0..y1 {
                    let dst = row as usize * stride + x0 as usize * 4;
                    let src = (row - cy) as usize * patch_stride + (x0 - cx) as usize * 4;
                    std::ptr::copy_nonoverlapping(self.bits.add(src), frame.as_mut_ptr().add(dst), span);
                }
            }
        }
    }

    impl Drop for Layer {
        fn drop(&mut self) {
            unsafe {
                SelectObject(self.dc, self.old);
                DeleteObject(self.bmp as HGDIOBJ);
                DeleteDC(self.dc);
            }
        }
    }
}

// ------------------------------------------------------------ frame

/// Red click-through border just outside the recorded region.
mod frame {
    use super::AtomicIsize;
    use std::sync::atomic::Ordering;
    use windows_sys::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{BeginPaint, CreateSolidBrush, DeleteObject, EndPaint, FillRect, PAINTSTRUCT};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, IDC_ARROW, LWA_COLORKEY, LoadCursorW,
        RegisterClassW, SW_SHOWNOACTIVATE, SetLayeredWindowAttributes, SetWindowDisplayAffinity, ShowWindow,
        WDA_EXCLUDEFROMCAPTURE, WM_ERASEBKGND, WM_PAINT, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
        WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
    };

    const KEY: COLORREF = 0x00FF_00FF;
    static BW: AtomicIsize = AtomicIsize::new(2);
    static SCALE_X100: AtomicIsize = AtomicIsize::new(100);
    /// Countdown digit painted in the middle; 0 hides it.
    static COUNT: AtomicIsize = AtomicIsize::new(0);

    /// Safe from any thread: only stores the digit and invalidates.
    pub fn show_count(hwnd: isize, value: u32) {
        COUNT.store(value as isize, Ordering::SeqCst);
        if hwnd != 0 {
            unsafe { windows_sys::Win32::Graphics::Gdi::InvalidateRect(hwnd as HWND, std::ptr::null(), 0) };
        }
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub fn create(x: i32, y: i32, w: i32, h: i32, scale: f64) -> Result<isize, String> {
        let bw = ((2.0 * scale).round() as i32).max(2);
        BW.store(bw as isize, Ordering::SeqCst);
        SCALE_X100.store((scale * 100.0).round() as isize, Ordering::SeqCst);
        let class = wide("TipRecFrame");
        unsafe {
            let mut wc: WNDCLASSW = std::mem::zeroed();
            wc.lpfnWndProc = Some(proc_);
            wc.hInstance = GetModuleHandleW(std::ptr::null());
            wc.hCursor = LoadCursorW(std::ptr::null_mut(), IDC_ARROW);
            wc.lpszClassName = class.as_ptr();
            RegisterClassW(&wc);
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                class.as_ptr(),
                wide("Tip 录屏").as_ptr(),
                WS_POPUP,
                x - bw,
                y - bw,
                w + bw * 2,
                h + bw * 2,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                GetModuleHandleW(std::ptr::null()),
                std::ptr::null(),
            );
            if hwnd.is_null() {
                return Err("无法创建录屏边框".into());
            }
            SetLayeredWindowAttributes(hwnd, KEY, 0, LWA_COLORKEY);
            SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            Ok(hwnd as isize)
        }
    }

    pub fn destroy(hwnd: isize) {
        if hwnd != 0 {
            unsafe { DestroyWindow(hwnd as HWND) };
        }
    }

    fn fill(dc: windows_sys::Win32::Graphics::Gdi::HDC, x: i32, y: i32, w: i32, h: i32, color: COLORREF) {
        unsafe {
            let brush = CreateSolidBrush(color);
            FillRect(dc, &RECT { left: x, top: y, right: x + w, bottom: y + h }, brush);
            DeleteObject(brush);
        }
    }

    fn paint_count(dc: windows_sys::Win32::Graphics::Gdi::HDC, w: i32, h: i32, count: i32) {
        use crate::palette::cref;
        use windows_sys::Win32::Graphics::Gdi::{
            CreateFontW, CreatePen, DEFAULT_CHARSET, DT_CENTER, DT_SINGLELINE, DT_VCENTER, DrawTextW, Ellipse,
            PS_SOLID, SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
        };
        let p = crate::palette::current();
        let scale = SCALE_X100.load(Ordering::SeqCst) as f64 / 100.0;
        let d = ((150.0 * scale) as i32).min(w.min(h) - 8).max(40);
        let (x, y) = ((w - d) / 2, (h - d) / 2);
        let face: [u16; 6] = [b'S' as u16, b'e' as u16, b'g' as u16, b'o' as u16, b'e' as u16, 0];
        unsafe {
            let brush = CreateSolidBrush(cref(p.base));
            let pen = CreatePen(PS_SOLID, 1, cref(p.edge));
            let old_brush = SelectObject(dc, brush);
            let old_pen = SelectObject(dc, pen);
            Ellipse(dc, x, y, x + d, y + d);
            SelectObject(dc, old_pen);
            SelectObject(dc, old_brush);
            DeleteObject(pen);
            DeleteObject(brush);
            let font = CreateFontW(-(d * 6 / 10), 0, 0, 0, 700, 0, 0, 0, DEFAULT_CHARSET as u32, 0, 0, 5, 0, face.as_ptr());
            let old_font = SelectObject(dc, font);
            SetBkMode(dc, TRANSPARENT as i32);
            SetTextColor(dc, cref(p.ink));
            let text: Vec<u16> = count.to_string().encode_utf16().collect();
            let mut rect = RECT { left: x, top: y, right: x + d, bottom: y + d };
            DrawTextW(dc, text.as_ptr(), text.len() as i32, &mut rect, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
            SelectObject(dc, old_font);
            DeleteObject(font);
        }
    }

    unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        unsafe {
            match msg {
                WM_ERASEBKGND => 1,
                WM_PAINT => {
                    let mut paint: PAINTSTRUCT = std::mem::zeroed();
                    let dc = BeginPaint(hwnd, &mut paint);
                    let mut c: RECT = std::mem::zeroed();
                    GetClientRect(hwnd, &mut c);
                    let bw = BW.load(Ordering::SeqCst) as i32;
                    let red: COLORREF = crate::palette::cref(crate::palette::RECORDING);
                    fill(dc, 0, 0, c.right, c.bottom, KEY);
                    fill(dc, 0, 0, c.right, bw, red);
                    fill(dc, 0, c.bottom - bw, c.right, bw, red);
                    fill(dc, 0, 0, bw, c.bottom, red);
                    fill(dc, c.right - bw, 0, bw, c.bottom, red);
                    let count = COUNT.load(Ordering::SeqCst);
                    if count > 0 {
                        paint_count(dc, c.right, c.bottom, count as i32);
                    }
                    EndPaint(hwnd, &paint);
                    0
                }
                _ => DefWindowProcW(hwnd, msg, wparam, lparam),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Real devices: `cargo test --lib recorder::tests::pipeline_smoke -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn pipeline_smoke() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            MFStartup(MF_VERSION, MFSTARTUP_FULL).unwrap();
        }
        let path = std::env::temp_dir().join("tip-rec-smoke.mp4");
        let t = Instant::now();
        let writer = Writer::new(&path, (2438, 1270), (2072, 1080), 60, 12_000_000).unwrap();
        eprintln!("writer {:?}", t.elapsed());
        crate::dxgi::warm();
        let monitor = Area { x: 0, y: 0, width: 3840, height: 2160, scale: 1.5, work_bottom: 2100 };
        let target = Target { monitor, x: 512, y: 398, w: 2438, h: 1270, out_w: 2072, out_h: 1080, fps: 60, bitrate: 12_000_000 };
        let mut layer = cursor::Layer::new(target.w, target.h).unwrap();
        let mut buffer = vec![0u8; 2438 * 1270 * 4];
        let mut clean = vec![0u8; buffer.len()];
        for _ in 0..6 {
            let g = Instant::now();
            let c = crate::dxgi::try_crop(0, 0, 3840, 2160, (512, 398, 2438, 1270), Vec::new());
            let kind = match &c { Some(crate::dxgi::Crop::Fresh(_)) => "fresh", Some(crate::dxgi::Crop::Unchanged(_)) => "same", None => "none" };
            let d = g.elapsed();
            let m = Instant::now();
            buffer.copy_from_slice(&clean);
            eprintln!("crop {d:?} {kind} memcpy {:?}", m.elapsed());
            std::thread::sleep(Duration::from_millis(16));
        }
        for _ in 0..5 {
            let g = Instant::now();
            let full = crate::dxgi::try_grab(0, 0, 3840, 2160);
            let d = g.elapsed();
            let c = Instant::now();
            layer.draw(&mut buffer, 512, 398);
            eprintln!("try_grab {d:?} some={} cursor {:?}", full.is_some(), c.elapsed());
        }
        let t = Instant::now();
        for i in 0..15 {
            let g = Instant::now();
            let (pixels, _) = grab(target, &mut layer, std::mem::take(&mut clean));
            clean = pixels;
            let grab_t = g.elapsed();
            let e = Instant::now();
            writer.video(&clean, target.w, target.h, i * HNS / 60, HNS / 60).unwrap();
            eprintln!("frame {i} grab {grab_t:?} encode {:?}", e.elapsed());
        }
        eprintln!("15 frames {:?}", t.elapsed());
        let t = Instant::now();
        let mut sys = Capture::open(true).unwrap();
        eprintln!("loopback open {:?}", t.elapsed());
        std::thread::sleep(Duration::from_millis(200));
        sys.drain(true);
        eprintln!("queued {}", sys.queue.len());
        writer.audio(&vec![0i16; 4800 * 2], 0, HNS / 10).unwrap();
        let t = Instant::now();
        writer.finish().unwrap();
        eprintln!("finish {:?} size {}", t.elapsed(), std::fs::metadata(&path).unwrap().len());
    }

    #[test]
    fn place_moves_the_file_and_replaces_an_old_one() {
        let dir = std::env::temp_dir().join(format!("tip-place-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("out")).unwrap();
        let src = dir.join("rec.mp4");
        let dst = dir.join("out").join("rec.mp4");
        std::fs::write(&src, b"new").unwrap();
        std::fs::write(&dst, b"old").unwrap();
        assert_eq!(place(&src, &dst).unwrap(), dst);
        assert!(!src.exists());
        assert_eq!(std::fs::read(&dst).unwrap(), b"new");
        assert_eq!(short(&dst), "out\\rec.mp4");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
