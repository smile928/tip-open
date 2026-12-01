//! Selection capture.
//!
//! macOS: Accessibility `AXSelectedText` on the focused element, then Cmd+C
//! with a full pasteboard snapshot and restore. A miss stays a miss — the
//! previous selection is never reused, and an unchanged pasteboard is not
//! treated as the selection.
//!
//! Windows: UI Automation `TextPattern` first. Electron usually has nothing
//! there, so the hotkey then waits for Ctrl/Shift/Alt/Win to come up, sends a
//! scan-code Ctrl+C (Ctrl+Insert once if the clipboard sequence does not
//! change), and reads Unicode text only after `GetClipboardSequenceNumber`
//! changes. The previous clipboard is restored after a short delay. The
//! translate panel is shown only after this returns. A miss stays a miss.
//! Diagnostics go to `%APPDATA%\app.tip.translate\logs\selection.log`.

#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
pub const ORIGIN_SELECTION: &str = "selection";
#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
pub const ORIGIN_CLIPBOARD: &str = "clipboard-fallback";

/// Text captured for the hotkey that just fired.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapturedSelection {
    pub text: String,
    pub origin: &'static str,
}

/// How long to wait for the hotkey's modifier keys to come up.
pub(crate) const MODIFIER_WAIT_MS: u64 = 400;
/// How long to wait for `GetClipboardSequenceNumber` to change after a copy.
pub(crate) const SEQUENCE_WAIT_MS: u64 = 600;
/// Poll step for the clipboard sequence and `OpenClipboard`.
pub(crate) const CLIPBOARD_POLL_MS: u64 = 12;
/// Pause after a successful copy so the target finishes writing, then restore.
pub(crate) const RESTORE_DELAY_MS: u64 = 40;

/// Copy chord tried for a zero-based attempt. The second try is Ctrl+Insert.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CopyChord {
    CtrlC,
    CtrlInsert,
}

impl CopyChord {
    fn label(self) -> &'static str {
        match self {
            Self::CtrlC => "ctrl+c",
            Self::CtrlInsert => "ctrl+insert",
        }
    }
}

pub(crate) fn chord_for_attempt(attempt: u32) -> Option<CopyChord> {
    match attempt {
        0 => Some(CopyChord::CtrlC),
        1 => Some(CopyChord::CtrlInsert),
        _ => None,
    }
}

/// `%APPDATA%\app.tip.translate\logs\selection.log` on Windows.
pub fn selection_log_file(appdata: &std::path::Path) -> std::path::PathBuf {
    appdata
        .join("app.tip.translate")
        .join("logs")
        .join("selection.log")
}

/// Howard Hinnant's `civil_from_days`. `0` is 1970-01-01.
pub(crate) fn civil_from_days(z: i64) -> (i32, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { y + 1 } else { y };
    (year as i32, month as u32, day as u32)
}

pub(crate) fn utc_stamp() -> String {
    let dur = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let secs = dur.as_secs();
    let (year, month, day) = civil_from_days((secs / 86_400) as i64);
    let tod = secs % 86_400;
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        tod / 3600,
        (tod % 3600) / 60,
        tod % 60,
        dur.subsec_millis()
    )
}

/// Remember the foreground window before any Tip window work. Windows only.
pub fn pin_selection_target() {
    #[cfg(target_os = "windows")]
    pin_foreground_windows();
}

/// Append one diagnostic line. Windows only; other platforms ignore it.
pub fn note_selection_log(message: &str) {
    #[cfg(target_os = "windows")]
    trace(message);
    #[cfg(not(target_os = "windows"))]
    {
        let _ = message;
    }
}

/// Read the current selection. Empty and errors are misses.
pub fn read_selection() -> Result<CapturedSelection, String> {
    #[cfg(target_os = "macos")]
    {
        return read_selection_macos();
    }
    #[cfg(target_os = "windows")]
    {
        return read_selection_windows();
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        Err("selection capture is not implemented".into())
    }
}

/// Kept for callers that only held a plain string.
/// The hotkey path restores the full pasteboard snapshot itself.
pub fn restore_clipboard(previous: Option<String>) -> Result<(), String> {
    let _ = previous;
    Ok(())
}

/// Current plain text, or empty when the clipboard holds a file or an image.
pub fn plain_text() -> String {
    #[cfg(target_os = "windows")]
    {
        return read_unicode_text().unwrap_or_default();
    }
    #[cfg(target_os = "macos")]
    {
        return plain_text_macos();
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        String::new()
    }
}

/// Changes when the user copies something else. The first value only marks a baseline.
pub fn change_token() -> u64 {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber;
        return unsafe { GetClipboardSequenceNumber() } as u64;
    }
    #[cfg(target_os = "macos")]
    {
        return pasteboard_change_count() as u64;
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        0
    }
}

/// Replace the clipboard with plain text. Used by screenshot OCR copy.
pub fn write_text(text: &str) -> Result<(), String> {
    if text.is_empty() {
        return Err("没有可复制的文字".into());
    }
    #[cfg(target_os = "windows")]
    {
        return write_unicode_text(text);
    }
    #[cfg(target_os = "macos")]
    {
        return write_text_macos(text);
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = text;
        Err("clipboard write is not implemented".into())
    }
}

/// AX text wins. Otherwise the copy fallback. Whitespace is a miss.
#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
pub(crate) fn choose_selection(
    ax: &str,
    copy: Result<String, String>,
) -> Result<CapturedSelection, String> {
    if !ax.trim().is_empty() {
        return Ok(CapturedSelection {
            text: ax.to_string(),
            origin: ORIGIN_SELECTION,
        });
    }
    match copy {
        Ok(text) if !text.trim().is_empty() => Ok(CapturedSelection {
            text,
            origin: ORIGIN_CLIPBOARD,
        }),
        Ok(_) => Err("复制回退读到空粘贴板 / copy fallback was empty".into()),
        Err(err) => Err(err),
    }
}

/// Ignore the clipboard unless the copy shortcut actually changed it.
#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
pub(crate) fn accept_copied_text(before: i64, after: i64, text: &str) -> Result<String, String> {
    if after == before {
        return Err("粘贴板没有变化，已忽略旧剪贴板 / clipboard unchanged after copy".into());
    }
    if text.trim().is_empty() {
        return Err("复制回退读到空粘贴板 / copy fallback was empty".into());
    }
    Ok(text.to_string())
}

