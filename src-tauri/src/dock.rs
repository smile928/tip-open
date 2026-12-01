//! Windows tray icon for MyDockFinder.
//!
//! MyDockFinder hides the taskbar and draws notification icons in its own
//! menu bar. While it is running, Tip swaps in a heavier monochrome crop-mark
//! glyph, pixel-fit for the Windows tray. The macOS menu-bar template is a
//! separate, thinner bitmap. The notification entry is not recreated, so a
//! right-click in that bar still opens the glass menu.
//!
//! Detection and wallpaper sampling stay on a background thread. They never
//! touch the DXGI capture path.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Glyph {
    Color,
    White,
    Black,
}

impl Glyph {
    fn as_str(self) -> &'static str {
        match self {
            Self::Color => "color",
            Self::White => "white",
            Self::Black => "black",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DockIni {
    pub darkmode: Option<u32>,
    pub autocolor: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WallpaperStyle {
    Fill,
    Fit,
    Stretch,
    Center,
    Tile,
    Span,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MonitorRect {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ImageSize {
    pub w: u32,
    pub h: u32,
}

#[derive(Debug, Clone)]
struct Probe {
    style: String,
    running: bool,
    path: String,
    darkmode: Option<u32>,
    autocolor: Option<u32>,
    system_uses_light_theme: Option<u32>,
    luminance: Option<f32>,
    tray_px: u32,
    previous: Option<Glyph>,
}

#[derive(Debug, Clone)]
struct Decision {
    style: String,
    running: bool,
    path: String,
    darkmode: Option<u32>,
    autocolor: Option<u32>,
    lum: Option<f32>,
    used_lum: bool,
    glyph: Glyph,
    size: u32,
    /// The pelican's pouch is red: a newer version is waiting. Coloured tile only.
    mouth: bool,
}

impl Decision {
    #[cfg_attr(not(windows), allow(dead_code))]
    fn icon_key(&self) -> (Glyph, u32, bool) {
        if self.glyph == Glyph::Color {
            (Glyph::Color, 0, self.mouth)
        } else {
            (self.glyph, self.size, self.mouth)
        }
    }

    #[cfg_attr(not(windows), allow(dead_code))]
    fn log_key(&self) -> (&str, bool, &str, Option<u32>, Option<u32>, Glyph, u32, bool) {
        (
            self.style.as_str(),
            self.running,
            self.path.as_str(),
            self.darkmode,
            self.autocolor,
            self.glyph,
            self.icon_key().1,
            self.mouth,
        )
    }

    fn log_line(&self) -> String {
        let mut parts = vec![
            format!("mydock style={}", self.style),
            format!("running={}", u8::from(self.running)),
            format!("glyph={}", self.glyph.as_str()),
        ];
        if self.mouth {
            parts.push("update=1".to_string());
        }
        if self.glyph != Glyph::Color {
            parts.push(format!("size={}", self.size));
        }
        if !self.path.is_empty() {
            parts.push(format!("path=\"{}\"", self.path.replace('"', "'")));
        }
        if let Some(value) = self.darkmode {
            parts.push(format!("darkmode={value}"));
        }
        if self.running {
            match self.autocolor {
                Some(value) => parts.push(format!("autocolor={value}")),
                None => parts.push("autocolor=?".to_string()),
            }
        }
        if self.used_lum {
            if let Some(lum) = self.lum {
                parts.push(format!("lum={lum:.2}"));
            }
        }
        parts.join(" ")
    }
}

pub(crate) fn is_dock_process(name: &str) -> bool {
    let file = name.rsplit(['\\', '/']).next().unwrap_or(name);
    matches!(
        file.to_ascii_lowercase().as_str(),
        "mydock.exe" | "dock_64.exe" | "dockmod.exe" | "dockmod64.exe"
    )
}

pub(crate) fn parse_dock_ini(text: &str) -> DockIni {
    let mut section = String::new();
    let mut darkmode = None;
    let mut autocolor = None;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
            continue;
        }
        if let Some(rest) = line.strip_prefix('[') {
            if let Some(end) = rest.find(']') {
                section = rest[..end].trim().to_ascii_lowercase();
            }
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim().to_ascii_lowercase();
        let Ok(parsed) = value.trim().parse::<u32>() else {
            continue;
        };
        if section == "normal" && key == "darkmode" {
            darkmode = Some(parsed);
        } else if section == "finder" && key == "autocolor" {
            autocolor = Some(parsed);
        }
    }
    DockIni {
        darkmode,
        autocolor,
    }
}

pub(crate) fn looks_like_dock_ini(text: &str) -> bool {
    text.lines().any(|line| {
        let line = line.trim().to_ascii_lowercase();
        line.starts_with("[normal]") || line.starts_with("[finder]")
    })
}

pub(crate) fn decode_ini_bytes(bytes: &[u8]) -> String {
    if bytes.starts_with(&[0xFF, 0xFE]) {
        return utf16_units(&bytes[2..], false);
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        return utf16_units(&bytes[2..], true);
    }
    let nul_odd = bytes
        .iter()
        .skip(1)
        .step_by(2)
        .filter(|byte| **byte == 0)
        .count();
    if bytes.len() >= 8 && nul_odd * 4 > bytes.len() {
        return utf16_units(bytes, false);
    }
    String::from_utf8_lossy(bytes).into_owned()
}

fn utf16_units(bytes: &[u8], big_endian: bool) -> String {
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|pair| {
            if big_endian {
                u16::from_be_bytes([pair[0], pair[1]])
            } else {
                u16::from_le_bytes([pair[0], pair[1]])
            }
        })
        .collect();
    String::from_utf16_lossy(&units)
}

/// `config.ini` beside the executable, then one and two directories up.
pub(crate) fn config_candidates(exe: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut dir = exe.parent();
    for _ in 0..3 {
        let Some(current) = dir else {
            break;
        };
        found.push(current.join("config.ini"));
        dir = current.parent();
    }
    found
}

pub(crate) fn parse_wallpaper_style(wallpaper_style: &str, tile: &str) -> WallpaperStyle {
    if tile.trim() == "1" {
        return WallpaperStyle::Tile;
    }
    match wallpaper_style.trim() {
        "6" => WallpaperStyle::Fit,
        "2" => WallpaperStyle::Stretch,
        "0" => WallpaperStyle::Center,
        "22" => WallpaperStyle::Span,
        _ => WallpaperStyle::Fill,
    }
}

pub(crate) fn parse_rgb(text: &str) -> Option<[u8; 3]> {
    let mut parts = text.split_whitespace();
    let r = parts.next()?.parse().ok()?;
    let g = parts.next()?.parse().ok()?;
    let b = parts.next()?.parse().ok()?;
    Some([r, g, b])
}

/// Top-right strip of the primary monitor, where a menu-bar tray sits.
pub(crate) fn tray_sample_rect(monitor: MonitorRect) -> (i32, i32, u32, u32) {
    let width = monitor.w.min(240);
    let height = monitor.h.min(30);
    let x = monitor.x + monitor.w as i32 - width as i32;
    (x, monitor.y, width, height)
}

pub(crate) fn wallpaper_pixel(
    style: WallpaperStyle,
    image: ImageSize,
    monitor: MonitorRect,
    virtual_screen: MonitorRect,
    sx: i32,
    sy: i32,
) -> Option<(u32, u32)> {
    if image.w == 0 || image.h == 0 {
        return None;
    }
    match style {
        WallpaperStyle::Fill => cover_pixel(image, monitor, sx, sy, true),
        WallpaperStyle::Fit => cover_pixel(image, monitor, sx, sy, false),
        WallpaperStyle::Stretch => stretch_pixel(image, monitor, sx, sy),
        WallpaperStyle::Center => center_pixel(image, monitor, sx, sy),
        WallpaperStyle::Tile => {
            let origin = if virtual_screen.w == 0 || virtual_screen.h == 0 {
                monitor
            } else {
                virtual_screen
            };
            let ix = (sx - origin.x).rem_euclid(image.w as i32);
            let iy = (sy - origin.y).rem_euclid(image.h as i32);
            Some((ix as u32, iy as u32))
        }
        WallpaperStyle::Span => {
            let canvas = if virtual_screen.w == 0 || virtual_screen.h == 0 {
                monitor
            } else {
                virtual_screen
            };
            cover_pixel(image, canvas, sx, sy, true)
        }
    }
}

fn cover_pixel(
    image: ImageSize,
    monitor: MonitorRect,
    sx: i32,
    sy: i32,
    fill: bool,
) -> Option<(u32, u32)> {
    if monitor.w == 0 || monitor.h == 0 {
        return None;
    }
    let scale_x = monitor.w as f64 / image.w as f64;
    let scale_y = monitor.h as f64 / image.h as f64;
    let scale = if fill {
        scale_x.max(scale_y)
    } else {
        scale_x.min(scale_y)
    };
    if scale <= 0.0 {
        return None;
    }
    let drawn_w = image.w as f64 * scale;
    let drawn_h = image.h as f64 * scale;
    let origin_x = monitor.x as f64 + (monitor.w as f64 - drawn_w) / 2.0;
    let origin_y = monitor.y as f64 + (monitor.h as f64 - drawn_h) / 2.0;
    let ix = ((sx as f64 - origin_x) / scale).floor() as i64;
    let iy = ((sy as f64 - origin_y) / scale).floor() as i64;
    in_image(ix, iy, image)
}

fn stretch_pixel(image: ImageSize, monitor: MonitorRect, sx: i32, sy: i32) -> Option<(u32, u32)> {
    if monitor.w == 0 || monitor.h == 0 {
        return None;
    }
    let ix = ((sx - monitor.x) as f64 * image.w as f64 / monitor.w as f64).floor() as i64;
    let iy = ((sy - monitor.y) as f64 * image.h as f64 / monitor.h as f64).floor() as i64;
    in_image(ix, iy, image)
}

fn center_pixel(image: ImageSize, monitor: MonitorRect, sx: i32, sy: i32) -> Option<(u32, u32)> {
    let origin_x = monitor.x + (monitor.w as i32 - image.w as i32) / 2;
    let origin_y = monitor.y + (monitor.h as i32 - image.h as i32) / 2;
    in_image((sx - origin_x) as i64, (sy - origin_y) as i64, image)
}

fn in_image(ix: i64, iy: i64, image: ImageSize) -> Option<(u32, u32)> {
    if ix < 0 || iy < 0 || ix >= image.w as i64 || iy >= image.h as i64 {
        None
    } else {
        Some((ix as u32, iy as u32))
    }
}

pub(crate) fn average_luminance(pixels: &[[u8; 3]]) -> Option<f32> {
    if pixels.is_empty() {
        return None;
    }
    let mut sum = 0.0f64;
    for pixel in pixels {
        sum += 0.2126 * pixel[0] as f64 + 0.7152 * pixel[1] as f64 + 0.0722 * pixel[2] as f64;
    }
    let value = sum / pixels.len() as f64 / 255.0;
    value.is_finite().then_some(value as f32)
}

pub(crate) fn region_luminance(
    image: Option<(&[u8], u32, u32)>,
    style: WallpaperStyle,
    monitor: MonitorRect,
    virtual_screen: MonitorRect,
    bg: [u8; 3],
) -> Option<f32> {
    let (x, y, width, height) = tray_sample_rect(monitor);
    if width == 0 || height == 0 {
        return None;
    }
    let mut pixels = Vec::with_capacity((width * height) as usize);
    for py in y..y + height as i32 {
        for px in x..x + width as i32 {
            let rgb = match image {
                Some((bytes, image_w, image_h)) => {
                    match wallpaper_pixel(
                        style,
                        ImageSize {
                            w: image_w,
                            h: image_h,
                        },
                        monitor,
                        virtual_screen,
                        px,
                        py,
                    ) {
                        Some((ix, iy)) => rgb_at(bytes, image_w, ix, iy).unwrap_or(bg),
                        None => bg,
                    }
                }
                None => bg,
            };
            pixels.push(rgb);
        }
    }
    average_luminance(&pixels)
}

fn rgb_at(bytes: &[u8], width: u32, x: u32, y: u32) -> Option<[u8; 3]> {
    let index = (y as usize * width as usize + x as usize) * 3;
    let pixel = bytes.get(index..index + 3)?;
    Some([pixel[0], pixel[1], pixel[2]])
}

/// Nearest of the pre-rasterized tray sizes. Ties keep the smaller bitmap.
pub(crate) fn snap_tray_px(raw: u32) -> u32 {
    const SIZES: [u32; 6] = [16, 20, 24, 32, 40, 48];
    SIZES
        .into_iter()
        .min_by_key(|size| (size.abs_diff(raw), *size))
        .unwrap_or(32)
}

pub(crate) fn tray_px_from_dpi(dpi: u32) -> u32 {
    let dpi = dpi.clamp(96, 480);
    let raw = ((16 * dpi) as f32 / 96.0).round() as u32;
    snap_tray_px(raw)
}

fn needs_wallpaper_sample(
    style: &str,
    running: bool,
    darkmode: Option<u32>,
    autocolor: Option<u32>,
) -> bool {
    style == "auto"
        && running
        && darkmode != Some(1)
        && (autocolor == Some(1) || autocolor.is_none())
}

fn glyph_from_luminance(lum: f32, previous: Option<Glyph>) -> Glyph {
    let white = match previous {
        Some(Glyph::White) => lum <= 0.58,
        Some(Glyph::Black) => lum < 0.42,
        _ => lum < 0.50,
    };
    if white { Glyph::White } else { Glyph::Black }
}

fn choose(
    style: &str,
    running: bool,
    darkmode: Option<u32>,
    autocolor: Option<u32>,
    theme: Option<u32>,
    lum: Option<f32>,
    previous: Option<Glyph>,
) -> Glyph {
    match style {
        "color" => return Glyph::Color,
        "white" => return Glyph::White,
        "black" => return Glyph::Black,
        _ => {}
    }
    if !running {
        return Glyph::Color;
    }
    if darkmode == Some(1) {
        return Glyph::White;
    }
    if needs_wallpaper_sample(style, running, darkmode, autocolor) {
        if let Some(lum) = lum {
            return glyph_from_luminance(lum, previous);
        }
    }
    // SystemUsesLightTheme 0 is dark chrome (white glyph). A missing value
    // uses that same glyph; the menu bar over a dark wallpaper needs it.
    match theme {
        Some(1) => Glyph::Black,
        _ => Glyph::White,
    }
}

fn decide(probe: &Probe) -> Decision {
    let glyph = choose(
        &probe.style,
        probe.running,
        probe.darkmode,
        probe.autocolor,
        probe.system_uses_light_theme,
        probe.luminance,
        probe.previous,
    );
    let used_lum =
        needs_wallpaper_sample(&probe.style, probe.running, probe.darkmode, probe.autocolor)
            && probe.luminance.is_some();
    Decision {
        style: probe.style.clone(),
        running: probe.running,
        path: probe.path.clone(),
        darkmode: probe.darkmode,
        autocolor: probe.autocolor,
        lum: if used_lum { probe.luminance } else { None },
        used_lum,
        glyph,
        size: if glyph == Glyph::Color {
            32
        } else {
            snap_tray_px(probe.tray_px)
        },
        mouth: false,
    }
}

#[cfg(not(windows))]
pub fn nudge() {}

#[cfg(windows)]
pub use win::{initial_image, nudge, running, shutdown, start};

#[cfg(windows)]
mod win {
    use std::path::PathBuf;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
    use std::thread::JoinHandle;
    use std::time::UNIX_EPOCH;

    use tauri::AppHandle;
    use windows_sys::Win32::Foundation::{
        CloseHandle, HANDLE, HWND, INVALID_HANDLE_VALUE, LPARAM, LRESULT, POINT, WPARAM,
    };
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint,
    };
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::System::Registry::{
        HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegGetValueW,
    };
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    };
    use windows_sys::Win32::UI::HiDpi::{
        GetDpiForMonitor, GetSystemMetricsForDpi, MDT_EFFECTIVE_DPI,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
        GetSystemMetrics, MSG, PostMessageW, PostQuitMessage, RegisterClassW, SM_CXSCREEN,
        SM_CXSMICON, SM_CXVIRTUALSCREEN, SM_CYSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
        SM_YVIRTUALSCREEN, SPI_GETDESKWALLPAPER, SetTimer, SystemParametersInfoW, TranslateMessage,
        WM_APP, WM_CLOSE, WM_DESTROY, WM_DISPLAYCHANGE, WM_SETTINGCHANGE, WM_TIMER, WNDCLASSW,
        WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
    };

    use super::{
        Decision, DockIni, Glyph, MonitorRect, Probe, WallpaperStyle, config_candidates,
        decode_ini_bytes, looks_like_dock_ini, needs_wallpaper_sample, parse_dock_ini, parse_rgb,
        parse_wallpaper_style, region_luminance, snap_tray_px, tray_px_from_dpi,
    };

    const CLASS_NAME: &[u16] = &[
        b'T' as u16,
        b'i' as u16,
        b'p' as u16,
        b'D' as u16,
        b'o' as u16,
        b'c' as u16,
        b'k' as u16,
        b'W' as u16,
        b'a' as u16,
        b't' as u16,
        b'c' as u16,
        b'h' as u16,
        b'e' as u16,
        b'r' as u16,
        0,
    ];
    const TIMER_PROCESS: usize = 1;
    const TIMER_COLOR: usize = 2;
    const WM_DOCK_NUDGE: u32 = WM_APP + 24;

    struct HandleGuard(HANDLE);

    impl Drop for HandleGuard {
        fn drop(&mut self) {
            if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
                unsafe { CloseHandle(self.0) };
            }
        }
    }

