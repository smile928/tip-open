//! The new version's installer, downloaded inside Tip and run on 重启并更新.
//!
//! The file goes to the cache folder as `<name>.part` and takes its real name
//! only once it is whole, so a file under the real name is always complete.
//! An interrupted download resumes with a Range request.
//!
//! Windows runs the NSIS installer passively (`/P /UPDATE /R`): it closes Tip
//! if it is still up, shows only a progress bar, and starts Tip again. macOS
//! swaps the app bundle from the disk image once Tip has quit, then opens it.
//!
//! With 自动下载 on, the download starts by itself once the computer has
//! been idle for a minute.

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, Runtime};

const EVENT: &str = "tip:update-download";
const IDLE_AFTER: Duration = Duration::from_secs(60);
const RETRY_AFTER: Duration = Duration::from_secs(10 * 60);
const PROGRESS_EVERY: Duration = Duration::from_millis(120);
const MAX_BYTES: u64 = 400 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DownloadState {
    /// `idle`, `downloading`, `ready`, or `failed`.
    pub state: String,
    pub version: String,
    pub received: u64,
    /// 0 while the size is unknown.
    pub total: u64,
    pub message: String,
}

impl DownloadState {
    fn idle(version: &str) -> Self {
        Self {
            state: "idle".into(),
            version: version.into(),
            received: 0,
            total: 0,
            message: String::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Package {
    pub version: String,
    pub name: String,
    pub url: String,
}

struct Slot {
    package: Option<Package>,
    state: DownloadState,
    failed_at: Option<Instant>,
}

fn slot() -> MutexGuard<'static, Slot> {
    static SLOT: Mutex<Slot> = Mutex::new(Slot {
        package: None,
        state: DownloadState {
            state: String::new(),
            version: String::new(),
            received: 0,
            total: 0,
            message: String::new(),
        },
        failed_at: None,
    });
    SLOT.lock().unwrap_or_else(|err| err.into_inner())
}

/// Bumped whenever the offered package changes; a download of an older one stops.
static GENERATION: AtomicU64 = AtomicU64::new(0);

/// The heartbeat's offer changed. A package already downloaded counts as ready.
pub fn offer_changed<R: Runtime>(app: &AppHandle<R>, package: Option<Package>) {
    let state = {
        let mut slot = slot();
        let same = match (&slot.package, &package) {
            (Some(old), Some(new)) => old.version == new.version && old.name == new.name,
            _ => false,
        };
        if same {
            slot.package = package;
            return;
        }
        GENERATION.fetch_add(1, Ordering::AcqRel);
        slot.failed_at = None;
        slot.state = match &package {
            Some(package) => match downloaded(app, package) {
                Some(size) => DownloadState {
                    state: "ready".into(),
                    received: size,
                    total: size,
                    ..DownloadState::idle(&package.version)
                },
                None => DownloadState::idle(&package.version),
            },
            None => DownloadState::idle(""),
        };
        slot.package = package.clone();
        slot.state.clone()
    };
    if package.is_none() {
        if let Ok(dir) = folder(app) {
            let _ = fs::remove_dir_all(dir);
        }
    }
    let _ = app.emit(EVENT, &state);
}

pub fn state() -> DownloadState {
    let slot = slot();
    if slot.state.state.is_empty() {
        DownloadState::idle("")
    } else {
        slot.state.clone()
    }
}

/// Starts the download unless it is running or done. Returns at once.
pub fn start<R: Runtime>(app: &AppHandle<R>) -> Result<DownloadState, String> {
    let (package, generation, state) = {
        let mut slot = slot();
        let package = slot.package.clone().ok_or_else(|| "没有可下载的版本".to_string())?;
        if matches!(slot.state.state.as_str(), "downloading" | "ready") {
            return Ok(slot.state.clone());
        }
        if !valid_name(&package.name) {
            return Err("安装包的名字不对，请到官网下载".into());
        }
        slot.state = DownloadState {
            state: "downloading".into(),
            ..DownloadState::idle(&package.version)
        };
        (package, GENERATION.load(Ordering::Acquire), slot.state.clone())
    };
    let _ = app.emit(EVENT, &state);
    let app = app.clone();
    std::thread::spawn(move || {
        let result = folder(&app).and_then(|dir| {
            fetch(&dir, &package, generation, |received, total| progress(&app, generation, received, total))
        });
        if let Err(err) = &result {
            if !err.is_empty() {
                eprintln!("[tip] update download: {err}");
            }
        }
        finish(&app, generation, result);
    });
    Ok(state)
}

/// Runs the downloaded installer and quits Tip.
pub fn install<R: Runtime>(app: &AppHandle<R>) -> Result<(), String> {
    let package = {
        let slot = slot();
        match (&slot.package, slot.state.state.as_str()) {
            (Some(package), "ready") => package.clone(),
            _ => return Err("安装包还没下载好".into()),
        }
    };
    let file = folder(app)?.join(&package.name);
    if !file.is_file() {
        {
            let mut slot = slot();
            slot.state = DownloadState::idle(&package.version);
        }
        let _ = app.emit(EVENT, &state());
        return Err("安装包不见了，请重新下载".into());
    }
    launch(&file)?;
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        app.exit(0);
    });
    Ok(())
}