/// Run the copy body, then always restore. Retry restore once.
#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
pub(crate) fn finish_copy<T>(
    previous: T,
    read: impl FnOnce() -> Result<String, String>,
    mut restore: impl FnMut(&T) -> Result<(), String>,
) -> Result<String, String> {
    let read = read();
    if let Err(err) = restore(&previous) {
        eprintln!("[tip] 剪贴板恢复失败，正在重试：{err}");
        eprintln!("[tip] pasteboard restore failed, retrying: {err}");
        if let Err(err) = restore(&previous) {
            eprintln!("[tip] 剪贴板恢复仍然失败：{err}");
            eprintln!("[tip] pasteboard restore still failed: {err}");
        }
    }
    match read {
        Ok(text) if !text.trim().is_empty() => Ok(text),
        Ok(_) => Err("复制回退读到空粘贴板 / copy fallback was empty".into()),
        Err(err) => Err(err),
    }
}

#[cfg(target_os = "macos")]
fn read_selection_macos() -> Result<CapturedSelection, String> {
    log_accessibility_once();
    let ax = selected_text_ax().unwrap_or_default();
    if !ax.trim().is_empty() {
        return choose_selection(&ax, Err("unused".into()));
    }
    eprintln!("[tip] AXSelectedText 为空，改走 Cmd+C / AXSelectedText empty, trying Cmd+C");
    choose_selection("", copy_fallback())
}

#[cfg(target_os = "macos")]
fn log_accessibility_once() {
    use std::sync::atomic::{AtomicBool, Ordering};

    static LOGGED: AtomicBool = AtomicBool::new(false);
    if ax_trusted() || LOGGED.swap(true, Ordering::Relaxed) {
        return;
    }
    eprintln!(
        "[tip] 辅助功能未授权。打开「系统设置 → 隐私与安全性 → 辅助功能」，勾选 Tip。开发时勾选 src-tauri/target/debug/tip，以及启动它的终端，然后重新运行 npm run tauri dev。"
    );
    eprintln!(
        "[tip] Accessibility is off. System Settings → Privacy & Security → Accessibility. Enable Tip (for `npm run tauri dev`, src-tauri/target/debug/tip and the launching terminal), then restart."
    );
}

#[cfg(target_os = "macos")]
fn copy_fallback() -> Result<String, String> {
    let previous = snapshot_pasteboard()?;
    let before = previous.change_count;
    finish_copy(
        previous,
        || {
            post_command_c()?;
            let after = wait_for_change(before);
            let text = read_pasteboard_text().unwrap_or_default();
            accept_copied_text(before, after, &text)
        },
        |previous| restore_pasteboard(previous),
    )
}

#[cfg(target_os = "macos")]
#[derive(Clone)]
struct PasteSnapshot {
    change_count: i64,
    items: Vec<Vec<(String, Vec<u8>)>>,
}

#[cfg(target_os = "macos")]
fn selected_text_ax() -> Result<String, String> {
    use core_foundation::base::{CFType, CFTypeRef, TCFType};
    use core_foundation::string::{CFString, CFStringRef};

    unsafe extern "C" {
        fn AXUIElementCreateSystemWide() -> CFTypeRef;
        fn AXUIElementCopyAttributeValue(
            element: CFTypeRef,
            attribute: CFStringRef,
            value: *mut CFTypeRef,
        ) -> i32;
    }

    fn copy_attr(element: CFTypeRef, name: &str) -> Result<CFType, String> {
        let attr = CFString::new(name);
        let mut value: CFTypeRef = std::ptr::null();
        let err = unsafe {
            AXUIElementCopyAttributeValue(element, attr.as_concrete_TypeRef(), &mut value)
        };
        if err != 0 || value.is_null() {
            return Err(format!("AX {name} 失败 ({err})"));
        }
        Ok(unsafe { CFType::wrap_under_create_rule(value) })
    }

    let system = unsafe { AXUIElementCreateSystemWide() };
    if system.is_null() {
        return Err("无法创建系统级辅助功能元素 / AXUIElementCreateSystemWide failed".into());
    }
    let system = unsafe { CFType::wrap_under_create_rule(system) };
    let app = copy_attr(system.as_CFTypeRef(), "AXFocusedApplication")?;
    let mut current = copy_attr(app.as_CFTypeRef(), "AXFocusedUIElement")?;
    for _ in 0..8 {
        if let Ok(value) = copy_attr(current.as_CFTypeRef(), "AXSelectedText") {
            if let Some(text) = value.downcast_into::<CFString>() {
                let text = text.to_string();
                if !text.trim().is_empty() {
                    return Ok(text);
                }
            }
        }
        match copy_attr(current.as_CFTypeRef(), "AXParent") {
            Ok(parent) => current = parent,
            Err(_) => break,
        }
    }
    Err("焦点元素没有 AXSelectedText / no AXSelectedText".into())
}

#[cfg(target_os = "macos")]
fn ax_trusted() -> bool {
    unsafe extern "C" {
        fn AXIsProcessTrusted() -> u8;
    }
    unsafe { AXIsProcessTrusted() != 0 }
}

/// Whether this process may read other apps' accessibility trees. Windows has
/// no equivalent gate, so the answer there is always yes.
pub(crate) fn accessibility_trusted() -> bool {
    #[cfg(target_os = "macos")]
    {
        ax_trusted()
    }
    #[cfg(not(target_os = "macos"))]
    {
        true
    }
}

/// Ask macOS to show its "Tip would like to control this computer" prompt,
/// which is also what puts Tip in the Accessibility list. Returns whether the
/// permission is on right now (the prompt is answered in System Settings).
#[cfg(target_os = "macos")]
pub(crate) fn prompt_accessibility() -> bool {
    use core_foundation::base::{CFType, TCFType};
    use core_foundation::boolean::CFBoolean;
    use core_foundation::dictionary::CFDictionary;
    use core_foundation::string::CFString;

    unsafe extern "C" {
        fn AXIsProcessTrustedWithOptions(options: core_foundation::base::CFTypeRef) -> u8;
    }

    let key = CFString::new("AXTrustedCheckOptionPrompt").as_CFType();
    let value = CFBoolean::true_value().as_CFType();
    let options = CFDictionary::from_CFType_pairs(&[(key, value)]);
    let trusted = unsafe { AXIsProcessTrustedWithOptions(options.as_CFTypeRef()) };
    trusted != 0
}

