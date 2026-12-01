//! Update check on a timer.
//!
//! A short HTTP heartbeat is enough: a new installer is not urgent, and a
//! password change is noticed on the next beat (or the next signed-in call).
//! A websocket would stay up through sleep and add a connection per computer
//! before there is anything to push.
//!
//! A newer version does not open a window. The pelican in the tray gets a red
//! mouth, 设置 in the Tip menu gets a NEW mark, and the version row in 设置
//! holds the details and 更新, which downloads in place (`installer`). They
//! stay until the version is installed.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Runtime};

use crate::installer::{self, DownloadState, Package};
use crate::translate::cloud::{self, Heartbeat};
use crate::window;

const INTERVAL: Duration = Duration::from_secs(180);
const FIRST_WAIT: Duration = Duration::from_secs(8);
/// How often 自动下载 looks for an idle moment between beats.
const IDLE_POLL: Duration = Duration::from_secs(30);
const EVENT: &str = "tip:update";

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct UpdateOffer {
    pub version: String,
    pub notes: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct UpdateCheck {
    pub state: String,
    pub message: String,
}

struct Pending {
    offer: UpdateOffer,
    url: String,
}

fn pending() -> std::sync::MutexGuard<'static, Option<Pending>> {
    static PENDING: Mutex<Option<Pending>> = Mutex::new(None);
    PENDING.lock().unwrap_or_else(|err| err.into_inner())
}

/// Mirrors `pending().is_some()` for the tray icon and menus, which read it
/// while painting.
static AVAILABLE: AtomicBool = AtomicBool::new(false);

/// A newer version than this one is on the server.
pub fn available() -> bool {
    AVAILABLE.load(Ordering::Acquire)
}

pub fn install<R: Runtime>(app: &AppHandle<R>) -> Result<(), String> {
    // A build run out of target/debug has no .app bundle to swap, so an update
    // offer there can only end in "找不到 Tip.app". Development runs skip it.
    if cfg!(debug_assertions) {
        return Ok(());
    }
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(FIRST_WAIT);
        loop {
            let _ = beat(&app);
            let next = Instant::now() + INTERVAL;
            while Instant::now() < next {
                std::thread::sleep(IDLE_POLL);
                installer::idle_tick(&app);
            }
        }
    });
    Ok(())
}

fn beat<R: Runtime>(app: &AppHandle<R>) -> Result<UpdateCheck, String> {
    let version = env!("CARGO_PKG_VERSION");
    let report = match cloud::heartbeat(version, platform()) {
        Ok(report) => report,
        Err(err) => {
            eprintln!("[tip] update check: {err}");
            return Ok(UpdateCheck {
                state: "offline".into(),
                message: "连不上更新服务器".into(),
            });
        }
    };
    if report.session == "revoked" {
        let text = if report.message.trim().is_empty() {
            "请重新登录".to_string()
        } else {
            report.message.clone()
        };
        let toast_app = app.clone();
        let _ = app.run_on_main_thread(move || {
            window::show_toast(&toast_app, text, None);
        });
    }
    let (next, check) = offer_from(version, report);
    set_pending(app, next);
    Ok(check)
}

fn offer_from(version: &str, report: Heartbeat) -> (Option<Pending>, UpdateCheck) {
    let latest = || UpdateCheck {
        state: "current".into(),
        message: "已是最新版本".into(),
    };
    let Some(update) = report.update else {
        return (None, latest());
    };
    if !is_newer(&update.version, version) {
        return (None, latest());
    }
    let Ok(url) = download_url(&update.path) else {
        return (None, latest());
    };
    let offer = UpdateOffer {
        version: update.version,
        notes: update.notes,
        name: update.name,
    };
    let check = UpdateCheck {
        state: "available".into(),
        message: format!("发现新版本 v{}", offer.version),
    };
    (Some(Pending { offer, url }), check)
}

/// Stores the offer and, when it changed, repaints everything that shows it.
fn set_pending<R: Runtime>(app: &AppHandle<R>, next: Option<Pending>) {
    let offer = next.as_ref().map(|item| item.offer.clone());
    installer::offer_changed(
        app,
        next.as_ref().map(|item| Package {
            version: item.offer.version.clone(),
            name: item.offer.name.clone(),
            url: item.url.clone(),
        }),
    );
    {
        let mut slot = pending();
        if slot.as_ref().map(|item| &item.offer) == offer.as_ref() {
            return;
        }
        *slot = next;
        AVAILABLE.store(offer.is_some(), Ordering::Release);
    }
    let shown = app.clone();
    let _ = app.run_on_main_thread(move || {
        let _ = shown.emit(EVENT, &offer);
        crate::tray::rebuild(&shown);
        #[cfg(windows)]
        crate::dock::nudge();
        #[cfg(target_os = "macos")]
        crate::tray::mark_update(&shown, offer.is_some());
    });
}