    struct DockHit {
        path: String,
        darkmode: Option<u32>,
        autocolor: Option<u32>,
    }

    struct WallCache {
        key: String,
        width: u32,
        height: u32,
        rgb: Vec<u8>,
    }

    static STOP: AtomicBool = AtomicBool::new(false);
    static STARTED: AtomicBool = AtomicBool::new(false);
    static HWND_SLOT: AtomicIsize = AtomicIsize::new(0);
    static APP: std::sync::OnceLock<AppHandle> = std::sync::OnceLock::new();
    static STATE: Mutex<Option<Decision>> = Mutex::new(None);
    static THREAD: Mutex<Option<JoinHandle<()>>> = Mutex::new(None);
    static WALL: Mutex<Option<WallCache>> = Mutex::new(None);
    static LAST_NOTE: Mutex<String> = Mutex::new(String::new());

    fn state() -> std::sync::MutexGuard<'static, Option<Decision>> {
        STATE.lock().unwrap_or_else(|err| err.into_inner())
    }

    /// Whether MyDockFinder was running at the last probe.
    pub fn running() -> bool {
        state().as_ref().is_some_and(|decision| decision.running)
    }

    pub fn nudge() {
        let hwnd = HWND_SLOT.load(Ordering::Acquire);
        if hwnd != 0 {
            unsafe { PostMessageW(hwnd as HWND, WM_DOCK_NUDGE, 0, 0) };
        }
    }

    pub fn initial_image(app: &AppHandle) -> Result<tauri::image::Image<'static>, String> {
        let decision = gather(app, true);
        *state() = Some(decision.clone());
        crate::shot::log_note(&decision.log_line());
        let (rgba, width, height) = rgba_of(&decision)?;
        Ok(tauri::image::Image::new_owned(rgba, width, height))
    }

    pub fn start(app: &AppHandle) {
        if STARTED.swap(true, Ordering::AcqRel) {
            return;
        }
        if APP.set(app.clone()).is_err() {
            return;
        }
        match std::thread::Builder::new()
            .name("tip-dock".into())
            .spawn(watch)
        {
            Ok(handle) => *THREAD.lock().unwrap_or_else(|err| err.into_inner()) = Some(handle),
            Err(err) => crate::shot::log_note(&format!("mydock watcher failed: {err}")),
        }
    }

    pub fn shutdown() {
        STOP.store(true, Ordering::SeqCst);
        let hwnd = HWND_SLOT.swap(0, Ordering::SeqCst);
        if hwnd != 0 {
            unsafe { PostMessageW(hwnd as HWND, WM_CLOSE, 0, 0) };
        }
        if let Some(handle) = THREAD.lock().unwrap_or_else(|err| err.into_inner()).take() {
            let _ = handle.join();
        }
    }

    fn watch() {
        if STOP.load(Ordering::SeqCst) {
            return;
        }
        let hwnd = create_window();
        if hwnd.is_null() {
            crate::shot::log_note("mydock watcher window failed");
            return;
        }
        HWND_SLOT.store(hwnd as isize, Ordering::SeqCst);
        if STOP.load(Ordering::SeqCst) {
            unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
        }
        unsafe {
            SetTimer(hwnd, TIMER_PROCESS, 10_000, None);
            SetTimer(hwnd, TIMER_COLOR, 30_000, None);
        }
        let mut message: MSG = unsafe { std::mem::zeroed() };
        loop {
            let status = unsafe { GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) };
            if status == 0 || status == -1 {
                break;
            }
            unsafe {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        HWND_SLOT.store(0, Ordering::SeqCst);
    }

    fn create_window() -> HWND {
        unsafe {
            let module = GetModuleHandleW(std::ptr::null());
            if module.is_null() {
                return std::ptr::null_mut();
            }
            let mut class: WNDCLASSW = std::mem::zeroed();
            class.lpfnWndProc = Some(wndproc);
            class.hInstance = module;
            class.lpszClassName = CLASS_NAME.as_ptr();
            RegisterClassW(&class);
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                CLASS_NAME.as_ptr(),
                CLASS_NAME.as_ptr(),
                WS_POPUP,
                0,
                0,
                0,
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                module,
                std::ptr::null(),
            )
        }
    }

    unsafe extern "system" fn wndproc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        unsafe {
            match msg {
                WM_CLOSE => {
                    DestroyWindow(hwnd);
                    0
                }
                WM_DESTROY => {
                    PostQuitMessage(0);
                    0
                }
                WM_TIMER => {
                    let force_sample = wparam == TIMER_COLOR;
                    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        refresh(force_sample)
                    }));
                    0
                }
                WM_SETTINGCHANGE | WM_DISPLAYCHANGE | WM_DOCK_NUDGE => {
                    let _ =
                        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| refresh(true)));
                    0
                }
                _ => DefWindowProcW(hwnd, msg, wparam, lparam),
            }
        }
    }

    fn refresh(force_sample: bool) {
        if STOP.load(Ordering::Acquire) {
            return;
        }
        let Some(app) = APP.get() else {
            return;
        };
        publish(gather(app, force_sample));
    }

    fn publish(decision: Decision) {
        let mut slot = state();
        let previous = slot.clone();
        let log_changed = previous.as_ref().map(Decision::log_key) != Some(decision.log_key());
        let icon_changed = previous.as_ref().map(Decision::icon_key) != Some(decision.icon_key());
        if icon_changed {
            if let Err(err) = push_icon(&decision) {
                drop(slot);
                note_once(&err);
                return;
            }
            *LAST_NOTE.lock().unwrap_or_else(|err| err.into_inner()) = String::new();
        }
        let line = decision.log_line();
        *slot = Some(decision);
        drop(slot);
        if log_changed {
            crate::shot::log_note(&line);
        }
    }

    fn note_once(message: &str) {
        let mut last = LAST_NOTE.lock().unwrap_or_else(|err| err.into_inner());
        if *last == message {
            return;
        }
        *last = message.to_string();
        crate::shot::log_note(message);
    }

    fn push_icon(decision: &Decision) -> Result<(), String> {
        if STOP.load(Ordering::Acquire) {
            return Err("mydock icon update skipped during shutdown".into());
        }
        let (rgba, width, height) = rgba_of(decision)?;
        let icon = tray_icon::Icon::from_rgba(rgba, width, height)
            .map_err(|err| format!("mydock icon: {err}"))?;
        if tray_icon::replace_tray_icon(icon) {
            Ok(())
        } else {
            Err("mydock icon update missed the tray".into())
        }
    }

    fn rgba_of(decision: &Decision) -> Result<(Vec<u8>, u32, u32), String> {
        if decision.glyph == Glyph::Color {
            crate::tray::colored_rgba(decision.mouth)
        } else {
            crate::tray::glyph_rgba_filled(decision.size, decision.glyph == Glyph::Black)
        }
    }

    fn gather(app: &AppHandle, force_sample: bool) -> Decision {
        let previous = state().clone();
        let fallback = previous
            .as_ref()
            .map(|item| item.style.as_str())
            .unwrap_or("auto");
        let style = read_style(app, fallback);
        let dock = find_dock();
        let running = dock.is_some();
        let path = dock
            .as_ref()
            .map(|hit| hit.path.clone())
            .unwrap_or_default();
        let darkmode = dock.as_ref().and_then(|hit| hit.darkmode);
        let autocolor = dock.as_ref().and_then(|hit| hit.autocolor);
        let sample = needs_wallpaper_sample(&style, running, darkmode, autocolor);
        let luminance = if sample {
            let cached = previous.as_ref().and_then(|item| item.lum);
            if force_sample || cached.is_none() {
                sample_luminance()
            } else {
                cached
            }
        } else {
            clear_wallpaper_cache();
            None
        };
        let theme = if style == "auto" && running && darkmode != Some(1) {
            read_system_light()
        } else {
            None
        };
        let previous_glyph = previous.and_then(|item| match item.glyph {
            Glyph::White => Some(Glyph::White),
            Glyph::Black => Some(Glyph::Black),
            Glyph::Color => None,
        });
        let tray_px = if matches!(style.as_str(), "white" | "black") || (style == "auto" && running)
        {
            tray_px_now()
        } else {
            32
        };
        let mut decision = super::decide(&Probe {
            style,
            running,
            path,
            darkmode,
            autocolor,
            system_uses_light_theme: theme,
            luminance,
            tray_px,
            previous: previous_glyph,
        });
        // MyDockFinder tints the top bar's tray icons to one colour, so the red
        // pouch is only drawn on the coloured tray tile.
        decision.mouth = decision.glyph == Glyph::Color && crate::update::available();
        decision
    }

    fn read_style(app: &AppHandle, fallback: &str) -> String {
        let Ok(path) = crate::config::config_path(app) else {
            return fallback.to_string();
        };
        match crate::config::load_from(&path) {
            Ok(config) => config.tray_icon_style,
            Err(_) => fallback.to_string(),
        }
    }

    fn find_dock() -> Option<DockHit> {
        let mut best: Option<(u8, DockHit)> = None;
        for (name, pid) in dock_processes() {
            let path = process_image_path(pid).unwrap_or(name);
            let ini = read_dock_ini(std::path::Path::new(&path));
            let rank = match &ini {
                Some(item) if item.darkmode.is_some() || item.autocolor.is_some() => 0,
                Some(_) => 1,
                None if path.contains('\\') || path.contains('/') => 2,
                None => 3,
            };
            let hit = DockHit {
                path,
                darkmode: ini.as_ref().and_then(|item| item.darkmode),
                autocolor: ini.as_ref().and_then(|item| item.autocolor),
            };
            if best.as_ref().is_none_or(|(best_rank, _)| rank < *best_rank) {
                best = Some((rank, hit));
            }
        }
        best.map(|(_, hit)| hit)
    }

    fn dock_processes() -> Vec<(String, u32)> {
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snap.is_null() || snap == INVALID_HANDLE_VALUE {
                return Vec::new();
            }
            let _guard = HandleGuard(snap);
            let mut entry: PROCESSENTRY32W = std::mem::zeroed();
            entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
            if Process32FirstW(snap, &mut entry) == 0 {
                return Vec::new();
            }
            let mut found = Vec::new();
            loop {
                let name = wide_string(&entry.szExeFile);
                if super::is_dock_process(&name) {
                    found.push((name, entry.th32ProcessID));
                }
                entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
                if Process32NextW(snap, &mut entry) == 0 {
                    break;
                }
            }
            found
        }
    }

    fn process_image_path(pid: u32) -> Option<String> {
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if handle.is_null() {
                return None;
            }
            let _guard = HandleGuard(handle);
            let mut buf = vec![0u16; 32768];
            let mut len = buf.len() as u32;
            if QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len)
                == 0
            {
                return None;
            }
            let end = (len as usize).min(buf.len());
            let text = String::from_utf16_lossy(&buf[..end]);
            if text.is_empty() { None } else { Some(text) }
        }
    }

    fn read_dock_ini(exe: &std::path::Path) -> Option<DockIni> {
        for candidate in config_candidates(exe) {
            let Ok(meta) = std::fs::metadata(&candidate) else {
                continue;
            };
            if !meta.is_file() || meta.len() == 0 || meta.len() > 512 * 1024 {
                continue;
            }
            let Ok(bytes) = std::fs::read(&candidate) else {
                continue;
            };
            let text = decode_ini_bytes(&bytes);
            if !looks_like_dock_ini(&text) {
                continue;
            }
            return Some(parse_dock_ini(&text));
        }
        None
    }

    fn read_system_light() -> Option<u32> {
        let value = reg_dword(
            "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize",
            "SystemUsesLightTheme",
        )?;
        matches!(value, 0 | 1).then_some(value)
    }

    fn read_wallpaper_style() -> WallpaperStyle {
        let style = reg_sz("Control Panel\\Desktop", "WallpaperStyle").unwrap_or_default();
        let tile = reg_sz("Control Panel\\Desktop", "TileWallpaper").unwrap_or_default();
        parse_wallpaper_style(&style, &tile)
    }

    fn read_background() -> Option<[u8; 3]> {
        parse_rgb(&reg_sz("Control Panel\\Colors", "Background")?)
    }

    fn reg_sz(subkey: &str, value: &str) -> Option<String> {
        let subkey = wide(subkey);
        let value = wide(value);
        let mut buf = vec![0u16; 1024];
        let mut size = (buf.len() * 2) as u32;
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                subkey.as_ptr(),
                value.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                buf.as_mut_ptr() as *mut _,
                &mut size,
            )
        };
        if status != 0 {
            return None;
        }
        Some(wide_string(&buf).trim().to_string())
    }

    fn reg_dword(subkey: &str, value: &str) -> Option<u32> {
        let subkey = wide(subkey);
        let value = wide(value);
        let mut data = 0u32;
        let mut size = std::mem::size_of::<u32>() as u32;
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                subkey.as_ptr(),
                value.as_ptr(),
                RRF_RT_REG_DWORD,
                std::ptr::null_mut(),
                &mut data as *mut u32 as *mut _,
                &mut size,
            )
        };
        (status == 0).then_some(data)
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn wide_string(buf: &[u16]) -> String {
        let end = buf.iter().position(|unit| *unit == 0).unwrap_or(buf.len());
        String::from_utf16_lossy(&buf[..end])
    }

    fn wallpaper_path() -> Option<String> {
        let mut buf = vec![0u16; 32768];
        let ok = unsafe {
            SystemParametersInfoW(
                SPI_GETDESKWALLPAPER,
                buf.len() as u32,
                buf.as_mut_ptr() as *mut _,
                0,
            )
        };
        if ok == 0 {
            return None;
        }
        let path = wide_string(&buf);
        if path.is_empty() { None } else { Some(path) }
    }

    fn sample_luminance() -> Option<f32> {
        let monitor = primary_monitor();
        let virtual_screen = virtual_screen();
        let style = read_wallpaper_style();
        let background = read_background();
        refresh_wallpaper_cache();
        let cache = WALL.lock().unwrap_or_else(|err| err.into_inner());
        if cache.is_none() && background.is_none() {
            return None;
        }
        let bg = background.unwrap_or([0, 0, 0]);
        let image = cache
            .as_ref()
            .map(|item| (item.rgb.as_slice(), item.width, item.height));
        region_luminance(image, style, monitor, virtual_screen, bg)
    }

    fn refresh_wallpaper_cache() {
        let Some(path) = wallpaper_path().filter(|path| !path.is_empty()) else {
            clear_wallpaper_cache();
            return;
        };
        let file = PathBuf::from(&path);
        let Some(key) = wallpaper_key(&file) else {
            clear_wallpaper_cache();
            return;
        };
        if WALL
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .as_ref()
            .is_some_and(|cache| cache.key == key)
        {
            return;
        }
        match decode_wallpaper(&file) {
            Some((width, height, rgb)) => {
                *WALL.lock().unwrap_or_else(|err| err.into_inner()) = Some(WallCache {
                    key,
                    width,
                    height,
                    rgb,
                });
            }
            None => {
                let mut cache = WALL.lock().unwrap_or_else(|err| err.into_inner());
                let same_path = cache
                    .as_ref()
                    .is_some_and(|item| item.key.split('|').next() == Some(path.as_str()));
                if !same_path {
                    *cache = None;
                }
            }
        }
    }

    fn wallpaper_key(path: &std::path::Path) -> Option<String> {
        let meta = std::fs::metadata(path).ok()?;
        let modified = meta
            .modified()
            .ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map(|time| time.as_secs())
            .unwrap_or(0);
        Some(format!("{}|{modified}|{}", path.display(), meta.len()))
    }

    fn decode_wallpaper(path: &std::path::Path) -> Option<(u32, u32, Vec<u8>)> {
        let reader = image::ImageReader::open(path)
            .ok()?
            .with_guessed_format()
            .ok()?;
        let mut image = reader.decode().ok()?.into_rgb8();
        const MAX_EDGE: u32 = 1600;
        if image.width() > MAX_EDGE || image.height() > MAX_EDGE {
            let scale = (MAX_EDGE as f32 / image.width() as f32)
                .min(MAX_EDGE as f32 / image.height() as f32);
            let width = ((image.width() as f32) * scale).round().max(1.0) as u32;
            let height = ((image.height() as f32) * scale).round().max(1.0) as u32;
            image = image::imageops::resize(
                &image,
                width,
                height,
                image::imageops::FilterType::Triangle,
            );
        }
        let width = image.width();
        let height = image.height();
        Some((width, height, image.into_raw()))
    }

    fn clear_wallpaper_cache() {
        *WALL.lock().unwrap_or_else(|err| err.into_inner()) = None;
    }

    fn primary_monitor() -> MonitorRect {
        unsafe {
            let monitor = primary_monitor_handle();
            let mut info: MONITORINFO = std::mem::zeroed();
            info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
            if monitor.is_null() || GetMonitorInfoW(monitor, &mut info) == 0 {
                let width = GetSystemMetrics(SM_CXSCREEN).max(1) as u32;
                let height = GetSystemMetrics(SM_CYSCREEN).max(1) as u32;
                return MonitorRect {
                    x: 0,
                    y: 0,
                    w: width,
                    h: height,
                };
            }
            MonitorRect {
                x: info.rcMonitor.left,
                y: info.rcMonitor.top,
                w: (info.rcMonitor.right - info.rcMonitor.left).max(1) as u32,
                h: (info.rcMonitor.bottom - info.rcMonitor.top).max(1) as u32,
            }
        }
    }

    fn primary_monitor_handle() -> HMONITOR {
        unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) }
    }

    fn virtual_screen() -> MonitorRect {
        unsafe {
            let x = GetSystemMetrics(SM_XVIRTUALSCREEN);
            let y = GetSystemMetrics(SM_YVIRTUALSCREEN);
            let width = GetSystemMetrics(SM_CXVIRTUALSCREEN);
            let height = GetSystemMetrics(SM_CYVIRTUALSCREEN);
            if width <= 0 || height <= 0 {
                return primary_monitor();
            }
            MonitorRect {
                x,
                y,
                w: width as u32,
                h: height as u32,
            }
        }
    }

    fn tray_px_now() -> u32 {
        unsafe {
            let monitor = primary_monitor_handle();
            let mut dpi_x = 96u32;
            let mut dpi_y = 96u32;
            if !monitor.is_null()
                && GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) != 0
            {
                dpi_x = 96;
            }
            let dpi = dpi_x.clamp(96, 480);
            let metric = GetSystemMetricsForDpi(SM_CXSMICON, dpi);
            if metric > 0 {
                snap_tray_px(metric as u32)
            } else {
                tray_px_from_dpi(dpi)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn probe(mut edit: impl FnMut(&mut Probe)) -> Decision {
        let mut probe = Probe {
            style: "auto".into(),
            running: false,
            path: String::new(),
            darkmode: None,
            autocolor: None,
            system_uses_light_theme: None,
            luminance: None,
            tray_px: 32,
            previous: None,
        };
        edit(&mut probe);
        decide(&probe)
    }

    #[test]
    fn ini_reads_darkmode_and_autocolor_only_in_their_sections() {
        let text = "\
[normal]
darkmode=0
hidetaskbar=1
[finder]
autocolor=1
systemtray=5
systemtray_color=0
[systray]
c:\\users\\smile\\tip-portable\\tip.exe=1
";
        let ini = parse_dock_ini(text);
        assert_eq!(ini.darkmode, Some(0));
        assert_eq!(ini.autocolor, Some(1));
        assert!(looks_like_dock_ini(text));
        assert!(!looks_like_dock_ini("opacity=1\n"));
    }

    #[test]
    fn utf16_ini_decodes() {
        let text = "[finder]\r\nautocolor=0\r\n[normal]\r\ndarkmode=1\r\n";
        let mut bytes = vec![0xFF, 0xFE];
        for unit in text.encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        let ini = parse_dock_ini(&decode_ini_bytes(&bytes));
        assert_eq!(ini.autocolor, Some(0));
        assert_eq!(ini.darkmode, Some(1));
    }

    #[test]
    fn dock_process_names_are_case_insensitive() {
        assert!(is_dock_process("Mydock.exe"));
        assert!(is_dock_process("DOCK_64.EXE"));
        assert!(is_dock_process(r"E:\apps\Dockmod.exe"));
        assert!(is_dock_process("Dockmod64.exe"));
        assert!(!is_dock_process("tip.exe"));
        assert!(!is_dock_process("explorer.exe"));
    }

    #[test]
    fn config_ini_is_searched_up_to_the_grandparent() {
        let exe = Path::new("/opt/steam/MyDockFinder/bin/Dock_64.exe");
        let found = config_candidates(exe);
        assert_eq!(
            found,
            vec![
                PathBuf::from("/opt/steam/MyDockFinder/bin/config.ini"),
                PathBuf::from("/opt/steam/MyDockFinder/config.ini"),
                PathBuf::from("/opt/steam/config.ini"),
            ]
        );
    }

    #[test]
    fn auto_with_a_dark_wallpaper_uses_the_white_glyph() {
        let decision = probe(|probe| {
            probe.running = true;
            probe.path =
                r"E:\Program Files (x86)\Steam\steamapps\common\MyDockFinder\Dock_64.exe".into();
            probe.darkmode = Some(0);
            probe.autocolor = Some(1);
            probe.system_uses_light_theme = Some(0);
            probe.luminance = Some(0.31);
            probe.tray_px = 32;
        });
        assert_eq!(decision.glyph, Glyph::White);
        assert_eq!(decision.size, 32);
        assert_eq!(
            decision.log_line(),
            "mydock style=auto running=1 glyph=white size=32 path=\"E:\\Program Files (x86)\\Steam\\steamapps\\common\\MyDockFinder\\Dock_64.exe\" darkmode=0 autocolor=1 lum=0.31"
        );
    }

    #[test]
    fn light_wallpaper_uses_black_and_hysteresis_holds_the_previous_glyph() {
        let light = probe(|probe| {
            probe.running = true;
            probe.darkmode = Some(0);
            probe.autocolor = Some(1);
            probe.luminance = Some(0.80);
        });
        assert_eq!(light.glyph, Glyph::Black);

        let hold_white = probe(|probe| {
            probe.running = true;
            probe.autocolor = Some(1);
            probe.luminance = Some(0.55);
            probe.previous = Some(Glyph::White);
        });
        assert_eq!(hold_white.glyph, Glyph::White);
        let flip_black = probe(|probe| {
            probe.running = true;
            probe.autocolor = Some(1);
            probe.luminance = Some(0.59);
            probe.previous = Some(Glyph::White);
        });
        assert_eq!(flip_black.glyph, Glyph::Black);
        let hold_black = probe(|probe| {
            probe.running = true;
            probe.autocolor = Some(1);
            probe.luminance = Some(0.45);
            probe.previous = Some(Glyph::Black);
        });
        assert_eq!(hold_black.glyph, Glyph::Black);
        let flip_white = probe(|probe| {
            probe.running = true;
            probe.autocolor = Some(1);
            probe.luminance = Some(0.41);
            probe.previous = Some(Glyph::Black);
        });
        assert_eq!(flip_white.glyph, Glyph::White);
    }

    #[test]
    fn style_and_darkmode_override_the_sample() {
        assert_eq!(
            probe(|probe| {
                probe.style = "color".into();
                probe.running = true;
                probe.luminance = Some(0.1);
            })
            .glyph,
            Glyph::Color
        );
        assert_eq!(
            probe(|probe| {
                probe.style = "white".into();
            })
            .glyph,
            Glyph::White
        );
        assert_eq!(
            probe(|probe| {
                probe.style = "black".into();
                probe.running = true;
            })
            .glyph,
            Glyph::Black
        );
        assert_eq!(
            probe(|probe| {
                probe.running = false;
                probe.luminance = Some(0.1);
            })
            .log_line(),
            "mydock style=auto running=0 glyph=color"
        );
        let forced = probe(|probe| {
            probe.running = true;
            probe.darkmode = Some(1);
            probe.autocolor = Some(1);
            probe.luminance = Some(0.9);
            probe.tray_px = 24;
        });
        assert_eq!(forced.glyph, Glyph::White);
        assert!(!forced.used_lum);
        assert_eq!(forced.size, 24);
        let theme = probe(|probe| {
            probe.running = true;
            probe.darkmode = Some(0);
            probe.autocolor = Some(0);
            probe.system_uses_light_theme = Some(1);
            probe.luminance = Some(0.1);
        });
        assert_eq!(theme.glyph, Glyph::Black);
        assert!(!theme.log_line().contains("lum="));
    }

    #[test]
    fn missing_autocolor_samples_and_unknown_theme_is_white() {
        let sampled = probe(|probe| {
            probe.running = true;
            probe.autocolor = None;
            probe.luminance = Some(0.2);
        });
        assert_eq!(sampled.glyph, Glyph::White);
        assert!(sampled.log_line().contains("autocolor=?"));
        let theme = probe(|probe| {
            probe.running = true;
            probe.autocolor = Some(0);
            probe.system_uses_light_theme = None;
        });
        assert_eq!(theme.glyph, Glyph::White);
    }

    #[test]
    fn tray_sizes_follow_dpi() {
        assert_eq!(tray_px_from_dpi(96), 16);
        assert_eq!(tray_px_from_dpi(120), 20);
        assert_eq!(tray_px_from_dpi(144), 24);
        assert_eq!(tray_px_from_dpi(168), 24);
        assert_eq!(tray_px_from_dpi(192), 32);
        assert_eq!(tray_px_from_dpi(240), 40);
        assert_eq!(snap_tray_px(28), 24);
        assert_eq!(snap_tray_px(36), 32);
        assert_eq!(snap_tray_px(48), 48);
    }

    #[test]
    fn wallpaper_mapping_and_the_tray_strip() {
        assert_eq!(parse_wallpaper_style("10", "0"), WallpaperStyle::Fill);
        assert_eq!(parse_wallpaper_style("0", "1"), WallpaperStyle::Tile);
        assert_eq!(parse_wallpaper_style("6", "0"), WallpaperStyle::Fit);
        assert_eq!(parse_wallpaper_style("22", "0"), WallpaperStyle::Span);
        assert_eq!(parse_rgb("12 34 56"), Some([12, 34, 56]));

        let monitor = MonitorRect {
            x: 0,
            y: 0,
            w: 1920,
            h: 1080,
        };
        assert_eq!(tray_sample_rect(monitor), (1680, 0, 240, 30));
        assert_eq!(
            tray_sample_rect(MonitorRect {
                x: 10,
                y: 20,
                w: 100,
                h: 40
            }),
            (10, 20, 100, 30)
        );

        let image = ImageSize { w: 1000, h: 500 };
        let pixel =
            wallpaper_pixel(WallpaperStyle::Fill, image, monitor, monitor, 1800, 10).unwrap();
        assert!(pixel.0 > 800, "{pixel:?}");
        assert!(pixel.1 < 20, "{pixel:?}");

        let fit = wallpaper_pixel(
            WallpaperStyle::Fit,
            ImageSize { w: 100, h: 100 },
            MonitorRect {
                x: 0,
                y: 0,
                w: 200,
                h: 100,
            },
            monitor,
            10,
            0,
        );
        assert_eq!(fit, None);

        let mut bytes = vec![0u8; 400 * 30 * 3];
        for x in 200..400 {
            for y in 0..30 {
                let index = (y * 400 + x) * 3;
                bytes[index] = 255;
                bytes[index + 1] = 255;
                bytes[index + 2] = 255;
            }
        }
        let lum = region_luminance(
            Some((&bytes, 400, 30)),
            WallpaperStyle::Stretch,
            MonitorRect {
                x: 0,
                y: 0,
                w: 400,
                h: 30,
            },
            MonitorRect {
                x: 0,
                y: 0,
                w: 400,
                h: 30,
            },
            [0, 0, 0],
        )
        .unwrap();
        assert!(lum > 0.7 && lum < 0.9, "{lum}");
        assert_eq!(average_luminance(&[[0, 0, 0]]).unwrap(), 0.0);
        assert!((average_luminance(&[[255, 255, 255]]).unwrap() - 1.0).abs() < 0.001);
    }
}