/// Open the Accessibility pane and put Tip in its list.
#[tauri::command]
pub fn open_accessibility_settings() -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        prompt_accessibility();
        std::process::Command::new("open")
            .arg("x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility")
            .spawn()
            .map_err(|err| err.to_string())?;
        Ok(())
    }
    #[cfg(not(target_os = "macos"))]
    {
        Err("辅助功能设置只在 macOS 上需要 / accessibility settings are macOS only".into())
    }
}

#[cfg(target_os = "macos")]
fn post_command_c() -> Result<(), String> {
    use std::thread;
    use std::time::Duration;

    use core_graphics::event::{CGEvent, CGEventFlags, CGEventTapLocation};
    use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};

    const KEY_C: u16 = 0x08;
    let source = CGEventSource::new(CGEventSourceStateID::HIDSystemState)
        .map_err(|_| "无法创建键盘事件 / CGEventSource".to_string())?;
    let down = CGEvent::new_keyboard_event(source.clone(), KEY_C, true)
        .map_err(|_| "无法发送 Cmd+C / CGEvent key down".to_string())?;
    down.set_flags(CGEventFlags::CGEventFlagCommand);
    let up = CGEvent::new_keyboard_event(source, KEY_C, false)
        .map_err(|_| "无法发送 Cmd+C / CGEvent key up".to_string())?;
    up.set_flags(CGEventFlags::CGEventFlagCommand);
    down.post(CGEventTapLocation::HID);
    thread::sleep(Duration::from_millis(12));
    up.post(CGEventTapLocation::HID);
    Ok(())
}

#[cfg(target_os = "macos")]
fn wait_for_change(before: i64) -> i64 {
    use std::thread;
    use std::time::{Duration, Instant};

    let start = Instant::now();
    loop {
        let now = pasteboard_change_count();
        if now != before || start.elapsed() >= Duration::from_millis(250) {
            return now;
        }
        thread::sleep(Duration::from_millis(15));
    }
}

#[cfg(target_os = "macos")]
fn with_pool<T>(body: impl FnOnce() -> T) -> T {
    use cocoa::base::nil;
    use cocoa::foundation::NSAutoreleasePool;

    let pool = unsafe { NSAutoreleasePool::new(nil) };
    let value = body();
    unsafe { pool.drain() };
    value
}

#[cfg(target_os = "macos")]
fn pasteboard() -> cocoa::base::id {
    use cocoa::appkit::NSPasteboard;
    use cocoa::base::nil;
    unsafe { NSPasteboard::generalPasteboard(nil) }
}

#[cfg(target_os = "macos")]
fn pasteboard_change_count() -> i64 {
    use cocoa::appkit::NSPasteboard;
    unsafe { pasteboard().changeCount() as i64 }
}

#[cfg(target_os = "macos")]
fn snapshot_pasteboard() -> Result<PasteSnapshot, String> {
    use cocoa::appkit::{NSPasteboard, NSPasteboardItem};
    use cocoa::base::id;
    use cocoa::foundation::{NSArray, NSData};

    with_pool(|| {
        let pb = pasteboard();
        if pb.is_null() {
            return Err("无法读取粘贴板 / general pasteboard missing".into());
        }
        let change_count = unsafe { pb.changeCount() as i64 };
        let list: id = unsafe { pb.pasteboardItems() };
        if list.is_null() {
            return Ok(PasteSnapshot {
                change_count,
                items: Vec::new(),
            });
        }
        let mut items = Vec::new();
        let item_count = unsafe { NSArray::count(list) };
        for index in 0..item_count {
            let item = unsafe { NSArray::objectAtIndex(list, index) };
            if item.is_null() {
                continue;
            }
            let types = unsafe { NSPasteboardItem::types(item) };
            if types.is_null() {
                items.push(Vec::new());
                continue;
            }
            let mut stored = Vec::new();
            let type_count = unsafe { NSArray::count(types) };
            for type_index in 0..type_count {
                let kind = unsafe { NSArray::objectAtIndex(types, type_index) };
                let Some(type_name) = ns_string(kind) else {
                    continue;
                };
                let data = unsafe { NSPasteboardItem::dataForType(item, kind) };
                if data.is_null() {
                    continue;
                }
                let len = unsafe { NSData::length(data) } as usize;
                let bytes = if len == 0 {
                    Vec::new()
                } else {
                    let ptr = unsafe { NSData::bytes(data) } as *const u8;
                    if ptr.is_null() {
                        continue;
                    }
                    unsafe { std::slice::from_raw_parts(ptr, len).to_vec() }
                };
                stored.push((type_name, bytes));
            }
            items.push(stored);
        }
        Ok(PasteSnapshot {
            change_count,
            items,
        })
    })
}

#[cfg(target_os = "macos")]
fn plain_text_macos() -> String {
    use cocoa::base::nil;
    use cocoa::foundation::NSString;
    use objc::{msg_send, sel, sel_impl};

    with_pool(|| {
        let pb = pasteboard();
        if pb.is_null() {
            return String::new();
        }
        let kind = unsafe { NSString::alloc(nil).init_str("public.utf8-plain-text") };
        let value: cocoa::base::id = unsafe { msg_send![pb, stringForType: kind] };
        let text = ns_string(value).unwrap_or_default();
        unsafe {
            let _: () = msg_send![kind, release];
        }
        text
    })
}

#[cfg(target_os = "macos")]
fn write_text_macos(text: &str) -> Result<(), String> {
    use cocoa::appkit::NSPasteboard;
    use cocoa::base::{NO, nil};
    use cocoa::foundation::NSString;
    use objc::{msg_send, sel, sel_impl};

    with_pool(|| {
        let pb = pasteboard();
        if pb.is_null() {
            return Err("无法写入粘贴板".into());
        }
        unsafe { pb.clearContents() };
        let value = unsafe { NSString::alloc(nil).init_str(text) };
        let kind = unsafe { NSString::alloc(nil).init_str("public.utf8-plain-text") };
        let ok = unsafe { pb.setString_forType(value, kind) };
        unsafe {
            let _: () = msg_send![kind, release];
            let _: () = msg_send![value, release];
        }
        if ok == NO {
            Err("无法写入粘贴板".into())
        } else {
            Ok(())
        }
    })
}