/// Called every half minute by the update loop.
pub fn idle_tick<R: Runtime>(app: &AppHandle<R>) {
    let due = {
        let slot = slot();
        slot.package.is_some()
            && match slot.state.state.as_str() {
                "idle" => true,
                "failed" => slot.failed_at.is_none_or(|at| at.elapsed() >= RETRY_AFTER),
                _ => false,
            }
    };
    if due && auto_download(app) && idle_for() >= IDLE_AFTER {
        let _ = start(app);
    }
}

fn auto_download<R: Runtime>(app: &AppHandle<R>) -> bool {
    app.path()
        .app_config_dir()
        .ok()
        .and_then(|dir| crate::config::load_from(&dir.join("config.json")).ok())
        .is_some_and(|config| config.auto_download_update)
}

fn folder<R: Runtime>(app: &AppHandle<R>) -> Result<PathBuf, String> {
    let dir = app.path().app_cache_dir().map_err(|err| err.to_string())?;
    Ok(dir.join("updates"))
}

fn downloaded<R: Runtime>(app: &AppHandle<R>, package: &Package) -> Option<u64> {
    if !valid_name(&package.name) {
        return None;
    }
    let meta = fs::metadata(folder(app).ok()?.join(&package.name)).ok()?;
    (meta.is_file() && meta.len() > 0).then_some(meta.len())
}

/// A plain file name for this platform's installer, nothing that leaves the folder.
fn valid_name(name: &str) -> bool {
    let extension = if cfg!(target_os = "macos") { ".dmg" } else { ".exe" };
    (1..=180).contains(&name.len())
        && name.chars().all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'))
        && !name.starts_with('.')
        && name.to_ascii_lowercase().ends_with(extension)
}

fn finish<R: Runtime>(app: &AppHandle<R>, generation: u64, result: Result<u64, String>) {
    let state = {
        let mut slot = slot();
        if GENERATION.load(Ordering::Acquire) != generation {
            return;
        }
        let version = slot.state.version.clone();
        slot.state = match result {
            Ok(size) => {
                slot.failed_at = None;
                DownloadState {
                    state: "ready".into(),
                    received: size,
                    total: size,
                    ..DownloadState::idle(&version)
                }
            }
            Err(message) => {
                slot.failed_at = Some(Instant::now());
                DownloadState {
                    state: "failed".into(),
                    received: slot.state.received,
                    total: slot.state.total,
                    message,
                    ..DownloadState::idle(&version)
                }
            }
        };
        slot.state.clone()
    };
    let _ = app.emit(EVENT, &state);
}

fn progress<R: Runtime>(app: &AppHandle<R>, generation: u64, received: u64, total: u64) {
    let state = {
        let mut slot = slot();
        if GENERATION.load(Ordering::Acquire) != generation {
            return;
        }
        slot.state.received = received;
        slot.state.total = total;
        slot.state.clone()
    };
    let _ = app.emit(EVENT, &state);
}

