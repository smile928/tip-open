fn main() {
    // 录屏 uses ScreenCaptureKit (macOS 12.3+) and checks for it at run time,
    // so older systems still launch.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rustc-link-arg=-Wl,-weak_framework,ScreenCaptureKit");
    }
    tauri_build::build()
}