/// Replace the clipboard with an image: PNG, plus TIFF for apps that only
/// read the older type. Used by the screenshot editor.
#[cfg(target_os = "macos")]
pub fn write_png(png: &[u8]) -> Result<(), String> {
    use cocoa::appkit::NSPasteboard;
    use cocoa::base::{NO, id, nil};
    use cocoa::foundation::{NSData, NSString};
    use objc::{class, msg_send, sel, sel_impl};

    with_pool(|| {
        let pb = pasteboard();
        if pb.is_null() {
            return Err("无法写入粘贴板".into());
        }
        let data = unsafe {
            NSData::dataWithBytes_length_(
                nil,
                png.as_ptr().cast::<std::ffi::c_void>(),
                png.len() as cocoa::foundation::NSUInteger,
            )
        };
        let rep: id = unsafe { msg_send![class!(NSBitmapImageRep), imageRepWithData: data] };
        let tiff: id = if rep.is_null() {
            nil
        } else {
            unsafe { msg_send![rep, TIFFRepresentation] }
        };
        unsafe { pb.clearContents() };
        let png_kind = unsafe { NSString::alloc(nil).init_str("public.png") };
        let tiff_kind = unsafe { NSString::alloc(nil).init_str("public.tiff") };
        let ok = unsafe { pb.setData_forType(data, png_kind) };
        if !tiff.is_null() {
            unsafe { pb.setData_forType(tiff, tiff_kind) };
        }
        unsafe {
            let _: () = msg_send![png_kind, release];
            let _: () = msg_send![tiff_kind, release];
        }
        if ok == NO {
            Err("无法把图片写入粘贴板".into())
        } else {
            Ok(())
        }
    })
}

#[cfg(target_os = "macos")]
fn read_pasteboard_text() -> Result<String, String> {
    use cocoa::appkit::NSPasteboard;
    use cocoa::base::nil;
    use cocoa::foundation::NSString;
    use objc::{msg_send, sel, sel_impl};

    with_pool(|| {
        let pb = pasteboard();
        if pb.is_null() {
            return Err("无法读取粘贴板 / general pasteboard missing".into());
        }
        let kind = unsafe { NSString::alloc(nil).init_str("public.utf8-plain-text") };
        let value = unsafe { pb.stringForType(kind) };
        let text = ns_string(value).unwrap_or_default();
        unsafe {
            let _: () = msg_send![kind, release];
        }
        Ok(text)
    })
}

#[cfg(target_os = "macos")]
fn restore_pasteboard(previous: &PasteSnapshot) -> Result<(), String> {
    use cocoa::appkit::NSPasteboard;
    use cocoa::base::{YES, id, nil};
    use cocoa::foundation::{NSArray, NSData, NSString};
    use objc::{class, msg_send, sel, sel_impl};

    with_pool(|| {
        let pb = pasteboard();
        if pb.is_null() {
            return Err("无法恢复粘贴板 / general pasteboard missing".into());
        }
        unsafe { pb.clearContents() };
        if previous.items.iter().all(|item| item.is_empty()) {
            return Ok(());
        }
        let mut owned: Vec<id> = Vec::with_capacity(previous.items.len());
        for item in &previous.items {
            if item.is_empty() {
                continue;
            }
            let paste_item: id = unsafe { msg_send![class!(NSPasteboardItem), alloc] };
            let paste_item: id = unsafe { msg_send![paste_item, init] };
            if paste_item.is_null() {
                release_items(&owned);
                return Err("无法创建粘贴板项 / NSPasteboardItem".into());
            }
            for (type_name, bytes) in item {
                let kind = unsafe { NSString::alloc(nil).init_str(type_name) };
                let data = unsafe {
                    NSData::dataWithBytes_length_(
                        nil,
                        bytes.as_ptr().cast::<std::ffi::c_void>(),
                        bytes.len() as cocoa::foundation::NSUInteger,
                    )
                };
                let wrote: cocoa::base::BOOL =
                    unsafe { msg_send![paste_item, setData: data forType: kind] };
                unsafe {
                    let _: () = msg_send![kind, release];
                }
                if wrote != YES && !bytes.is_empty() {
                    unsafe {
                        let _: () = msg_send![paste_item, release];
                    }
                    release_items(&owned);
                    return Err(format!("无法写回粘贴板类型 {type_name}"));
                }
            }
            owned.push(paste_item);
        }
        if owned.is_empty() {
            return Ok(());
        }
        let array = unsafe { NSArray::arrayWithObjects(nil, &owned) };
        let wrote = unsafe { pb.writeObjects(array) };
        for item in owned {
            unsafe {
                let _: () = msg_send![item, release];
            }
        }
        if wrote != YES {
            return Err("writeObjects 失败 / pasteboard write failed".into());
        }
        Ok(())
    })
}

#[cfg(target_os = "macos")]
fn release_items(items: &[cocoa::base::id]) {
    use objc::{msg_send, sel, sel_impl};

    for item in items {
        unsafe {
            let _: () = msg_send![*item, release];
        }
    }
}

#[cfg(target_os = "macos")]
fn ns_string(value: cocoa::base::id) -> Option<String> {
    use std::ffi::CStr;

    use cocoa::foundation::NSString;

    if value.is_null() {
        return None;
    }
    let ptr = unsafe { value.UTF8String() };
    if ptr.is_null() {
        return None;
    }
    Some(
        unsafe { CStr::from_ptr(ptr) }
            .to_string_lossy()
            .into_owned(),
    )
}

/// UI Automation first. A miss falls through to the clipboard copy.
#[cfg(target_os = "windows")]
fn read_selection_windows() -> Result<CapturedSelection, String> {
    let started = std::time::Instant::now();
    trace("begin selection");
    match try_uia() {
        Some(text) => {
            trace(&format!(
                "path=uia result=ok total_ms={} {}",
                started.elapsed().as_millis(),
                preview(&text)
            ));
            return choose_selection(&text, Err("unused".into()));
        }
        None => trace("uia empty, path=clipboard"),
    }
    match copy_fallback_windows() {
        Ok(text) => {
            trace(&format!(
                "path=clipboard result=ok total_ms={} {}",
                started.elapsed().as_millis(),
                preview(&text)
            ));
            choose_selection("", Ok(text))
        }
        Err(err) => {
            trace(&format!(
                "path=clipboard result=miss total_ms={} reason={err}",
                started.elapsed().as_millis()
            ));
            Err(err)
        }
    }
}

