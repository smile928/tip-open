//! Mouse-chord triggers for 超级快捷键, such as Ctrl+left click.
//!
//! Both platforms need to see a click made in another app, and both swallow the
//! click once it matches: the chord means "open the ring", not "act in the app
//! behind it". Clicks inside the ring itself are passed through.

#![cfg_attr(not(any(target_os = "macos", windows)), allow(dead_code))]

use tauri::{AppHandle, Runtime};

use crate::hotkey::MouseChord;

/// Follow the setting: install the listener for this chord, or take it away.
pub fn apply<R: Runtime>(app: &AppHandle<R>, chord: Option<MouseChord>) {
    #[cfg(target_os = "macos")]
    mac::apply(app, chord);
    #[cfg(windows)]
    win::apply(app, chord);
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let _ = (app, chord);
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use std::ffi::c_void;
    use std::ptr;
    use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU64, AtomicU8, Ordering};
    use std::sync::OnceLock;

    use tauri::{AppHandle, Runtime};

    use crate::hotkey::MouseChord;

    type CGEventRef = *mut c_void;
    type CFMachPortRef = *mut c_void;
    type CFRunLoopRef = *mut c_void;
    type CFRunLoopSourceRef = *mut c_void;
    type CFStringRef = *const c_void;

    const SESSION_TAP: u32 = 1;
    const HEAD_INSERT: u32 = 0;
    const TAP_ACTIVE: u32 = 0;
    const LEFT_MOUSE_DOWN: u32 = 1;
    const RIGHT_MOUSE_DOWN: u32 = 3;
    const OTHER_MOUSE_DOWN: u32 = 25;
    const DISABLED_BY_TIMEOUT: u32 = 0xFFFF_FFFE;
    const DISABLED_BY_USER_INPUT: u32 = 0xFFFF_FFFF;
    /// Shift, Control, Option and Command: the flags a chord may name.
    const FLAG_MASK: u64 = (1 << 17) | (1 << 18) | (1 << 19) | (1 << 20);

    static RUNNING: AtomicBool = AtomicBool::new(false);
    static TAP: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
    static LOOP_REF: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
    static TRIGGER: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();
    static CHORD_FLAGS: AtomicU64 = AtomicU64::new(0);
    static CHORD_BUTTON: AtomicU8 = AtomicU8::new(0);

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventTapCreate(
            tap: u32,
            place: u32,
            options: u32,
            events: u64,
            callback: extern "C" fn(CGEventRef, u32, CGEventRef, *mut c_void) -> CGEventRef,
            user_info: *mut c_void,
        ) -> CFMachPortRef;
        fn CGEventTapEnable(tap: CFMachPortRef, enable: bool);
        fn CGEventGetFlags(event: CGEventRef) -> u64;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFMachPortCreateRunLoopSource(
            allocator: *const c_void,
            port: CFMachPortRef,
            order: isize,
        ) -> CFRunLoopSourceRef;
        fn CFRunLoopGetCurrent() -> CFRunLoopRef;
        fn CFRunLoopAddSource(loop_ref: CFRunLoopRef, source: CFRunLoopSourceRef, mode: CFStringRef);
        fn CFRunLoopRun();
        fn CFRunLoopStop(loop_ref: CFRunLoopRef);
        static kCFRunLoopCommonModes: CFStringRef;
    }

    pub fn apply<R: Runtime>(app: &AppHandle<R>, chord: Option<MouseChord>) {
        match chord {
            Some(chord) => start(app.clone(), chord),
            None => stop(),
        }
    }

    fn start<R: Runtime>(app: AppHandle<R>, chord: MouseChord) {
        CHORD_FLAGS.store(chord.flags, Ordering::SeqCst);
        CHORD_BUTTON.store(chord.button, Ordering::SeqCst);
        if RUNNING.swap(true, Ordering::SeqCst) {
            return;
        }
        let _ = TRIGGER.set(Box::new(move || {
            let handle = app.clone();
            let task = handle.clone();
            let _ = handle.run_on_main_thread(move || crate::hotkey::open_radial(&task));
        }));
        std::thread::spawn(|| unsafe {
            let mask = (1u64 << LEFT_MOUSE_DOWN)
                | (1u64 << RIGHT_MOUSE_DOWN)
                | (1u64 << OTHER_MOUSE_DOWN);
            let tap = CGEventTapCreate(
                SESSION_TAP,
                HEAD_INSERT,
                TAP_ACTIVE,
                mask,
                on_click,
                ptr::null_mut(),
            );
            if tap.is_null() {
                eprintln!("[tip] 鼠标快捷键：没有辅助功能权限，监听装不上");
                RUNNING.store(false, Ordering::SeqCst);
                return;
            }
            TAP.store(tap, Ordering::SeqCst);
            let source = CFMachPortCreateRunLoopSource(ptr::null(), tap, 0);
            let loop_ref = CFRunLoopGetCurrent();
            LOOP_REF.store(loop_ref, Ordering::SeqCst);
            CFRunLoopAddSource(loop_ref, source, kCFRunLoopCommonModes);
            CGEventTapEnable(tap, true);
            CFRunLoopRun();
            TAP.store(ptr::null_mut(), Ordering::SeqCst);
            LOOP_REF.store(ptr::null_mut(), Ordering::SeqCst);
            RUNNING.store(false, Ordering::SeqCst);
        });
    }

    fn stop() {
        CHORD_FLAGS.store(0, Ordering::SeqCst);
        if !RUNNING.swap(false, Ordering::SeqCst) {
            return;
        }
        let loop_ref = LOOP_REF.load(Ordering::SeqCst);
        if !loop_ref.is_null() {
            unsafe { CFRunLoopStop(loop_ref) };
        }
    }

    extern "C" fn on_click(
        _proxy: CGEventRef,
        kind: u32,
        event: CGEventRef,
        _info: *mut c_void,
    ) -> CGEventRef {
        if kind == DISABLED_BY_TIMEOUT || kind == DISABLED_BY_USER_INPUT {
            let tap = TAP.load(Ordering::SeqCst);
            if !tap.is_null() {
                unsafe { CGEventTapEnable(tap, true) };
            }
            return event;
        }
        let button = match kind {
            LEFT_MOUSE_DOWN => 0,
            RIGHT_MOUSE_DOWN => 1,
            OTHER_MOUSE_DOWN => 2,
            _ => return event,
        };
        let want = CHORD_FLAGS.load(Ordering::SeqCst);
        if want == 0 || button != CHORD_BUTTON.load(Ordering::SeqCst) || crate::radial::is_open() {
            return event;
        }
        let flags = unsafe { CGEventGetFlags(event) };
        if flags & FLAG_MASK != want {
            return event;
        }
        fire();
        // Swallow the click so the app underneath does not also act on it.
        ptr::null_mut()
    }

    fn fire() {
        eprintln!("[tip] 鼠标快捷键：打开环形菜单");
        if let Some(trigger) = TRIGGER.get() {
            trigger();
        }
    }
}