/// Downloads into `<name>.part`, then renames. An empty error means superseded.
fn fetch(
    dir: &Path,
    package: &Package,
    generation: u64,
    mut progress: impl FnMut(u64, u64),
) -> Result<u64, String> {
    fs::create_dir_all(dir).map_err(|_| "没法创建下载目录".to_string())?;
    let part_name = format!("{}.part", package.name);
    for entry in fs::read_dir(dir).map_err(|err| err.to_string())?.flatten() {
        let name = entry.file_name();
        if name != part_name.as_str() && name != package.name.as_str() {
            let _ = fs::remove_file(entry.path());
        }
    }
    let target = dir.join(&package.name);
    let part = dir.join(&part_name);
    let have = fs::metadata(&part).map(|meta| meta.len()).unwrap_or(0);

    let config = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .timeout_per_read(Some(Duration::from_secs(30)))
        .http_status_as_error(false)
        .build();
    let agent = ureq::Agent::new_with_config(config);
    let mut request = agent
        .get(&package.url)
        .header("User-Agent", concat!("Tip/", env!("CARGO_PKG_VERSION")));
    if have > 0 {
        request = request.header("Range", format!("bytes={have}-"));
    }
    let response = request.call().map_err(|_| "连不上更新服务器".to_string())?;
    let header = |name: &str| {
        response
            .headers()
            .get(name)
            .and_then(|value| value.to_str().ok())
            .map(str::to_string)
    };
    let (mut received, total, append) = match response.status().as_u16() {
        206 => match header("content-range").as_deref().and_then(content_range) {
            Some((start, total)) if start == have => (have, total, true),
            _ => {
                let _ = fs::remove_file(&part);
                return Err("下载中断了，请重试".into());
            }
        },
        200 => (0, header("content-length").and_then(|text| text.parse().ok()).unwrap_or(0), false),
        416 => {
            let _ = fs::remove_file(&part);
            return Err("下载中断了，请重试".into());
        }
        status => {
            let said = response
                .into_body()
                .with_config()
                .limit(16 * 1024)
                .read_json::<serde_json::Value>()
                .ok()
                .and_then(|reply| reply.get("message")?.as_str().map(str::to_string))
                .filter(|message| !message.trim().is_empty());
            return Err(match said {
                Some(message) => format!("下载失败：{message}"),
                None => format!("下载失败（{status}）"),
            });
        }
    };
    if total > MAX_BYTES {
        return Err("安装包太大，请到官网下载".into());
    }
    let mut file = if append {
        OpenOptions::new().append(true).open(&part)
    } else {
        File::create(&part)
    }
    .map_err(|_| "安装包写不进磁盘".to_string())?;
    let mut reader = response.into_body().into_reader();
    let mut buffer = vec![0u8; 64 * 1024];
    let mut shown = Instant::now();
    progress(received, total);
    loop {
        if GENERATION.load(Ordering::Acquire) != generation {
            return Err(String::new());
        }
        let read = reader.read(&mut buffer).map_err(|_| "下载中断了，请重试".to_string())?;
        if read == 0 {
            break;
        }
        file.write_all(&buffer[..read]).map_err(|_| "安装包写不进磁盘".to_string())?;
        received += read as u64;
        if received > MAX_BYTES {
            return Err("安装包太大，请到官网下载".into());
        }
        if shown.elapsed() >= PROGRESS_EVERY {
            progress(received, total);
            shown = Instant::now();
        }
    }
    file.sync_all().map_err(|_| "安装包写不进磁盘".to_string())?;
    drop(file);
    if total > 0 && received != total {
        return Err("下载不完整，请重试".into());
    }
    if !looks_like_installer(&part) {
        let _ = fs::remove_file(&part);
        return Err("下载到的不是安装包，请重试".into());
    }
    fs::rename(&part, &target).map_err(|_| "安装包写不进磁盘".to_string())?;
    Ok(received)
}

/// `bytes 100-999/1000` → (100, 1000). An unknown total is 0.
fn content_range(value: &str) -> Option<(u64, u64)> {
    let rest = value.trim().strip_prefix("bytes ")?;
    let (span, total) = rest.split_once('/')?;
    let start = span.split_once('-')?.0.trim().parse().ok()?;
    let total = total.trim().parse().unwrap_or(0);
    Some((start, total))
}