#[cfg(target_os = "windows")]
fn copy_fallback_windows() -> Result<String, String> {
    let foreground = pinned_or_current();
    restore_foreground(foreground);
    prepare_modifiers()?;
    restore_foreground(foreground);
    let previous = snapshot_clipboard()?;
    let before = previous.sequence;
    trace(&format!(
        "clipboard snapshot seq={before} formats={}",
        previous.formats.len()
    ));
    finish_copy(
        previous,
        || copy_until_changed(before, foreground),
        |previous| {
            std::thread::sleep(std::time::Duration::from_millis(RESTORE_DELAY_MS));
            restore_clipboard_snapshot(previous)
        },
    )
}

#[cfg(target_os = "windows")]
fn copy_until_changed(before: u32, foreground: usize) -> Result<String, String> {
    let mut last = "粘贴板没有变化，已忽略旧剪贴板 / clipboard unchanged after copy".to_string();
    for attempt in 0..2 {
        let Some(chord) = chord_for_attempt(attempt) else {
            break;
        };
        restore_foreground(foreground);
        let started = std::time::Instant::now();
        if let Err(err) = send_chord(chord) {
            last = err;
            trace(&format!(
                "attempt {} chord={} send failed: {last}",
                attempt + 1,
                chord.label()
            ));
            continue;
        }
        let after = wait_for_sequence(before);
        trace(&format!(
            "attempt {} chord={} seq {before}->{after} wait_ms={}",
            attempt + 1,
            chord.label(),
            started.elapsed().as_millis()
        ));
        if after != before {
            return read_settled_text(before);
        }
        last = format!(
            "粘贴板没有变化，已忽略旧剪贴板 / clipboard unchanged after {}",
            chord.label()
        );
    }
    Err(last)
}

#[cfg(target_os = "windows")]
fn read_settled_text(before: u32) -> Result<String, String> {
    let mut after = before;
    let mut text = String::new();
    for _ in 0..4 {
        std::thread::sleep(std::time::Duration::from_millis(RESTORE_DELAY_MS));
        after = unsafe { windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber() };
        text = read_unicode_text().unwrap_or_default();
        if !text.trim().is_empty() {
            break;
        }
    }
    let result = accept_copied_text(i64::from(before), i64::from(after), &text);
    match &result {
        Ok(text) => trace(&format!("clipboard accepted {}", preview(text))),
        Err(err) => trace(&format!("clipboard rejected: {err}")),
    }
    result
}

#[cfg(target_os = "windows")]
struct ClipSnapshot {
    sequence: u32,
    formats: Vec<(u32, Vec<u8>)>,
}

#[cfg(target_os = "windows")]
fn snapshot_clipboard() -> Result<ClipSnapshot, String> {
    use windows_sys::Win32::System::DataExchange::{
        EnumClipboardFormats, GetClipboardData, GetClipboardSequenceNumber,
    };
    use windows_sys::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};

    let _guard = open_clipboard()?;
    let sequence = unsafe { GetClipboardSequenceNumber() };
    let mut formats = Vec::new();
    let mut format = 0u32;
    let mut total = 0usize;
    loop {
        format = unsafe { EnumClipboardFormats(format) };
        if format == 0 {
            break;
        }
        // Bitmaps and metafiles are not HGLOBAL blobs.
        if matches!(format, 2 | 3 | 9 | 14) {
            continue;
        }
        let handle = unsafe { GetClipboardData(format) };
        if handle.is_null() {
            continue;
        }
        let size = unsafe { GlobalSize(handle) };
        if size == 0 || size > 8 * 1024 * 1024 || total.saturating_add(size) > 16 * 1024 * 1024 {
            eprintln!("[tip] 跳过过大或无法复制的剪贴板格式 {format}");
            continue;
        }
        let ptr = unsafe { GlobalLock(handle) };
        if ptr.is_null() {
            continue;
        }
        let bytes = unsafe { std::slice::from_raw_parts(ptr.cast::<u8>(), size) }.to_vec();
        unsafe {
            GlobalUnlock(handle);
        }
        total += bytes.len();
        formats.push((format, bytes));
    }
    Ok(ClipSnapshot { sequence, formats })
}

#[cfg(target_os = "windows")]
fn write_unicode_text(text: &str) -> Result<(), String> {
    use windows_sys::Win32::System::DataExchange::{EmptyClipboard, SetClipboardData};
    use windows_sys::Win32::System::Memory::{
        GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock,
    };

    let _guard = open_clipboard()?;
    if unsafe { EmptyClipboard() } == 0 {
        return Err("无法清空剪贴板".into());
    }
    let mut units: Vec<u16> = text.encode_utf16().collect();
    units.push(0);
    let bytes = units.len() * 2;
    let memory = unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes) };
    if memory.is_null() {
        return Err("无法为剪贴板分配内存".into());
    }
    let ptr = unsafe { GlobalLock(memory) };
    if ptr.is_null() {
        return Err("无法锁定剪贴板内存".into());
    }
    unsafe {
        std::ptr::copy_nonoverlapping(units.as_ptr(), ptr.cast::<u16>(), units.len());
        GlobalUnlock(memory);
    }
    let wrote = unsafe { SetClipboardData(13, memory) };
    if wrote.is_null() {
        return Err("无法写入剪贴板".into());
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn read_unicode_text() -> Result<String, String> {
    use windows_sys::Win32::System::DataExchange::GetClipboardData;
    use windows_sys::Win32::System::Memory::{GlobalLock, GlobalUnlock};

    const CF_UNICODETEXT: u32 = 13;
    let _guard = open_clipboard()?;
    let handle = unsafe { GetClipboardData(CF_UNICODETEXT) };
    if handle.is_null() {
        return Ok(String::new());
    }
    let ptr = unsafe { GlobalLock(handle) }.cast::<u16>();
    if ptr.is_null() {
        return Ok(String::new());
    }
    let mut len = 0usize;
    while unsafe { *ptr.add(len) } != 0 {
        len += 1;
        if len > 1_000_000 {
            break;
        }
    }
    let text = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(ptr, len) });
    unsafe {
        GlobalUnlock(handle);
    }
    Ok(text)
}