#[cfg(windows)]
mod win {
    use std::ffi::c_void;
    use std::ptr;
    use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, AtomicU64, AtomicU8, Ordering};
    use std::sync::OnceLock;

    use tauri::{AppHandle, Runtime};
    use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, GetMessageW, PostThreadMessageW, SetWindowsHookExW, UnhookWindowsHookEx, MSG,
        WH_MOUSE_LL, WM_LBUTTONDOWN, WM_MBUTTONDOWN, WM_QUIT, WM_RBUTTONDOWN,
    };

    use crate::hotkey::MouseChord;

    const CTRL: u64 = 1 << 18;
    const ALT: u64 = 1 << 19;
    const SHIFT: u64 = 1 << 17;
    const SUPER: u64 = 1 << 20;

    static RUNNING: AtomicBool = AtomicBool::new(false);
    static HOOK: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
    static THREAD: AtomicU32 = AtomicU32::new(0);
    static TRIGGER: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();
    static CHORD_FLAGS: AtomicU64 = AtomicU64::new(0);
    static CHORD_BUTTON: AtomicU8 = AtomicU8::new(0);

    pub fn apply<R: Runtime>(app: &AppHandle<R>, chord: Option<MouseChord>) {
        CHORD_FLAGS.store(chord.map(|chord| chord.flags).unwrap_or(0), Ordering::SeqCst);
        CHORD_BUTTON.store(chord.map(|chord| chord.button).unwrap_or(0), Ordering::SeqCst);
        match chord {
            Some(_) => start(app.clone()),
            None => stop(),
        }
    }

    fn start<R: Runtime>(app: AppHandle<R>) {
        if RUNNING.swap(true, Ordering::SeqCst) {
            return;
        }
        let _ = TRIGGER.set(Box::new(move || {
            let handle = app.clone();
            let task = handle.clone();
            let _ = handle.run_on_main_thread(move || crate::hotkey::open_radial(&task));
        }));
        std::thread::spawn(|| unsafe {
            let hook = SetWindowsHookExW(WH_MOUSE_LL, Some(hook_proc), ptr::null_mut(), 0);
            if hook.is_null() {
                eprintln!("[tip] 鼠标快捷键：低级鼠标钩子装不上");
                RUNNING.store(false, Ordering::SeqCst);
                return;
            }
            HOOK.store(hook, Ordering::SeqCst);
            THREAD.store(GetCurrentThreadId(), Ordering::SeqCst);
            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {}
            UnhookWindowsHookEx(hook);
            HOOK.store(ptr::null_mut(), Ordering::SeqCst);
            THREAD.store(0, Ordering::SeqCst);
            RUNNING.store(false, Ordering::SeqCst);
        });
    }

    fn stop() {
        CHORD_FLAGS.store(0, Ordering::SeqCst);
        if !RUNNING.swap(false, Ordering::SeqCst) {
            return;
        }
        let thread = THREAD.load(Ordering::SeqCst);
        if thread != 0 {
            unsafe { PostThreadMessageW(thread, WM_QUIT, 0, 0) };
        }
    }

    unsafe extern "system" fn hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if code < 0 {
            return CallNextHookEx(ptr::null_mut(), code, wparam, lparam);
        }
        let button = match wparam as u32 {
            WM_LBUTTONDOWN => 0,
            WM_RBUTTONDOWN => 1,
            WM_MBUTTONDOWN => 2,
            _ => return CallNextHookEx(ptr::null_mut(), code, wparam, lparam),
        };
        let want = CHORD_FLAGS.load(Ordering::SeqCst);
        if want == 0 || button != CHORD_BUTTON.load(Ordering::SeqCst) || crate::radial::is_open() {
            return CallNextHookEx(ptr::null_mut(), code, wparam, lparam);
        }
        if !modifiers_match(want) {
            return CallNextHookEx(ptr::null_mut(), code, wparam, lparam);
        }
        eprintln!("[tip] 鼠标快捷键：打开环形菜单");
        if let Some(trigger) = TRIGGER.get() {
            trigger();
        }
        // Swallow the click so the app underneath does not also act on it.
        1
    }

    fn down(vk: u16) -> bool {
        unsafe { (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0 }
    }

    fn modifiers_match(want: u64) -> bool {
        (want & CTRL != 0) == down(VK_CONTROL)
            && (want & ALT != 0) == down(VK_MENU)
            && (want & SHIFT != 0) == down(VK_SHIFT)
            && (want & SUPER != 0) == (down(VK_LWIN) || down(VK_RWIN))
    }
}
