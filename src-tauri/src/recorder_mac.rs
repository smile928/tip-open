//! 录屏 for macOS.
//!
//! Same flow as Windows (`recorder.rs`): the region comes from the screenshot
//! overlay (`ShotMode::Record`), a red click-through frame marks it, and the
//! `recbar` webview sits beside it. Frames and system sound come from one
//! ScreenCaptureKit stream whose filter leaves out every Tip window except
//! 屏幕画板, so the frame, the bar and toasts are never recorded while the
//! marks are. The cursor is drawn by ScreenCaptureKit. The microphone comes
//! from the same stream (macOS 15+).
//!
//! The record thread owns the timeline, as on Windows: it stamps the newest
//! frame at the wall clock minus pauses, mixes both sound sources into one
//! stereo 48 kHz track that follows the same clock, and hands both to
//! AVAssetWriter (H.264 + AAC in an MP4).
//!
//! A 3-second countdown is shown in the middle of the region before the
//! first frame. 完成 asks where to save; the default is `~/Movies/Tip`.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use block2::RcBlock;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{AnyClass, AnyObject, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AllocAnyThread, DefinedClass, Message, define_class, msg_send, sel};
use objc2_av_foundation::{
    AVAssetWriter, AVAssetWriterInput, AVAssetWriterInputPixelBufferAdaptor, AVAssetWriterStatus, AVFileTypeMPEG4,
    AVMediaTypeAudio, AVMediaTypeVideo, AVVideoAverageBitRateKey, AVVideoCodecKey, AVVideoCodecTypeH264,
    AVVideoCompressionPropertiesKey, AVVideoExpectedSourceFrameRateKey, AVVideoHeightKey,
    AVVideoMaxKeyFrameIntervalKey, AVVideoWidthKey,
};
use objc2_core_audio_types::{AudioBuffer, AudioBufferList, AudioStreamBasicDescription};
use objc2_core_foundation::{CFRetained, CGPoint, CGRect, CGSize};
use objc2_core_media::{
    CMAudioFormatDescriptionCreate, CMAudioFormatDescriptionGetStreamBasicDescription,
    CMAudioSampleBufferCreateReadyWithPacketDescriptions, CMBlockBuffer, CMFormatDescription, CMSampleBuffer, CMTime,
};
use objc2_core_video::CVPixelBuffer;
use objc2_foundation::{NSArray, NSDictionary, NSError, NSNumber, NSString, NSURL};
use objc2_screen_capture_kit::{
    SCContentFilter, SCDisplay, SCRunningApplication, SCShareableContent, SCStream, SCStreamConfiguration,
    SCStreamDelegate, SCStreamOutput, SCStreamOutputType, SCWindow,
};
use serde::Serialize;
use tauri::{AppHandle, Manager, PhysicalPosition, PhysicalSize, Runtime, WebviewUrl, WebviewWindowBuilder};

use crate::board::Area;
use crate::record_common::{Resampler, Settings, output_size};

const RATE: u32 = 48_000;
const BAR: &str = "recbar";
const BAR_W: f64 = 404.0;
const BAR_H: f64 = 48.0;
/// The selection overlay needs a frame or two to leave the screen.
const SETTLE: Duration = Duration::from_millis(220);
const COUNTDOWN: u32 = 3;
/// ScreenCaptureKit only sends a frame when the picture changes. A still
/// screen is written again this often, so there is something to seek to.
const REPEAT: Duration = Duration::from_secs(1);
/// Video timestamps are in microseconds.
const US: i64 = 1_000_000;
/// `NSStatusWindowLevel`: above 屏幕画板 (floating) and ordinary windows.
pub(crate) const LEVEL: isize = 25;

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
    /// Newest picture from ScreenCaptureKit; `fresh` until written.
    latest: Mutex<Option<Picture>>,
    fresh: AtomicBool,
    sys_audio: Mutex<Sound>,
    mic_audio: Mutex<Sound>,
    /// Why ScreenCaptureKit stopped the stream on its own.
    failure: Mutex<Option<String>>,
    /// The running stream, so 屏幕画板 can be let into it once it opens.
    stream: Mutex<Option<Live>>,
}

/// Sound from one source, at `RATE`, waiting to be mixed.
#[derive(Default)]
struct Sound {
    /// Source rate and its resampler.
    resampler: Option<(u32, Resampler)>,
    queue: VecDeque<[f32; 2]>,
}

struct Picture(CFRetained<CVPixelBuffer>);
// Pixel buffers are reference counted and safe to hand between threads.
unsafe impl Send for Picture {}

/// ScreenCaptureKit objects are thread-safe.
struct Live {
    stream: Retained<SCStream>,
    monitor: Area,
}
unsafe impl Send for Live {}

struct Rec {
    shared: Arc<Shared>,
    frame: frame::Frame,
    monitor: Area,
    region: crate::board::Anchor,
}

static REC: Mutex<Option<Rec>> = Mutex::new(None);
/// Last choice for the two audio switches.
static WANT_SYSTEM: AtomicBool = AtomicBool::new(true);
static WANT_MIC: AtomicBool = AtomicBool::new(false);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|err| err.into_inner())
}

fn rec() -> MutexGuard<'static, Option<Rec>> {
    lock(&REC)
}

pub fn is_recording() -> bool {
    rec().is_some()
}

/// Recorded monitor and region, for placing 屏幕画板's tool strip.
pub fn placement<R: Runtime>(_app: &AppHandle<R>) -> Option<(Area, crate::board::Anchor)> {
    rec().as_ref().map(|rec| (rec.monitor, rec.region))
}