#[cfg(target_os = "windows")]
fn restore_clipboard_snapshot(previous: &ClipSnapshot) -> Result<(), String> {
    use windows_sys::Win32::System::DataExchange::EmptyClipboard;

    let _guard = open_clipboard()?;
    if unsafe { EmptyClipboard() } == 0 {
        return Err("无法清空剪贴板 / EmptyClipboard failed".into());
    }
    let mut text_error = None;
    for (format, bytes) in &previous.formats {
        if bytes.is_empty() {
            continue;
        }
        if let Err(err) = put_clipboard_format(*format, bytes) {
            if is_text_format(*format) {
                text_error = Some(err);
            } else {
                trace(&format!("restore skipped format {format}: {err}"));
            }
        }
    }
    if let Some(err) = text_error {
        trace(&format!("clipboard restore failed: {err}"));
        return Err(err);
    }
    trace("clipboard restore ok");
    Ok(())
}

#[cfg(target_os = "windows")]
fn is_text_format(format: u32) -> bool {
    matches!(format, 1 | 7 | 13)
}

#[cfg(target_os = "windows")]
fn put_clipboard_format(format: u32, bytes: &[u8]) -> Result<(), String> {
    use windows_sys::Win32::Foundation::GlobalFree;
    use windows_sys::Win32::System::DataExchange::SetClipboardData;
    use windows_sys::Win32::System::Memory::{
        GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock,
    };

    let memory = unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes.len()) };
    if memory.is_null() {
        return Err(format!("无法为剪贴板格式 {format} 分配内存"));
    }
    let ptr = unsafe { GlobalLock(memory) };
    if ptr.is_null() {
        unsafe {
            GlobalFree(memory);
        }
        return Err(format!("无法锁定剪贴板格式 {format}"));
    }
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr.cast::<u8>(), bytes.len());
        GlobalUnlock(memory);
    }
    let wrote = unsafe { SetClipboardData(format, memory) };
    if wrote.is_null() {
        unsafe {
            GlobalFree(memory);
        }
        return Err(format!("无法写回剪贴板格式 {format}"));
    }
    Ok(())
}

#[cfg(target_os = "windows")]
struct ClipboardGuard;

#[cfg(target_os = "windows")]
impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        use windows_sys::Win32::System::DataExchange::CloseClipboard;
        unsafe {
            CloseClipboard();
        }
    }
}

#[cfg(target_os = "windows")]
fn open_clipboard() -> Result<ClipboardGuard, String> {
    use windows_sys::Win32::System::DataExchange::OpenClipboard;

    for attempt in 0..40 {
        if unsafe { OpenClipboard(std::ptr::null_mut()) } != 0 {
            if attempt > 0 {
                trace(&format!("OpenClipboard ok after {attempt} retries"));
            }
            return Ok(ClipboardGuard);
        }
        std::thread::sleep(std::time::Duration::from_millis(CLIPBOARD_POLL_MS));
    }
    Err("无法打开剪贴板 / OpenClipboard failed".into())
}

#[cfg(target_os = "windows")]
fn wait_for_sequence(before: u32) -> u32 {
    use std::time::{Duration, Instant};

    use windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber;

    let start = Instant::now();
    loop {
        let now = unsafe { GetClipboardSequenceNumber() };
        if now != before || start.elapsed() >= Duration::from_millis(SEQUENCE_WAIT_MS) {
            return now;
        }
        std::thread::sleep(Duration::from_millis(CLIPBOARD_POLL_MS));
    }
}

#[cfg(target_os = "windows")]
fn prepare_modifiers() -> Result<(), String> {
    use std::time::{Duration, Instant};

    let start = Instant::now();
    loop {
        let down = modifiers_to_release();
        if down.is_empty() {
            trace(&format!(
                "modifiers released physically in {}ms",
                start.elapsed().as_millis()
            ));
            return Ok(());
        }
        if start.elapsed() >= Duration::from_millis(MODIFIER_WAIT_MS) {
            let names = down
                .iter()
                .map(|vk| modifier_name(*vk))
                .collect::<Vec<_>>()
                .join(",");
            trace(&format!(
                "modifiers still down after {}ms ({names}), sending key-up",
                start.elapsed().as_millis()
            ));
            let inputs: Vec<_> = down.iter().copied().map(|vk| key_scan(vk, true)).collect();
            send_inputs(&inputs)?;
            std::thread::sleep(Duration::from_millis(20));
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[cfg(target_os = "windows")]
fn modifiers_to_release() -> Vec<u16> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        VK_CONTROL, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU, VK_RCONTROL, VK_RMENU,
        VK_RSHIFT, VK_RWIN, VK_SHIFT,
    };

    let mut keys = Vec::new();
    for (generic, left, right) in [
        (VK_SHIFT, VK_LSHIFT, VK_RSHIFT),
        (VK_MENU, VK_LMENU, VK_RMENU),
        (VK_CONTROL, VK_LCONTROL, VK_RCONTROL),
    ] {
        let left_down = key_down(left);
        let right_down = key_down(right);
        if left_down {
            keys.push(left);
        }
        if right_down {
            keys.push(right);
        }
        if !left_down && !right_down && key_down(generic) {
            keys.push(generic);
        }
    }
    if key_down(VK_LWIN) {
        keys.push(VK_LWIN);
    }
    if key_down(VK_RWIN) {
        keys.push(VK_RWIN);
    }
    keys
}

#[cfg(target_os = "windows")]
fn key_down(vk: u16) -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    let state = unsafe { GetAsyncKeyState(i32::from(vk)) };
    state < 0
}

#[cfg(target_os = "windows")]
fn modifier_name(vk: u16) -> &'static str {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        VK_CONTROL, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU, VK_RCONTROL, VK_RMENU,
        VK_RSHIFT, VK_RWIN, VK_SHIFT,
    };
    match vk {
        VK_LSHIFT => "LSHIFT",
        VK_RSHIFT => "RSHIFT",
        VK_SHIFT => "SHIFT",
        VK_LCONTROL => "LCONTROL",
        VK_RCONTROL => "RCONTROL",
        VK_CONTROL => "CONTROL",
        VK_LMENU => "LMENU",
        VK_RMENU => "RMENU",
        VK_MENU => "MENU",
        VK_LWIN => "LWIN",
        VK_RWIN => "RWIN",
        _ => "KEY",
    }
}