fn download_url(path: &str) -> Result<String, String> {
    if !path.starts_with("/api/tip/releases/file/") || path.contains("..") {
        return Err("更新地址不对".into());
    }
    let base = cloud::server_url();
    Ok(format!("{}{path}", base.trim_end_matches('/')))
}

fn platform() -> &'static str {
    if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else {
        "linux"
    }
}

fn open_url(url: &str) -> Result<(), String> {
    if !(url.starts_with("https://") || url.starts_with("http://")) || url.chars().any(char::is_control) {
        return Err("更新地址不对".into());
    }
    #[cfg(windows)]
    {
        use std::ffi::OsStr;
        use std::os::windows::ffi::OsStrExt;
        unsafe {
            let op: Vec<u16> = OsStr::new("open").encode_wide().chain(std::iter::once(0)).collect();
            let file: Vec<u16> = OsStr::new(url).encode_wide().chain(std::iter::once(0)).collect();
            let code = windows_sys::Win32::UI::Shell::ShellExecuteW(
                std::ptr::null_mut(),
                op.as_ptr(),
                file.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                1,
            );
            if (code as isize) <= 32 {
                return Err("打不开下载页面".into());
            }
        }
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(url)
            .spawn()
            .map_err(|_| "打不开下载页面".to_string())?;
        return Ok(());
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(url)
            .spawn()
            .map_err(|_| "打不开下载页面".to_string())?;
        Ok(())
    }
}

#[tauri::command]
pub async fn check_update(app: AppHandle) -> Result<UpdateCheck, String> {
    tauri::async_runtime::spawn_blocking(move || beat(&app))
        .await
        .map_err(|err| err.to_string())?
}

#[tauri::command]
pub fn pending_update() -> Option<UpdateOffer> {
    pending().as_ref().map(|item| item.offer.clone())
}

/// A link in the release notes, opened in the browser. Web links only.
#[tauri::command]
pub fn update_open_link(url: String) -> Result<(), String> {
    open_url(url.trim())
}

/// Starts downloading the installer in the background; progress comes as events.
#[tauri::command]
pub fn update_download(app: AppHandle) -> Result<DownloadState, String> {
    installer::start(&app)
}

#[tauri::command]
pub fn update_download_state() -> DownloadState {
    installer::state()
}

/// 重启并更新: runs the downloaded installer and quits.
#[tauri::command]
pub fn update_install(app: AppHandle) -> Result<(), String> {
    if cfg!(debug_assertions) {
        return Err("这是开发版，不能自动更新；请用安装包装正式版".into());
    }
    installer::install(&app)
}

fn is_newer(remote: &str, local: &str) -> bool {
    let Some(mut left) = parse_version(remote) else {
        return false;
    };
    let Some(mut right) = parse_version(local) else {
        return false;
    };
    let width = left.len().max(right.len());
    left.resize(width, 0);
    right.resize(width, 0);
    left > right
}

fn parse_version(value: &str) -> Option<Vec<u64>> {
    let value = value.trim().trim_start_matches(['v', 'V']);
    let head = value.split('+').next()?.split('-').next()?;
    if head.is_empty() {
        return None;
    }
    let mut numbers = Vec::new();
    for part in head.split('.') {
        if part.is_empty() || !part.chars().all(|ch| ch.is_ascii_digit()) {
            return None;
        }
        numbers.push(part.parse().ok()?);
    }
    Some(numbers)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newer_version_is_strict() {
        assert!(is_newer("0.1.2", "0.1.0"));
        assert!(is_newer("v0.2", "0.1.9"));
        assert!(!is_newer("0.1.0", "0.1.0"));
        assert!(!is_newer("0.1.0", "0.1.1"));
        assert!(!is_newer("latest", "0.1.0"));
    }

    #[test]
    fn download_path_stays_on_the_release_file() {
        let err = download_url("https://example.com/setup.exe").unwrap_err();
        assert!(err.contains("地址"));
        let err = download_url("/api/tip/releases/file/../windows").unwrap_err();
        assert!(err.contains("地址"));
    }
}