/// Start recording `region` (physical, relative to the monitor's origin).
/// Main thread: the frame and the bar are AppKit windows.
pub fn start<R: Runtime>(app: &AppHandle<R>, monitor: Area, region: crate::geom::PxRect) -> Result<(), String> {
    if is_recording() {
        return Err("已经在录屏".into());
    }
    if AnyClass::get(c"SCStream").is_none() {
        return Err("录屏需要 macOS 12.3 或更高版本".into());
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
    let frame = frame::create(monitor, x, y, w as i32, h as i32, crate::palette::hex(crate::palette::RECORDING));
    let region = crate::board::Anchor { x, y, width: w as i32, height: h as i32 };
    *rec() = Some(Rec { shared: shared.clone(), frame, monitor, region });
    if let Err(err) = open_bar(app, monitor, x, y, w as i32, h as i32) {
        eprintln!("[tip] 录屏控制条: {err}");
    }
    let board = board_window(app);
    let app = app.clone();
    std::thread::Builder::new()
        .name("tip-record".into())
        .spawn(move || {
            std::thread::sleep(SETTLE);
            let (out_w, out_h) = output_size(w, h, settings.short_side);
            let bitrate = settings.bitrate(out_w, out_h);
            crate::shot::log_note(&format!("record output {out_w}x{out_h} fps={} bitrate={bitrate}", settings.fps));
            let target = Target { monitor, x, y, w, h, out_w, out_h, fps: settings.fps, bitrate };
            let result = record(&app, &shared, target, board, frame, &path);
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
fn countdown<R: Runtime>(app: &AppHandle<R>, shared: &Shared, frame: frame::Frame) -> bool {
    for left in (1..=COUNTDOWN).rev() {
        shared.countdown.store(left as u64, Ordering::SeqCst);
        frame::show_count(app, frame, left);
        for _ in 0..20 {
            if shared.stop.load(Ordering::SeqCst) {
                frame::show_count(app, frame, 0);
                return false;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    shared.countdown.store(0, Ordering::SeqCst);
    frame::show_count(app, frame, 0);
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

/// Called when 屏幕画板 opens: keep the bar in front and let the board into
/// the recording. It may have been built after the stream started.
pub fn raise_bar<R: Runtime>(app: &AppHandle<R>) {
    if let Some(bar) = app.get_webview_window(BAR) {
        if let Ok(window) = bar.ns_window() {
            let window = window as *mut AnyObject;
            unsafe {
                let _: () = msg_send![window, orderFrontRegardless];
            }
        }
    }
    let Some(shared) = rec().as_ref().map(|rec| rec.shared.clone()) else {
        return;
    };
    let board = board_window(app);
    std::thread::spawn(move || {
        let Some((stream, monitor)) = lock(&shared.stream).as_ref().map(|live| (live.stream.clone(), live.monitor))
        else {
            return;
        };
        let refreshed = shareable_content().and_then(|content| content_filter(&content, monitor, board));
        match refreshed {
            Ok(filter) => unsafe { stream.updateContentFilter_completionHandler(&filter, None) },
            Err(err) => crate::shot::log_note(&format!("record filter refresh: {err}")),
        }
    });
}

/// 屏幕画板's window number; it is the one Tip window that is recorded.
fn board_window<R: Runtime>(app: &AppHandle<R>) -> Option<u32> {
    let board = app.get_webview_window(crate::board::BOARD)?;
    let window = board.ns_window().ok()? as *mut AnyObject;
    let number: isize = unsafe { msg_send![window, windowNumber] };
    u32::try_from(number).ok().filter(|number| *number > 0)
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
            // Let the event loop finish closing the board and the bar first,
            // so nothing floating is left over the panel.
            let app = app.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(200));
                let handle = app.clone();
                let _ = app.run_on_main_thread(move || {
                    crate::shot::log_note("record save dialog");
                    let target = choose_target(&path);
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

/// `~/Movies/Tip`, the default place for recordings.
fn default_dir() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    home.join("Movies").join("Tip")
}

/// Where the finished file should go. Cancel means `~/Movies/Tip`.
/// Main thread.
fn choose_target(path: &Path) -> PathBuf {
    let name = path.file_name().map(|name| name.to_string_lossy().to_string()).unwrap_or_default();
    let dir = lock(&LAST_DIR).clone().unwrap_or_else(default_dir);
    let _ = std::fs::create_dir_all(&dir);
    // A menu-bar app is not active; the panel would open behind other apps.
    unsafe {
        let app: *mut AnyObject = msg_send![objc2::class!(NSApplication), sharedApplication];
        let _: () = msg_send![app, activateIgnoringOtherApps: true];
    }
    match crate::annotate_mac::choose_save_path(&dir, &name, "保存录屏", "mp4") {
        Some(target) => {
            if let Some(parent) = target.parent() {
                *lock(&LAST_DIR) = Some(parent.to_path_buf());
            }
            target
        }
        None => default_dir().join(name),
    }
}

/// Move the recording from its temporary folder to `target`.
fn place(path: &Path, target: &Path) -> Result<PathBuf, String> {
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(|err| err.to_string())?;
    }
    if target.exists() {
        let _ = std::fs::remove_file(target);
    }
    if std::fs::rename(path, target).is_ok() {
        return Ok(target.to_path_buf());
    }
    // Another volume: copy, then clean up.
    std::fs::copy(path, target).map_err(|err| err.to_string())?;
    let _ = std::fs::remove_file(path);
    Ok(target.to_path_buf())
}

/// `文件夹/文件名` for a toast that fits on one or two lines.
fn short(path: &Path) -> String {
    let name = path.file_name().map(|name| name.to_string_lossy().to_string()).unwrap_or_default();
    match path.parent().and_then(|parent| parent.file_name()) {
        Some(folder) => format!("{}/{name}", folder.to_string_lossy()),
        None => path.display().to_string(),
    }
}

/// Recordings are written to a temporary folder first and moved once a
/// place is chosen.
fn output_path() -> Result<PathBuf, String> {
    let dir = std::env::temp_dir().join("Tip-record");
    std::fs::create_dir_all(&dir).map_err(|err| format!("无法创建 {}：{err}", dir.display()))?;
    let stamp = crate::annotate_mac::stamp_name();
    let stamp = stamp.trim_start_matches("Tip-").trim_end_matches(".png");
    let path = dir.join(format!("Tip录屏-{stamp}.mp4"));
    // AVAssetWriter will not replace a file.
    let _ = std::fs::remove_file(&path);
    Ok(path)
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
    let bw = (BAR_W * monitor.scale).round() as i32;
    let bh = (BAR_H * monitor.scale).round() as i32;
    let gap = (10.0 * monitor.scale).round() as i32;
    let bx = (x + (w - bw) / 2).clamp(monitor.x, monitor.x + monitor.width as i32 - bw);
    // Below the region when it fits on the monitor, otherwise just inside its
    // bottom edge (the bar is not recorded). Never off screen.
    let bottom = monitor.work_bottom.min(monitor.y + monitor.height as i32);
    let by = if y + h + gap + bh <= bottom { y + h + gap } else { (y + h).min(bottom) - gap - bh };
    let by = by.max(monitor.y);
    // Size first: macOS resizes about the bottom-left corner.
    let _ = bar.set_size(PhysicalSize::new(bw as u32, bh as u32));
    let _ = bar.set_position(PhysicalPosition::new(bx, by));
    if let Ok(window) = bar.ns_window() {
        let window = window as *mut AnyObject;
        unsafe {
            let _: () = msg_send![window, setLevel: LEVEL];
            let _: () = msg_send![window, setCollectionBehavior: frame::ALL_SPACES];
        }
    }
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
    /// Encoded size; ScreenCaptureKit scales the region to it.
    out_w: u32,
    out_h: u32,
    fps: u32,
    bitrate: u32,
}

/// `Ok(false)` when stopped during the countdown.
fn record<R: Runtime>(
    app: &AppHandle<R>,
    shared: &Arc<Shared>,
    target: Target,
    board: Option<u32>,
    frame: frame::Frame,
    path: &Path,
) -> Result<bool, String> {
    let writer = autoreleasepool(|_| Writer::new(path, target.out_w, target.out_h, target.fps, target.bitrate))?;
    // The stream runs through the countdown, so the first frame is ready.
    let stream = match autoreleasepool(|_| Stream::open(shared, target, board)) {
        Ok(stream) => stream,
        Err(err) => {
            writer.cancel();
            return Err(err);
        }
    };
    if !countdown(app, shared, frame) {
        stream.close(shared);
        writer.cancel();
        return Ok(false);
    }
    let result = run(app, shared, &stream, &writer, target);
    stream.close(shared);
    match result {
        Ok(end) => autoreleasepool(|_| writer.finish(end)).map(|()| true),
        Err(err) => {
            writer.cancel();
            Err(err)
        }
    }
}

/// The recording loop. Returns the media time it ended at, in microseconds.
fn run<R: Runtime>(
    app: &AppHandle<R>,
    shared: &Shared,
    stream: &Stream,
    writer: &Writer,
    target: Target,
) -> Result<i64, String> {
    let frame_us = US / target.fps as i64;
    let started = Instant::now();
    let mut paused_total = Duration::ZERO;
    let mut paused_at: Option<Instant> = None;
    let mut next_video: i64 = 0;
    let mut last_video: i64 = -1;
    let mut last_sent = Instant::now();
    let mut resumed = false;
    let mut audio_written: u64 = 0;
    let mut mic_on = stream.mic;
    let mut mic_warned = false;
    let mut frames: u64 = 0;
    crate::shot::log_note("record loop running");
    loop {
        if shared.stop.load(Ordering::SeqCst) {
            break;
        }
        if let Some(err) = lock(&shared.failure).take() {
            return Err(err);
        }
        let want_mic = shared.mic.load(Ordering::SeqCst);
        if want_mic != mic_on {
            if stream.set_mic(want_mic) {
                mic_on = want_mic;
            } else if want_mic && !mic_warned {
                mic_warned = true;
                crate::window::show_toast(app, "录制麦克风需要 macOS 15 或更高版本", None);
            }
        }
        let paused = shared.paused.load(Ordering::SeqCst);
        if paused {
            paused_at.get_or_insert_with(Instant::now);
            std::thread::sleep(Duration::from_millis(15));
            continue;
        }
        if let Some(at) = paused_at.take() {
            paused_total += at.elapsed();
            // The screen may have changed while paused without a new frame.
            resumed = true;
        }
        let media = started.elapsed().saturating_sub(paused_total);
        let media_us = media.as_micros() as i64;
        shared.media_ms.store(media.as_millis() as u64, Ordering::SeqCst);

        if media_us >= next_video {
            let fresh = shared.fresh.swap(false, Ordering::SeqCst);
            if fresh || resumed || last_video < 0 || last_sent.elapsed() >= REPEAT {
                let picture = lock(&shared.latest).as_ref().map(|picture| picture.0.clone());
                if let Some(picture) = picture {
                    // Stamp with the real capture time; never step backwards.
                    let time = if last_video < 0 { 0 } else { media_us.max(last_video + 1) };
                    if autoreleasepool(|_| writer.video(&picture, time))? {
                        last_video = time;
                        last_sent = Instant::now();
                        resumed = false;
                        frames += 1;
                        if frames == 1 || frames % 300 == 0 {
                            crate::shot::log_note(&format!("record frames={frames} media_ms={}", media.as_millis()));
                        }
                    }
                }
            }
            next_video += frame_us;
            if next_video < media_us {
                next_video = media_us;
            }
        }

        let due = (media_us as u128 * RATE as u128 / US as u128) as u64;
        if due > audio_written + RATE as u64 / 50 {
            let count = (due - audio_written) as usize;
            let mut sys = lock(&shared.sys_audio);
            let mut mic = lock(&shared.mic_audio);
            if !shared.system.load(Ordering::SeqCst) {
                sys.queue.clear();
            }
            if !want_mic {
                mic.queue.clear();
            }
            let mut pcm = Vec::with_capacity(count * 2);
            for _ in 0..count {
                let mut left = 0.0f32;
                let mut right = 0.0f32;
                for sound in [&mut *sys, &mut *mic] {
                    if let Some([l, r]) = sound.queue.pop_front() {
                        left += l;
                        right += r;
                    }
                }
                pcm.push((left.clamp(-1.0, 1.0) * 32767.0) as i16);
                pcm.push((right.clamp(-1.0, 1.0) * 32767.0) as i16);
            }
            // Device clocks drift a little; never let a queue lag far behind.
            for sound in [&mut *sys, &mut *mic] {
                if sound.queue.len() > RATE as usize / 4 {
                    let extra = sound.queue.len() - RATE as usize / 20;
                    sound.queue.drain(..extra);
                }
            }
            drop(sys);
            drop(mic);
            autoreleasepool(|_| writer.audio(&pcm, audio_written))?;
            audio_written = due;
        }

        let now_us = started.elapsed().saturating_sub(paused_total).as_micros() as i64;
        let wait = ((next_video - now_us) / 1000).clamp(0, 10) as u64;
        if wait > 0 {
            std::thread::sleep(Duration::from_millis(wait));
        }
    }
    crate::shot::log_note(&format!("record finalize frames={frames}"));
    let end = started.elapsed().saturating_sub(paused_at.map(|at| at.elapsed()).unwrap_or_default());
    let end = end.saturating_sub(paused_total).as_micros() as i64;
    Ok(end.max(last_video + frame_us))
}

// ------------------------------------------------------------ capture

define_class!(
    // SAFETY: NSObject has no subclassing requirements, and Output has no Drop.
    #[unsafe(super(NSObject))]
    #[name = "TipRecordOutput"]
    #[ivars = Arc<Shared>]
    struct Output;

    unsafe impl NSObjectProtocol for Output {}

    unsafe impl SCStreamOutput for Output {
        #[unsafe(method(stream:didOutputSampleBuffer:ofType:))]
        fn did_output(&self, _stream: &SCStream, sample: &CMSampleBuffer, kind: SCStreamOutputType) {
            on_sample(self.ivars(), sample, kind);
        }
    }

    unsafe impl SCStreamDelegate for Output {
        #[unsafe(method(stream:didStopWithError:))]
        fn did_stop(&self, _stream: &SCStream, error: &NSError) {
            let text = error.localizedDescription().to_string();
            crate::shot::log_note(&format!("record stream stopped: {text}"));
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

/// ScreenCaptureKit's queue. Pictures replace the previous one; sound is
/// queued only while the recording runs and its switch is on.
fn on_sample(shared: &Shared, sample: &CMSampleBuffer, kind: SCStreamOutputType) {
    if shared.stop.load(Ordering::SeqCst) {
        return;
    }
    if kind == SCStreamOutputType::Screen {
        // Idle frames (nothing changed) carry no picture.
        if let Some(image) = unsafe { sample.image_buffer() } {
            *lock(&shared.latest) = Some(Picture(image));
            shared.fresh.store(true, Ordering::SeqCst);
        }
        return;
    }
    let live = shared.countdown.load(Ordering::SeqCst) == 0 && !shared.paused.load(Ordering::SeqCst);
    let (on, sound) = if kind == SCStreamOutputType::Audio {
        (shared.system.load(Ordering::SeqCst), &shared.sys_audio)
    } else if kind == SCStreamOutputType::Microphone {
        (shared.mic.load(Ordering::SeqCst), &shared.mic_audio)
    } else {
        return;
    };
    if live && on {
        unsafe { read_pcm(sample, &mut lock(sound)) };
    }
}

const LPCM: u32 = u32::from_be_bytes(*b"lpcm");
const FLAG_FLOAT: u32 = 1;
const FLAG_NON_INTERLEAVED: u32 = 1 << 5;

/// Append the sample's sound to `sound` as stereo at `RATE`.
unsafe fn read_pcm(sample: &CMSampleBuffer, sound: &mut Sound) {
    unsafe {
        let Some(format) = sample.format_description() else {
            return;
        };
        let asbd = CMAudioFormatDescriptionGetStreamBasicDescription(&format);
        if asbd.is_null() {
            return;
        }
        let asbd = *asbd;
        let bytes = asbd.mBitsPerChannel as usize / 8;
        if asbd.mFormatID != LPCM || bytes == 0 {
            return;
        }
        // kCMSampleBufferFlag_AudioBufferList_Assure16ByteAlignment
        const ALIGN: u32 = 1;
        // The list size must be exactly what CoreMedia asks for: a larger
        // one fails with kCMSampleBufferError_ArrayTooSmall.
        let mut needed = 0usize;
        let status = sample.audio_buffer_list_with_retained_block_buffer(
            &mut needed,
            std::ptr::null_mut(),
            0,
            None,
            None,
            ALIGN,
            std::ptr::null_mut(),
        );
        if status != 0 || needed < std::mem::size_of::<AudioBufferList>() {
            return;
        }
        let mut storage = vec![0u64; needed.div_ceil(8)];
        let list = storage.as_mut_ptr().cast::<AudioBufferList>();
        let mut block: *mut CMBlockBuffer = std::ptr::null_mut();
        let status = sample.audio_buffer_list_with_retained_block_buffer(
            std::ptr::null_mut(),
            list,
            needed,
            None,
            None,
            ALIGN,
            &mut block,
        );
        // Keeps the sound data alive until the end of this function.
        let _block = NonNull::new(block).map(|block| CFRetained::from_raw(block));
        if status != 0 {
            return;
        }
        let count = (*list).mNumberBuffers as usize;
        if count == 0 {
            return;
        }
        let buffers: &[AudioBuffer] = std::slice::from_raw_parts((&raw const (*list).mBuffers).cast(), count);
        let float = asbd.mFormatFlags & FLAG_FLOAT != 0;
        let planar = asbd.mFormatFlags & FLAG_NON_INTERLEAVED != 0;
        let channels = asbd.mChannelsPerFrame.max(1) as usize;
        let bits = asbd.mBitsPerChannel;
        let read = |p: *const u8| -> f32 {
            match (float, bits) {
                (true, 32) => std::ptr::read_unaligned(p as *const f32),
                (true, 64) => std::ptr::read_unaligned(p as *const f64) as f32,
                (false, 16) => std::ptr::read_unaligned(p as *const i16) as f32 / 32768.0,
                (false, 32) => std::ptr::read_unaligned(p as *const i32) as f32 / 2_147_483_648.0,
                (false, 24) => {
                    let v = (*p as i32) | ((*p.add(1) as i32) << 8) | ((*p.add(2) as i8 as i32) << 16);
                    v as f32 / 8_388_608.0
                }
                _ => 0.0,
            }
        };
        let mut frames = Vec::new();
        if planar {
            let left = buffers[0];
            let right = buffers[1.min(count - 1)];
            if left.mData.is_null() || right.mData.is_null() {
                return;
            }
            let n = (left.mDataByteSize.min(right.mDataByteSize) as usize) / bytes;
            frames.reserve(n);
            for i in 0..n {
                let l = read((left.mData as *const u8).add(i * bytes));
                let r = read((right.mData as *const u8).add(i * bytes));
                frames.push([l, r]);
            }
        } else {
            let data = buffers[0];
            if data.mData.is_null() {
                return;
            }
            let frame_bytes = bytes * channels;
            let n = data.mDataByteSize as usize / frame_bytes;
            let right = 1.min(channels - 1) * bytes;
            frames.reserve(n);
            for i in 0..n {
                let base = (data.mData as *const u8).add(i * frame_bytes);
                frames.push([read(base), read(base.add(right))]);
            }
        }
        let rate = asbd.mSampleRate.round() as u32;
        if sound.resampler.as_ref().map(|(from, _)| *from) != Some(rate) {
            sound.resampler = Some((rate, Resampler::new(rate, RATE)));
        }
        if let Some((_, resampler)) = sound.resampler.as_mut() {
            resampler.push(&frames, &mut sound.queue);
        }
    }
}

struct Stream {
    stream: Retained<SCStream>,
    config: Retained<SCStreamConfiguration>,
    _output: Retained<Output>,
    /// The stream can carry the microphone (macOS 15+).
    can_mic: bool,
    mic: bool,
}

impl Stream {
    fn open(shared: &Arc<Shared>, target: Target, board: Option<u32>) -> Result<Self, String> {
        let content = shareable_content()?;
        let filter = content_filter(&content, target.monitor, board)?;
        let scale = target.monitor.scale;
        unsafe {
            let config = SCStreamConfiguration::new();
            config.setWidth(target.out_w as usize);
            config.setHeight(target.out_h as usize);
            // Points, relative to the display.
            config.setSourceRect(CGRect::new(
                CGPoint::new((target.x - target.monitor.x) as f64 / scale, (target.y - target.monitor.y) as f64 / scale),
                CGSize::new(target.w as f64 / scale, target.h as f64 / scale),
            ));
            config.setMinimumFrameInterval(CMTime::new(1, target.fps as i32));
            config.setPixelFormat(u32::from_be_bytes(*b"BGRA"));
            config.setShowsCursor(true);
            config.setQueueDepth(6);
            let can_audio = config.respondsToSelector(sel!(setCapturesAudio:));
            if can_audio {
                config.setCapturesAudio(true);
                config.setSampleRate(RATE as isize);
                config.setChannelCount(2);
                config.setExcludesCurrentProcessAudio(true);
            }
            let can_mic = config.respondsToSelector(sel!(setCaptureMicrophone:));
            let mic = can_mic && shared.mic.load(Ordering::SeqCst);
            if mic {
                config.setCaptureMicrophone(true);
            }
            let output = Output::new(shared.clone());
            let stream = SCStream::initWithFilter_configuration_delegate(
                SCStream::alloc(),
                &filter,
                &config,
                Some(ProtocolObject::from_ref(&*output)),
            );
            let handler = ProtocolObject::from_ref(&*output);
            stream
                .addStreamOutput_type_sampleHandlerQueue_error(handler, SCStreamOutputType::Screen, None)
                .map_err(|err| format!("无法读取屏幕画面：{}", err.localizedDescription()))?;
            if can_audio {
                if let Err(err) = stream.addStreamOutput_type_sampleHandlerQueue_error(handler, SCStreamOutputType::Audio, None) {
                    crate::shot::log_note(&format!("record system audio: {}", err.localizedDescription()));
                }
            }
            if can_mic {
                if let Err(err) =
                    stream.addStreamOutput_type_sampleHandlerQueue_error(handler, SCStreamOutputType::Microphone, None)
                {
                    crate::shot::log_note(&format!("record mic: {}", err.localizedDescription()));
                }
            }
            wait_for(|done| stream.startCaptureWithCompletionHandler(Some(&done)))
                .map_err(|err| format!("无法开始录屏：{err}"))?;
            *lock(&shared.stream) = Some(Live { stream: stream.clone(), monitor: target.monitor });
            crate::shot::log_note(&format!("record stream running audio={can_audio} mic={mic}"));
            Ok(Self { stream, config, _output: output, can_mic, mic })
        }
    }

    /// Turn the microphone on or off. `false` when this macOS cannot.
    fn set_mic(&self, on: bool) -> bool {
        if !self.can_mic {
            return !on;
        }
        unsafe {
            self.config.setCaptureMicrophone(on);
            self.stream.updateConfiguration_completionHandler(&self.config, None);
        }
        true
    }

    fn close(self, shared: &Shared) {
        shared.stop.store(true, Ordering::SeqCst);
        lock(&shared.stream).take();
        let stopped = wait_for(|done| unsafe { self.stream.stopCaptureWithCompletionHandler(Some(&done)) });
        if let Err(err) = stopped {
            crate::shot::log_note(&format!("record stream stop: {err}"));
        }
        lock(&shared.latest).take();
    }
}

/// Call `start` with a completion block and wait for it.
pub(crate) fn wait_for(start: impl FnOnce(RcBlock<dyn Fn(*mut NSError)>)) -> Result<(), String> {
    let (tx, rx) = std::sync::mpsc::channel::<Result<(), String>>();
    let done = RcBlock::new(move |error: *mut NSError| {
        let _ = tx.send(match unsafe { error.as_ref() } {
            Some(error) => Err(error.localizedDescription().to_string()),
            None => Ok(()),
        });
    });
    start(done);
    rx.recv_timeout(Duration::from_secs(5)).map_err(|_| "屏幕录制没有响应".to_string())?
}

struct Content(Retained<SCShareableContent>);
unsafe impl Send for Content {}

/// Displays, apps and windows, hidden ones included.
pub(crate) fn shareable_content() -> Result<Retained<SCShareableContent>, String> {
    let (tx, rx) = std::sync::mpsc::channel::<Result<Content, String>>();
    let block = RcBlock::new(move |content: *mut SCShareableContent, error: *mut NSError| {
        let result = match unsafe { Retained::retain(content) } {
            Some(content) => Ok(Content(content)),
            None => Err(match unsafe { error.as_ref() } {
                Some(error) => error.localizedDescription().to_string(),
                None => "无法读取屏幕".into(),
            }),
        };
        let _ = tx.send(result);
    });
    unsafe {
        SCShareableContent::getShareableContentExcludingDesktopWindows_onScreenWindowsOnly_completionHandler(
            false, false, &block,
        );
    }
    match rx.recv_timeout(Duration::from_secs(5)) {
        Ok(Ok(content)) => Ok(content.0),
        Ok(Err(err)) => Err(format!("没有屏幕录制权限或无法读取屏幕：{err}")),
        Err(_) => Err("屏幕录制没有响应".into()),
    }
}

/// The monitor's display without Tip's windows, except 屏幕画板.
pub(crate) fn content_filter(content: &SCShareableContent, monitor: Area, board: Option<u32>) -> Result<Retained<SCContentFilter>, String> {
    unsafe {
        let displays = content.displays();
        let near = |a: f64, b: i32| (a * monitor.scale - b as f64).abs() < 2.0;
        let display: Retained<SCDisplay> = displays
            .iter()
            .find(|display| {
                let frame = display.frame();
                near(frame.origin.x, monitor.x) && near(frame.origin.y, monitor.y)
            })
            .or_else(|| displays.firstObject())
            .ok_or("找不到要录制的显示器")?;
        let pid = std::process::id() as i32;
        let ours = |app: Option<Retained<SCRunningApplication>>| app.is_some_and(|app| app.processID() == pid);
        let windows = content.windows();
        let drawing: Vec<Retained<SCWindow>> = windows
            .iter()
            .filter(|window| Some(window.windowID()) == board && ours(window.owningApplication()))
            .collect();
        let tip = content.applications().iter().find(|app| app.processID() == pid);
        let filter = match tip {
            Some(tip) => SCContentFilter::initWithDisplay_excludingApplications_exceptingWindows(
                SCContentFilter::alloc(),
                &display,
                &NSArray::from_retained_slice(&[tip]),
                &NSArray::from_retained_slice(&drawing),
            ),
            // Not listed as an app: leave out its windows one by one.
            None => {
                let mine: Vec<Retained<SCWindow>> = windows
                    .iter()
                    .filter(|window| Some(window.windowID()) != board && ours(window.owningApplication()))
                    .collect();
                SCContentFilter::initWithDisplay_excludingWindows(
                    SCContentFilter::alloc(),
                    &display,
                    &NSArray::from_retained_slice(&mine),
                )
            }
        };
        Ok(filter)
    }
}

// ------------------------------------------------------------ writer

struct Writer {
    writer: Retained<AVAssetWriter>,
    video: Retained<AVAssetWriterInput>,
    adaptor: Retained<AVAssetWriterInputPixelBufferAdaptor>,
    audio: Retained<AVAssetWriterInput>,
    /// Interleaved 16-bit stereo at `RATE`.
    pcm: CFRetained<CMFormatDescription>,
}

fn number(value: u32) -> Retained<AnyObject> {
    Retained::into_super(Retained::into_super(Retained::into_super(NSNumber::new_u32(value))))
}

fn text(value: &NSString) -> Retained<AnyObject> {
    Retained::into_super(Retained::into_super(value.retain()))
}

fn dictionary(entries: &[(&NSString, Retained<AnyObject>)]) -> Retained<NSDictionary<NSString, AnyObject>> {
    let keys: Vec<&NSString> = entries.iter().map(|(key, _)| *key).collect();
    let values: Vec<&AnyObject> = entries.iter().map(|(_, value)| &**value).collect();
    NSDictionary::from_slices(&keys, &values)
}

fn writer_error(writer: &AVAssetWriter, what: &str) -> String {
    match unsafe { writer.error() } {
        Some(error) => format!("{what}：{}", error.localizedDescription()),
        None => what.to_string(),
    }
}

impl Writer {
    fn new(path: &Path, w: u32, h: u32, fps: u32, bitrate: u32) -> Result<Self, String> {
        unsafe {
            let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
            let file_type = AVFileTypeMPEG4.ok_or("MP4 不可用")?;
            let writer = AVAssetWriter::assetWriterWithURL_fileType_error(&url, file_type)
                .map_err(|err| format!("无法创建视频文件：{}", err.localizedDescription()))?;

            let key = |key: Option<&'static NSString>| key.ok_or("视频编码器不可用");
            let compression = dictionary(&[
                (key(AVVideoAverageBitRateKey)?, number(bitrate)),
                (key(AVVideoExpectedSourceFrameRateKey)?, number(fps)),
                (key(AVVideoMaxKeyFrameIntervalKey)?, number(fps * 2)),
            ]);
            let video_settings = dictionary(&[
                (key(AVVideoCodecKey)?, text(key(AVVideoCodecTypeH264)?)),
                (key(AVVideoWidthKey)?, number(w)),
                (key(AVVideoHeightKey)?, number(h)),
                (key(AVVideoCompressionPropertiesKey)?, Retained::into_super(Retained::into_super(compression))),
            ]);
            let video = AVAssetWriterInput::assetWriterInputWithMediaType_outputSettings(
                AVMediaTypeVideo.ok_or("视频编码器不可用")?,
                Some(&video_settings),
            );
            video.setExpectsMediaDataInRealTime(true);
            if !writer.canAddInput(&video) {
                return Err("视频编码器不接受这个尺寸".into());
            }
            writer.addInput(&video);
            let adaptor =
                AVAssetWriterInputPixelBufferAdaptor::assetWriterInputPixelBufferAdaptorWithAssetWriterInput_sourcePixelBufferAttributes(
                    &video, None,
                );

            // These keys are AVFAudio constants; their values are their names.
            let audio_settings = dictionary(&[
                (&NSString::from_str("AVFormatIDKey"), number(u32::from_be_bytes(*b"aac "))),
                (&NSString::from_str("AVSampleRateKey"), number(RATE)),
                (&NSString::from_str("AVNumberOfChannelsKey"), number(2)),
                (&NSString::from_str("AVEncoderBitRateKey"), number(192_000)),
            ]);
            let audio = AVAssetWriterInput::assetWriterInputWithMediaType_outputSettings(
                AVMediaTypeAudio.ok_or("音频编码器不可用")?,
                Some(&audio_settings),
            );
            audio.setExpectsMediaDataInRealTime(true);
            if !writer.canAddInput(&audio) {
                return Err("音频编码器不可用".into());
            }
            writer.addInput(&audio);

            let asbd = AudioStreamBasicDescription {
                mSampleRate: RATE as f64,
                mFormatID: LPCM,
                // Signed integer, packed.
                mFormatFlags: (1 << 2) | (1 << 3),
                mBytesPerPacket: 4,
                mFramesPerPacket: 1,
                mBytesPerFrame: 4,
                mChannelsPerFrame: 2,
                mBitsPerChannel: 16,
                mReserved: 0,
            };
            let mut pcm: *const CMFormatDescription = std::ptr::null();
            let status = CMAudioFormatDescriptionCreate(
                None,
                NonNull::from(&asbd),
                0,
                std::ptr::null(),
                0,
                std::ptr::null(),
                None,
                NonNull::from(&mut pcm),
            );
            let pcm = NonNull::new(pcm as *mut CMFormatDescription)
                .filter(|_| status == 0)
                .map(|pcm| CFRetained::from_raw(pcm))
                .ok_or("音频格式")?;

            if !writer.startWriting() {
                return Err(writer_error(&writer, "无法开始写入"));
            }
            writer.startSessionAtSourceTime(CMTime::new(0, US as i32));
            Ok(Self { writer, video, adaptor, audio, pcm })
        }
    }

    /// `false` when the encoder is busy and the frame was skipped.
    fn video(&self, picture: &CVPixelBuffer, time_us: i64) -> Result<bool, String> {
        unsafe {
            if !self.video.isReadyForMoreMediaData() {
                return Ok(false);
            }
            if !self.adaptor.appendPixelBuffer_withPresentationTime(picture, CMTime::new(time_us, US as i32)) {
                return Err(writer_error(&self.writer, "写入失败"));
            }
        }
        Ok(true)
    }

    /// Interleaved stereo starting at sample `start`. Sound is not dropped:
    /// this waits a little for the encoder.
    fn audio(&self, pcm: &[i16], start: u64) -> Result<(), String> {
        let frames = pcm.len() / 2;
        if frames == 0 {
            return Ok(());
        }
        let len = pcm.len() * 2;
        unsafe {
            let mut block: *mut CMBlockBuffer = std::ptr::null_mut();
            // kCMBlockBufferAssureMemoryNowFlag
            let status = CMBlockBuffer::create_with_memory_block(
                None,
                std::ptr::null_mut(),
                len,
                None,
                std::ptr::null(),
                0,
                len,
                1,
                NonNull::from(&mut block),
            );
            let block = NonNull::new(block)
                .filter(|_| status == 0)
                .map(|block| CFRetained::from_raw(block))
                .ok_or("音频缓冲")?;
            if CMBlockBuffer::replace_data_bytes(NonNull::from(pcm).cast(), &block, 0, len) != 0 {
                return Err("音频缓冲".into());
            }
            let mut sample: *mut CMSampleBuffer = std::ptr::null_mut();
            let status = CMAudioSampleBufferCreateReadyWithPacketDescriptions(
                None,
                &block,
                &self.pcm,
                frames as _,
                CMTime::new(start as i64, RATE as i32),
                std::ptr::null(),
                NonNull::from(&mut sample),
            );
            let sample = NonNull::new(sample)
                .filter(|_| status == 0)
                .map(|sample| CFRetained::from_raw(sample))
                .ok_or("音频缓冲")?;
            for _ in 0..50 {
                if self.audio.isReadyForMoreMediaData() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            if !self.audio.appendSampleBuffer(&sample) {
                return Err(writer_error(&self.writer, "写入失败"));
            }
        }
        Ok(())
    }

    fn finish(self, end_us: i64) -> Result<(), String> {
        unsafe {
            self.video.markAsFinished();
            self.audio.markAsFinished();
            self.writer.endSessionAtSourceTime(CMTime::new(end_us, US as i32));
            let (tx, rx) = std::sync::mpsc::channel::<()>();
            let done = RcBlock::new(move || {
                let _ = tx.send(());
            });
            self.writer.finishWritingWithCompletionHandler(&done);
            if rx.recv_timeout(Duration::from_secs(30)).is_err() {
                return Err("视频文件迟迟没有写完".into());
            }
            if self.writer.status() != AVAssetWriterStatus::Completed {
                return Err(writer_error(&self.writer, "无法完成视频文件"));
            }
        }
        Ok(())
    }

    fn cancel(self) {
        unsafe { self.writer.cancelWriting() };
    }
}

// ------------------------------------------------------------ frame

/// Click-through border just outside the recorded region (red for 录屏), with the
/// countdown in the middle. Left out of the recording with the other Tip
/// windows. Main thread only, except [`show_count`].
pub(crate) mod frame {
    use cocoa::base::{NO, YES, id, nil};
    use cocoa::foundation::{NSPoint, NSRect, NSSize, NSString};
    use core_foundation::base::TCFType;
    use core_graphics::color::CGColor;
    use core_graphics::display::CGDisplay;
    use objc::{class, msg_send, sel, sel_impl};
    use tauri::{AppHandle, Runtime};

    use crate::board::Area;

    /// canJoinAllSpaces | stationary | ignoresCycle | fullScreenAuxiliary.
    pub const ALL_SPACES: usize = 1 | 16 | 64 | 256;
    /// Border width in points.
    const BORDER: f64 = 2.0;

    /// The window and the countdown's two layers.
    #[derive(Clone, Copy, Default)]
    pub struct Frame {
        window: usize,
        disc: usize,
        digit: usize,
    }

    fn ns_str(text: &str) -> id {
        unsafe { NSString::alloc(nil).init_str(text) }
    }

    /// `rgb` is the border colour, `0xRRGGBB`.
    pub fn create(monitor: Area, x: i32, y: i32, w: i32, h: i32, rgb: u32) -> Frame {
        let s = monitor.scale;
        let pt = |v: i32| v as f64 / s;
        // Kept on the monitor: a full-screen region has no room outside.
        let left = (pt(x) - BORDER).max(pt(monitor.x));
        let top = (pt(y) - BORDER).max(pt(monitor.y));
        let right = (pt(x + w) + BORDER).min(pt(monitor.x + monitor.width as i32));
        let bottom = (pt(y + h) + BORDER).min(pt(monitor.y + monitor.height as i32));
        let (width, height) = (right - left, bottom - top);
        // AppKit counts up from the bottom of the main display.
        let main_h = CGDisplay::main().bounds().size.height;
        let rect = NSRect::new(NSPoint::new(left, main_h - bottom), NSSize::new(width, height));
        unsafe {
            let window: id = msg_send![class!(NSWindow), alloc];
            let window: id = msg_send![window, initWithContentRect: rect styleMask: 0usize backing: 2usize defer: NO];
            if window == nil {
                return Frame::default();
            }
            let _: () = msg_send![window, setReleasedWhenClosed: NO];
            let _: () = msg_send![window, setOpaque: NO];
            let clear: id = msg_send![class!(NSColor), clearColor];
            let _: () = msg_send![window, setBackgroundColor: clear];
            let _: () = msg_send![window, setHasShadow: NO];
            let _: () = msg_send![window, setIgnoresMouseEvents: YES];
            let _: () = msg_send![window, setLevel: super::LEVEL];
            let _: () = msg_send![window, setCollectionBehavior: ALL_SPACES];
            let view: id = msg_send![window, contentView];
            let _: () = msg_send![view, setWantsLayer: YES];
            let layer: id = msg_send![view, layer];
            let channel = |shift: u32| f64::from((rgb >> shift) & 0xff) / 255.0;
            let color = CGColor::rgb(channel(16), channel(8), channel(0), 1.0);
            let _: () = msg_send![layer, setBorderWidth: BORDER];
            let _: () = msg_send![layer, setBorderColor: color.as_concrete_TypeRef()];

            let d = (150.0f64).min(width.min(height) - 8.0).max(40.0);
            let p = crate::palette::current();
            let tone = |(red, green, blue): crate::palette::Rgb| {
                CGColor::rgb(f64::from(red) / 255.0, f64::from(green) / 255.0, f64::from(blue) / 255.0, 1.0)
            };
            let disc: id = msg_send![class!(CALayer), layer];
            let disc_rect = NSRect::new(NSPoint::new((width - d) / 2.0, (height - d) / 2.0), NSSize::new(d, d));
            let _: () = msg_send![disc, setFrame: disc_rect];
            let _: () = msg_send![disc, setCornerRadius: d / 2.0];
            let base = tone(p.base);
            let _: () = msg_send![disc, setBackgroundColor: base.as_concrete_TypeRef()];
            let edge = tone(p.edge);
            let _: () = msg_send![disc, setBorderWidth: 1.0f64];
            let _: () = msg_send![disc, setBorderColor: edge.as_concrete_TypeRef()];
            let _: () = msg_send![disc, setHidden: YES];
            let digit: id = msg_send![class!(CATextLayer), layer];
            let size = d * 0.6;
            let line = size * 1.2;
            let digit_rect = NSRect::new(NSPoint::new(0.0, (d - line) / 2.0), NSSize::new(d, line));
            let _: () = msg_send![digit, setFrame: digit_rect];
            let font: id = msg_send![class!(NSFont), boldSystemFontOfSize: size];
            let _: () = msg_send![digit, setFont: font];
            let _: () = msg_send![digit, setFontSize: size];
            let ink = tone(p.ink);
            let _: () = msg_send![digit, setForegroundColor: ink.as_concrete_TypeRef()];
            let center = ns_str("center");
            let _: () = msg_send![digit, setAlignmentMode: center];
            let _: () = msg_send![center, release];
            let _: () = msg_send![digit, setContentsScale: s];
            let _: () = msg_send![disc, addSublayer: digit];
            let _: () = msg_send![layer, addSublayer: disc];
            let _: () = msg_send![window, orderFrontRegardless];
            Frame { window: window as usize, disc: disc as usize, digit: digit as usize }
        }
    }

    /// Show `value` in the middle; 0 hides it. Safe from any thread.
    pub fn show_count<R: Runtime>(app: &AppHandle<R>, frame: Frame, value: u32) {
        if frame.window == 0 {
            return;
        }
        let _ = app.run_on_main_thread(move || unsafe {
            let disc = frame.disc as id;
            let digit = frame.digit as id;
            let _: () = msg_send![class!(CATransaction), begin];
            let _: () = msg_send![class!(CATransaction), setDisableActions: YES];
            if value == 0 {
                let _: () = msg_send![disc, setHidden: YES];
            } else {
                let text = ns_str(&value.to_string());
                let _: () = msg_send![digit, setString: text];
                let _: () = msg_send![text, release];
                let _: () = msg_send![disc, setHidden: NO];
            }
            let _: () = msg_send![class!(CATransaction), commit];
        });
    }

    pub fn destroy(frame: Frame) {
        if frame.window == 0 {
            return;
        }
        unsafe {
            let window = frame.window as id;
            let _: () = msg_send![window, orderOut: nil];
            let _: () = msg_send![window, close];
            let _: () = msg_send![window, release];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_names_the_folder_and_the_file() {
        assert_eq!(short(Path::new("/Users/me/Movies/Tip/rec.mp4")), "Tip/rec.mp4");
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
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Records two seconds of the main display through the whole pipeline:
    /// `cargo test --lib recorder::tests::pipeline_smoke -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn pipeline_smoke() {
        let path = std::env::temp_dir().join("tip-rec-smoke.mp4");
        let _ = std::fs::remove_file(&path);
        let display = CGDisplay::main();
        let bounds = display.bounds();
        let scale = display.pixels_wide() as f64 / bounds.size.width;
        let monitor = Area {
            x: 0,
            y: 0,
            width: display.pixels_wide() as u32,
            height: display.pixels_high() as u32,
            scale,
            work_bottom: display.pixels_high() as i32,
        };
        let (w, h) = (800, 600);
        let (out_w, out_h) = output_size(w, h, Some(1080));
        let target = Target { monitor, x: 100, y: 100, w, h, out_w, out_h, fps: 30, bitrate: 4_000_000 };
        let shared = Arc::new(Shared::default());
        shared.system.store(true, Ordering::SeqCst);
        let writer = Writer::new(&path, out_w, out_h, 30, 4_000_000).unwrap();
        let stream = Stream::open(&shared, target, None).unwrap();
        let stopper = shared.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(2));
            stopper.stop.store(true, Ordering::SeqCst);
        });
        let end = {
            // `run` needs an app only for toasts about the microphone.
            let mut frames = 0;
            let started = Instant::now();
            let mut last = -1i64;
            while !shared.stop.load(Ordering::SeqCst) {
                let picture = lock(&shared.latest).as_ref().map(|picture| picture.0.clone());
                if let Some(picture) = picture {
                    let time = (started.elapsed().as_micros() as i64).max(last + 1);
                    if writer.video(&picture, time).unwrap() {
                        last = time;
                        frames += 1;
                    }
                }
                std::thread::sleep(Duration::from_millis(33));
            }
            eprintln!("frames {frames} system audio queued {}", lock(&shared.sys_audio).queue.len());
            assert!(frames > 0, "no frames from ScreenCaptureKit");
            started.elapsed().as_micros() as i64
        };
        let pcm: Vec<i16> = lock(&shared.sys_audio)
            .queue
            .iter()
            .flat_map(|[l, r]| [(l.clamp(-1.0, 1.0) * 32767.0) as i16, (r.clamp(-1.0, 1.0) * 32767.0) as i16])
            .collect();
        writer.audio(&pcm, 0).unwrap();
        stream.close(&shared);
        writer.finish(end).unwrap();
        let size = std::fs::metadata(&path).unwrap().len();
        eprintln!("wrote {} bytes to {}", size, path.display());
        assert!(size > 1000);
    }

    use core_graphics::display::CGDisplay;
}