#[cfg(target_os = "windows")]
fn send_chord(chord: CopyChord) -> Result<(), String> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_C, VK_INSERT, VK_LCONTROL};

    let second = match chord {
        CopyChord::CtrlC => VK_C,
        CopyChord::CtrlInsert => VK_INSERT,
    };
    send_inputs(&[
        key_scan(VK_LCONTROL, false),
        key_scan(second, false),
        key_scan(second, true),
        key_scan(VK_LCONTROL, true),
    ])
}

#[cfg(target_os = "windows")]
fn key_scan(vk: u16, up: bool) -> windows_sys::Win32::UI::Input::KeyboardAndMouse::INPUT {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP,
        KEYEVENTF_SCANCODE, MAPVK_VK_TO_VSC, MapVirtualKeyW,
    };

    let mut scan = unsafe { MapVirtualKeyW(u32::from(vk), MAPVK_VK_TO_VSC) } as u16;
    if scan == 0 {
        scan = fallback_scan(vk);
    }
    let mut flags = KEYEVENTF_SCANCODE;
    if is_extended(vk) {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    if up {
        flags |= KEYEVENTF_KEYUP;
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

#[cfg(target_os = "windows")]
fn fallback_scan(vk: u16) -> u16 {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        VK_C, VK_CONTROL, VK_INSERT, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU,
        VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT,
    };
    match vk {
        VK_CONTROL | VK_LCONTROL | VK_RCONTROL => 0x1D,
        VK_SHIFT | VK_LSHIFT => 0x2A,
        VK_RSHIFT => 0x36,
        VK_MENU | VK_LMENU | VK_RMENU => 0x38,
        VK_LWIN => 0x5B,
        VK_RWIN => 0x5C,
        VK_INSERT => 0x52,
        VK_C => 0x2E,
        _ => 0,
    }
}

#[cfg(target_os = "windows")]
fn is_extended(vk: u16) -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        VK_INSERT, VK_LWIN, VK_RCONTROL, VK_RMENU, VK_RWIN,
    };
    matches!(vk, VK_RCONTROL | VK_RMENU | VK_LWIN | VK_RWIN | VK_INSERT)
}

#[cfg(target_os = "windows")]
fn send_inputs(
    inputs: &[windows_sys::Win32::UI::Input::KeyboardAndMouse::INPUT],
) -> Result<(), String> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::SendInput;

    if inputs.is_empty() {
        return Ok(());
    }
    let sent = unsafe {
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            std::mem::size_of_val(&inputs[0]) as i32,
        )
    };
    if sent != inputs.len() as u32 {
        return Err(format!(
            "SendInput 只发出了 {sent}/{} 个按键事件",
            inputs.len()
        ));
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn try_uia() -> Option<String> {
    let (tx, rx) = std::sync::mpsc::channel();
    if std::thread::Builder::new()
        .name("tip-uia".into())
        .spawn(move || {
            let _ = tx.send(uia_selected_text());
        })
        .is_err()
    {
        trace("uia thread failed");
        return None;
    }
    match rx.recv_timeout(std::time::Duration::from_millis(180)) {
        Ok(Ok(text)) if !text.trim().is_empty() => Some(text),
        Ok(Ok(_)) => {
            trace("uia selection empty");
            None
        }
        Ok(Err(err)) => {
            trace(&format!("uia miss: {err}"));
            None
        }
        Err(_) => {
            trace("uia timeout 180ms");
            None
        }
    }
}

#[cfg(target_os = "windows")]
fn uia_selected_text() -> Result<String, String> {
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
        CoUninitialize,
    };
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationTextPattern, UIA_TextPatternId,
    };

    let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    if hr.is_err() {
        return Err(format!("uia com: {hr}"));
    }
    struct ComGuard;
    impl Drop for ComGuard {
        fn drop(&mut self) {
            unsafe { CoUninitialize() };
        }
    }
    let _com = ComGuard;

    let automation: IUIAutomation =
        unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }
            .map_err(|err| format!("uia create: {err}"))?;
    let element =
        unsafe { automation.GetFocusedElement() }.map_err(|err| format!("uia focus: {err}"))?;
    let pattern: IUIAutomationTextPattern =
        unsafe { element.GetCurrentPatternAs(UIA_TextPatternId) }
            .map_err(|err| format!("uia text pattern: {err}"))?;
    let ranges =
        unsafe { pattern.GetSelection() }.map_err(|err| format!("uia selection: {err}"))?;
    let count = unsafe { ranges.Length() }.map_err(|err| format!("uia length: {err}"))?;
    let mut text = String::new();
    for index in 0..count {
        let range =
            unsafe { ranges.GetElement(index) }.map_err(|err| format!("uia range: {err}"))?;
        let chunk = unsafe { range.GetText(-1) }.map_err(|err| format!("uia text: {err}"))?;
        text.push_str(&chunk.to_string());
    }
    Ok(text)
}

#[cfg(target_os = "windows")]
std::thread_local! {
    static PINNED_FOREGROUND: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(target_os = "windows")]
fn pin_foreground_windows() {
    let hwnd = current_foreground();
    PINNED_FOREGROUND.set(hwnd);
    trace(&format!("pin foreground {}", foreground_label(hwnd)));
}

#[cfg(target_os = "windows")]
fn pinned_or_current() -> usize {
    let pinned = PINNED_FOREGROUND.get();
    if pinned == 0 {
        current_foreground()
    } else {
        pinned
    }
}

#[cfg(target_os = "windows")]
fn current_foreground() -> usize {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
    unsafe { GetForegroundWindow() as usize }
}

#[cfg(target_os = "windows")]
fn restore_foreground(target: usize) {
    use windows_sys::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowThreadProcessId, SetForegroundWindow,
    };

    if target == 0 {
        return;
    }
    let now = unsafe { GetForegroundWindow() };
    if now as usize == target {
        return;
    }
    trace(&format!(
        "foreground changed to {}, restoring {}",
        foreground_label(now as usize),
        foreground_label(target)
    ));
    let hwnd = target as *mut core::ffi::c_void;
    let current_thread = unsafe { GetCurrentThreadId() };
    let target_thread = unsafe { GetWindowThreadProcessId(hwnd, std::ptr::null_mut()) };
    let fg_thread = unsafe { GetWindowThreadProcessId(now, std::ptr::null_mut()) };
    unsafe {
        if fg_thread != 0 {
            AttachThreadInput(current_thread, fg_thread, 1);
        }
        if target_thread != 0 && target_thread != fg_thread {
            AttachThreadInput(current_thread, target_thread, 1);
        }
        SetForegroundWindow(hwnd);
        if target_thread != 0 && target_thread != fg_thread {
            AttachThreadInput(current_thread, target_thread, 0);
        }
        if fg_thread != 0 {
            AttachThreadInput(current_thread, fg_thread, 0);
        }
    }
}