fn looks_like_installer(path: &Path) -> bool {
    let mut head = [0u8; 2];
    let Ok(mut file) = File::open(path) else {
        return false;
    };
    if file.read_exact(&mut head).is_err() {
        return false;
    }
    if cfg!(windows) { &head == b"MZ" } else { true }
}

#[cfg(windows)]
fn launch(file: &Path) -> Result<(), String> {
    std::process::Command::new(file)
        .args(["/P", "/UPDATE", "/R"])
        .spawn()
        .map(drop)
        .map_err(|_| "安装程序打不开".to_string())
}

/// Waits for Tip to quit, copies the app out of the disk image over this
/// bundle (putting the old one back if that fails), then opens it.
#[cfg(target_os = "macos")]
const SWAP_SCRIPT: &str = r#"
pid="$1"; dmg="$2"; app="$3"
while kill -0 "$pid" 2>/dev/null; do sleep 0.2; done
mnt=$(mktemp -d /tmp/tip-update.XXXXXX) || exit 1
hdiutil attach -nobrowse -readonly -noautoopen -mountpoint "$mnt" "$dmg" >/dev/null || { open "$app"; exit 1; }
src=$(find "$mnt" -maxdepth 1 -name '*.app' | head -n 1)
if [ -n "$src" ]; then
  rm -rf "$app.old"
  if mv "$app" "$app.old"; then
    if ditto "$src" "$app"; then rm -rf "$app.old"; else rm -rf "$app"; mv "$app.old" "$app"; fi
  fi
fi
hdiutil detach "$mnt" -quiet
rmdir "$mnt" 2>/dev/null
xattr -cr "$app" 2>/dev/null
open "$app"
"#;

#[cfg(target_os = "macos")]
fn launch(file: &Path) -> Result<(), String> {
    use std::os::unix::process::CommandExt;
    use std::process::Stdio;
    let exe = std::env::current_exe().map_err(|err| err.to_string())?;
    let bundle = exe
        .ancestors()
        .find(|path| path.extension().is_some_and(|ext| ext == "app"))
        .ok_or_else(|| "找不到 Tip.app，请手动安装".to_string())?;
    std::process::Command::new("/bin/sh")
        .arg("-c")
        .arg(SWAP_SCRIPT)
        .arg("tip-update")
        .arg(std::process::id().to_string())
        .arg(file)
        .arg(bundle)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .map(drop)
        .map_err(|_| "安装程序打不开".to_string())
}

#[cfg(not(any(windows, target_os = "macos")))]
fn launch(_file: &Path) -> Result<(), String> {
    Err("这个系统请手动安装".into())
}

/// Time since the last keyboard or mouse input anywhere on the computer.
#[cfg(windows)]
fn idle_for() -> Duration {
    use windows_sys::Win32::System::SystemInformation::GetTickCount;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    let mut info = LASTINPUTINFO {
        cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    if unsafe { GetLastInputInfo(&mut info) } == 0 {
        return Duration::ZERO;
    }
    Duration::from_millis(u64::from(unsafe { GetTickCount() }.wrapping_sub(info.dwTime)))
}

#[cfg(target_os = "macos")]
fn idle_for() -> Duration {
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventSourceSecondsSinceLastEventType(state: i32, event_type: u32) -> f64;
    }
    // kCGEventSourceStateHIDSystemState, kCGAnyInputEventType.
    let seconds = unsafe { CGEventSourceSecondsSinceLastEventType(1, u32::MAX) };
    Duration::from_secs_f64(seconds.max(0.0))
}

