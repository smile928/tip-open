//! Runtime check that this binary is the one we signed.
//!
//! Piracy protection has to be cheap and honest: the client can always be
//! patched, so this only raises the effort. A binary that fails the check
//! keeps working, but the cloud features stop, because those are the ones a
//! crack would want.
//!
//! Only official builds enable this. CI passes `TIP_OFFICIAL_BUILD=1`; a build
//! from source (including any fork) leaves it out, so nothing is gated and the
//! debugger block is not installed. That is deliberate: the AGPL requires that
//! people who receive the program can run their own modified copy.
//!
//! macOS: the bundle must satisfy
//! `identifier "app.tip.translate" and certificate leaf = H"094357…"`
//! (our self-signed root). A re-signed or patched build fails it.
//!
//! Windows: the installer is not signed yet, so the check reports `Unknown`
//! and nothing is gated there.

use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Integrity {
    /// Signed by our certificate and unmodified.
    Verified,
    /// Signed by someone else, or modified after signing.
    Modified,
    /// Not a bundled build (development), or the platform cannot tell.
    Unknown,
}

static TAMPERED: AtomicBool = AtomicBool::new(false);

/// Compile-time switch: the signature gate exists only in builds CI marks as
/// official. Everyone else can build and run a modified copy.
const OFFICIAL_BUILD: bool = matches!(option_env!("TIP_OFFICIAL_BUILD"), Some("1"));

/// Whether the running build failed its signature check.
pub fn tampered() -> bool {
    TAMPERED.load(Ordering::SeqCst)
}

/// Verify at startup and keep the result. Development and source builds are
/// skipped: they have no official bundle to verify, and debugging them is a
/// normal thing to do.
pub fn install<R: tauri::Runtime>(app: &tauri::AppHandle<R>) {
    if cfg!(debug_assertions) || !OFFICIAL_BUILD {
        return;
    }
    let _ = app;
    #[cfg(target_os = "macos")]
    deny_debugger();
    match verify() {
        Integrity::Modified => {
            TAMPERED.store(true, Ordering::SeqCst);
            eprintln!("[tip] 应用签名校验失败：程序已被修改，停止运行");
            #[cfg(target_os = "macos")]
            refuse_to_run();
            #[cfg(not(target_os = "macos"))]
            {
                let _ = app;
                crate::window::show_toast(app, "应用被修改，已停用", None);
            }
        }
        Integrity::Verified => {}
        Integrity::Unknown => {}
    }
}

pub fn verify() -> Integrity {
    #[cfg(target_os = "macos")]
    {
        mac::verify()
    }
    #[cfg(not(target_os = "macos"))]
    {
        Integrity::Unknown
    }
}

/// Refuse to run at all. A crack that wants to ship has to patch this call
/// out, and the check behind it, which is the point of the exercise.
#[cfg(target_os = "macos")]
fn refuse_to_run() {
    use cocoa::base::{YES, id, nil};
    use cocoa::foundation::NSString;
    use objc::{class, msg_send, sel, sel_impl};

    unsafe {
        let alert: id = msg_send![class!(NSAlert), new];
        let title = NSString::alloc(nil).init_str("Tip 已被修改");
        let body = NSString::alloc(nil).init_str(
            "这份 Tip 不是官方签名版本，所有功能已停用。\n\
             请从官方发布页重新下载安装。",
        );
        let button = NSString::alloc(nil).init_str("退出");
        let _: () = msg_send![alert, setMessageText: title];
        let _: () = msg_send![alert, setInformativeText: body];
        let _: id = msg_send![alert, addButtonWithTitle: button];
        let app: id = msg_send![class!(NSApplication), sharedApplication];
        let _: () = msg_send![app, activateIgnoringOtherApps: YES];
        let _: isize = msg_send![alert, runModal];
        let _: () = msg_send![title, release];
        let _: () = msg_send![body, release];
        let _: () = msg_send![button, release];
        let _: () = msg_send![alert, release];
    }
    std::process::exit(1);
}

/// Refuse to be traced. Only a speed bump, but a cheap one.
#[cfg(target_os = "macos")]
fn deny_debugger() {
    use std::ffi::c_void;

    const PT_DENY_ATTACH: i32 = 31;
    unsafe extern "C" {
        fn ptrace(request: i32, pid: i32, addr: *mut c_void, data: *mut c_void) -> i32;
    }
    // Fails harmlessly when a debugger is already attached.
    unsafe {
        ptrace(PT_DENY_ATTACH, 0, std::ptr::null_mut(), std::ptr::null_mut());
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use core_foundation::base::{CFType, CFTypeRef, TCFType};
    use core_foundation::string::CFString;
    use core_foundation::url::CFURL;

    use super::Integrity;

    /// The signing certificate we ship with (SHA-1 of the leaf, upper case).
    const REQUIREMENT: &str = concat!(
        "identifier \"app.tip.translate\"",
        " and certificate leaf = H\"094357B8304EE4DC200799D349EBCED0249E82C2\""
    );

    #[link(name = "Security", kind = "framework")]
    unsafe extern "C" {
        fn SecStaticCodeCreateWithPath(
            path: CFTypeRef,
            flags: u32,
            code: *mut CFTypeRef,
        ) -> i32;
        fn SecRequirementCreateWithString(
            text: CFTypeRef,
            flags: u32,
            requirement: *mut CFTypeRef,
        ) -> i32;
        fn SecStaticCodeCheckValidity(
            code: CFTypeRef,
            flags: u32,
            requirement: CFTypeRef,
        ) -> i32;
    }

    pub fn verify() -> Integrity {
        let Ok(exe) = std::env::current_exe() else {
            return Integrity::Unknown;
        };
        let Some(bundle) = exe
            .ancestors()
            .find(|path| path.extension().is_some_and(|ext| ext == "app"))
        else {
            // A development binary lives outside any .app.
            return Integrity::Unknown;
        };
        let Some(url) = CFURL::from_path(bundle, true) else {
            return Integrity::Unknown;
        };
        unsafe {
            let mut code: CFTypeRef = std::ptr::null();
            if SecStaticCodeCreateWithPath(url.as_CFTypeRef(), 0, &mut code) != 0 || code.is_null() {
                return Integrity::Unknown;
            }
            let code = CFType::wrap_under_create_rule(code);

            let text = CFString::new(REQUIREMENT);
            let mut requirement: CFTypeRef = std::ptr::null();
            let has_requirement =
                SecRequirementCreateWithString(text.as_CFTypeRef(), 0, &mut requirement) == 0
                    && !requirement.is_null();

            let requirement_ref = if has_requirement {
                let requirement = CFType::wrap_under_create_rule(requirement);
                let status = SecStaticCodeCheckValidity(code.as_CFTypeRef(), 0, requirement.as_CFTypeRef());
                return if status == 0 { Integrity::Verified } else { Integrity::Modified };
            } else {
                std::ptr::null()
            };
            let status = SecStaticCodeCheckValidity(code.as_CFTypeRef(), 0, requirement_ref);
            if status == 0 {
                Integrity::Verified
            } else {
                Integrity::Modified
            }
        }
    }
}