#[cfg(target_os = "windows")]
fn foreground_label(hwnd: usize) -> String {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowTextW;

    if hwnd == 0 {
        return "none".into();
    }
    let mut buf = [0u16; 128];
    let len = unsafe {
        GetWindowTextW(
            hwnd as *mut core::ffi::c_void,
            buf.as_mut_ptr(),
            buf.len() as i32,
        )
    };
    if len <= 0 {
        return format!("{hwnd:#x}");
    }
    let title = String::from_utf16_lossy(&buf[..len as usize]);
    format!("{hwnd:#x} {title}")
}

#[cfg(target_os = "windows")]
fn preview(text: &str) -> String {
    let flat: String = text
        .chars()
        .take(40)
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect();
    format!("chars={} preview={flat:?}", text.chars().count())
}

#[cfg(target_os = "windows")]
fn trace(message: &str) {
    use std::fs::OpenOptions;
    use std::io::Write;

    eprintln!("[tip] {message}");
    let Ok(appdata) = std::env::var("APPDATA") else {
        return;
    };
    let path = selection_log_file(std::path::Path::new(&appdata));
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(meta) = std::fs::metadata(&path) {
        if meta.len() > 1_000_000 {
            let rotated = path.with_extension("log.1");
            let _ = std::fs::rename(&path, rotated);
        }
    }
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(file, "{} {message}", utc_stamp());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_is_not_a_fake_string() {
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            let err = read_selection().unwrap_err();
            assert!(!err.is_empty());
            assert!(!err.to_lowercase().contains("quick brown fox"));
        }
        #[cfg(target_os = "macos")]
        {
            let err = choose_selection("", Err("miss".into())).unwrap_err();
            assert!(!err.to_lowercase().contains("quick brown fox"));
        }
    }

    #[test]
    fn ax_hit_does_not_use_stale_clipboard() {
        let got =
            choose_selection("from the page", Err("clipboard must not be read".into())).unwrap();
        assert_eq!(got.text, "from the page");
        assert_eq!(got.origin, ORIGIN_SELECTION);
        assert!(!got.text.contains("clipboard"));
    }

    #[test]
    fn empty_ax_uses_copy_fallback() {
        let got = choose_selection("  ", Ok("copied selection".into())).unwrap();
        assert_eq!(got.text, "copied selection");
        assert_eq!(got.origin, ORIGIN_CLIPBOARD);
    }

    #[test]
    fn empty_ax_and_empty_copy_is_a_miss() {
        let err = choose_selection("", Ok("   ".into())).unwrap_err();
        assert!(!err.contains("quick brown fox"));
        let err = choose_selection("", Err("nope".into())).unwrap_err();
        assert_eq!(err, "nope");
    }

    #[test]
    fn unchanged_pasteboard_is_not_the_selection() {
        let stale = "yesterday's clipboard";
        let err = accept_copied_text(4, 4, stale).unwrap_err();
        assert!(!err.contains(stale));
        assert!(!err.contains("yesterday"));
    }

    #[test]
    fn changed_pasteboard_returns_only_the_new_text() {
        assert_eq!(
            accept_copied_text(4, 5, "just selected").unwrap(),
            "just selected"
        );
    }

    #[test]
    fn restore_runs_when_the_copy_fails() {
        let mut calls = 0;
        let err = finish_copy(
            "OLD CLIPBOARD",
            || Err("copy failed".into()),
            |_| {
                calls += 1;
                Ok(())
            },
        )
        .unwrap_err();
        assert_eq!(calls, 1);
        assert_eq!(err, "copy failed");
        assert!(!err.contains("OLD CLIPBOARD"));
    }

    #[test]
    fn restore_runs_when_the_copy_is_empty() {
        let mut calls = 0;
        let err = finish_copy(
            "OLD CLIPBOARD",
            || Ok("  ".into()),
            |_| {
                calls += 1;
                Ok(())
            },
        )
        .unwrap_err();
        assert_eq!(calls, 1);
        assert!(!err.contains("OLD CLIPBOARD"));
    }

    #[test]
    fn restore_retries_once_then_keeps_the_selection() {
        let mut calls = 0;
        let text = finish_copy(
            "OLD",
            || Ok("selected now".into()),
            |_| {
                calls += 1;
                if calls == 1 {
                    Err("busy".into())
                } else {
                    Ok(())
                }
            },
        )
        .unwrap();
        assert_eq!(calls, 2);
        assert_eq!(text, "selected now");
    }

    #[test]
    fn clipboard_copy_retries_once_with_ctrl_insert() {
        assert_eq!(chord_for_attempt(0), Some(CopyChord::CtrlC));
        assert_eq!(chord_for_attempt(1), Some(CopyChord::CtrlInsert));
        assert_eq!(chord_for_attempt(2), None);
        assert_eq!(CopyChord::CtrlC.label(), "ctrl+c");
        assert_eq!(CopyChord::CtrlInsert.label(), "ctrl+insert");
    }

    #[test]
    fn selection_log_is_under_the_app_data_directory() {
        let path = selection_log_file(std::path::Path::new("appdata"));
        let parts: Vec<_> = path
            .components()
            .map(|part| part.as_os_str().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            parts,
            ["appdata", "app.tip.translate", "logs", "selection.log"]
        );
    }

    #[test]
    fn utc_stamp_is_iso() {
        let stamp = utc_stamp();
        assert!(stamp.ends_with('Z'));
        assert_eq!(stamp.len(), "2026-10-24T08:34:12.123Z".len());
    }

    #[test]
    fn copy_waits_are_long_enough_for_electron() {
        assert_eq!(MODIFIER_WAIT_MS, 400);
        assert_eq!(SEQUENCE_WAIT_MS, 600);
        assert!((10..=15).contains(&CLIPBOARD_POLL_MS));
        assert!(RESTORE_DELAY_MS >= 30);
    }

    #[test]
    fn civil_day_zero_is_the_unix_epoch() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(1), (1970, 1, 2));
    }
}