#[cfg(not(any(windows, target_os = "macos")))]
fn idle_for() -> Duration {
    Duration::MAX
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_plain_installer_name_is_written_to_disk() {
        let good = if cfg!(target_os = "macos") { "Tip_0.1.1_aarch64.dmg" } else { "Tip_0.1.1_x64-setup.exe" };
        assert!(valid_name(good));
        for bad in ["", "../Tip.exe", "..\\Tip.exe", "Tip setup.exe", ".exe", "Tip.zip", "C:Tip.exe", "Tip/1.exe"] {
            assert!(!valid_name(bad), "{bad}");
        }
    }

    /// Serves `payload` on 127.0.0.1, honouring `Range: bytes=N-`, or `status` with a JSON message.
    fn serve(payload: Vec<u8>, status: u16, requests: usize) -> String {
        use std::io::{BufRead, BufReader};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            for stream in listener.incoming().take(requests).flatten() {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut from = None;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
                        break;
                    }
                    if let Some(value) = line.to_ascii_lowercase().strip_prefix("range: bytes=") {
                        from = value.trim().trim_end_matches('-').parse::<usize>().ok();
                    }
                }
                let mut stream = stream;
                let head = if status != 200 {
                    let body = r#"{"code":404,"message":"还没有可下载的安装包"}"#;
                    format!("HTTP/1.1 {status} Nope\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
                } else if let Some(from) = from {
                    format!(
                        "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {from}-{}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        payload.len() - 1,
                        payload.len(),
                        payload.len() - from
                    )
                } else {
                    format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", payload.len())
                };
                let _ = stream.write_all(head.as_bytes());
                if status == 200 {
                    let _ = stream.write_all(&payload[from.unwrap_or(0)..]);
                }
            }
        });
        format!("http://{address}/api/tip/releases/file/windows")
    }

    fn payload() -> Vec<u8> {
        let mut bytes = b"MZ".to_vec();
        bytes.extend((0..300_000u32).map(|index| (index % 251) as u8));
        bytes
    }

    fn package(url: String) -> Package {
        Package {
            version: "9.9.9".into(),
            name: "Tip_9.9.9_x64-setup.exe".into(),
            url,
        }
    }

    #[test]
    fn the_installer_arrives_whole_and_a_cut_download_resumes_where_it_stopped() {
        let dir = std::env::temp_dir().join(format!("tip-installer-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("Tip_0.0.1_x64-setup.exe"), b"old").unwrap();
        let bytes = payload();

        let package = package(serve(bytes.clone(), 200, 1));
        let mut seen = Vec::new();
        let size = fetch(&dir, &package, GENERATION.load(Ordering::Acquire), |received, total| {
            seen.push((received, total))
        })
        .unwrap();
        assert_eq!(size, bytes.len() as u64);
        assert_eq!(fs::read(dir.join(&package.name)).unwrap(), bytes);
        assert!(!dir.join("Tip_0.0.1_x64-setup.exe").exists(), "an older installer is cleared");
        assert!(seen.iter().all(|&(_, total)| total == bytes.len() as u64));

        fs::remove_file(dir.join(&package.name)).unwrap();
        fs::write(dir.join(format!("{}.part", package.name)), &bytes[..120_000]).unwrap();
        let package = Package { url: serve(bytes.clone(), 200, 1), ..package };
        let mut first = None;
        fetch(&dir, &package, GENERATION.load(Ordering::Acquire), |received, _| {
            first.get_or_insert(received);
        })
        .unwrap();
        assert_eq!(first, Some(120_000), "the second request starts at the bytes already here");
        assert_eq!(fs::read(dir.join(&package.name)).unwrap(), bytes);
        assert!(!dir.join(format!("{}.part", package.name)).exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_missing_installer_says_what_the_server_said() {
        let dir = std::env::temp_dir().join(format!("tip-installer-404-{}", std::process::id()));
        let package = package(serve(Vec::new(), 404, 1));
        let err = fetch(&dir, &package, GENERATION.load(Ordering::Acquire), |_, _| {}).unwrap_err();
        assert_eq!(err, "下载失败：还没有可下载的安装包");
        assert!(!dir.join(&package.name).exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_resumed_download_reads_where_it_starts_and_how_long_it_is() {
        assert_eq!(content_range("bytes 100-999/1000"), Some((100, 1000)));
        assert_eq!(content_range("bytes 0-9/*"), Some((0, 0)));
        assert_eq!(content_range("items 0-9/10"), None);
        assert_eq!(content_range("bytes x-9/10"), None);
    }
}
