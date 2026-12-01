//! OCR entry point.
//!
//! PaddleOCR (PP-OCRv5, ONNX Runtime, CPU) is the default on Windows and Linux.
//! If its runtime fails to load, recognition falls back to the system engine.
//! Windows system OCR is `Windows.Media.Ocr`. macOS defaults to Vision and can
//! also run Paddle when `libonnxruntime.dylib` is next to the app.
//! Linux system OCR returns an error and does not invent text.

mod layout;
mod paddle;

#[cfg(windows)]
mod windows;

#[cfg(target_os = "macos")]
mod macos;

pub trait OcrEngine: Send + Sync {
    fn recognize_rgba(
        &self,
        rgba: &[u8],
        width: u32,
        height: u32,
        language: &str,
    ) -> Result<String, String>;
}

#[cfg(not(any(windows, target_os = "macos")))]
pub struct UnavailableOcr;

#[cfg(not(any(windows, target_os = "macos")))]
impl OcrEngine for UnavailableOcr {
    fn recognize_rgba(
        &self,
        _rgba: &[u8],
        _width: u32,
        _height: u32,
        _language: &str,
    ) -> Result<String, String> {
        Err("OCR is not implemented".into())
    }
}

pub fn backend() -> Box<dyn OcrEngine> {
    #[cfg(windows)]
    {
        Box::new(windows::WindowsOcr::new())
    }
    #[cfg(target_os = "macos")]
    {
        Box::new(macos::VisionOcr::new())
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        Box::new(UnavailableOcr)
    }
}

pub fn recognize_rgba(
    rgba: &[u8],
    width: u32,
    height: u32,
    language: &str,
) -> Result<String, String> {
    backend().recognize_rgba(rgba, width, height, language)
}

pub struct Recognized {
    pub text: String,
    pub notice: Option<String>,
}

pub struct RecognizedBlocks {
    pub lines: Vec<layout::OcrLine>,
    pub notice: Option<String>,
}

/// `engine` is `paddle` or `system`. An empty value uses [`default_engine`].
pub fn recognize_capture(
    rgba: &[u8],
    width: u32,
    height: u32,
    language: &str,
    engine: &str,
    runtime_dirs: &[std::path::PathBuf],
) -> Result<Recognized, String> {
    if canonical_engine(engine) == "system" {
        return Ok(Recognized {
            text: recognize_rgba(rgba, width, height, language)?,
            notice: None,
        });
    }
    match paddle::recognize(rgba, width, height, runtime_dirs) {
        Ok(text) => Ok(Recognized { text, notice: None }),
        Err(err) if paddle::is_load_error(&err) => {
            eprintln!("[tip] {err}");
            match recognize_rgba(rgba, width, height, language) {
                Ok(text) => Ok(Recognized {
                    text,
                    notice: Some("PaddleOCR 未能加载，已改用系统识别".into()),
                }),
                Err(system) => Err(format!("{err} {system}")),
            }
        }
        Err(err) => Err(err),
    }
}

/// Detection boxes from Paddle, or system OCR line rectangles when Paddle cannot load.
pub fn recognize_blocks(
    rgba: &[u8],
    width: u32,
    height: u32,
    language: &str,
    engine: &str,
    runtime_dirs: &[std::path::PathBuf],
) -> Result<RecognizedBlocks, String> {
    if canonical_engine(engine) == "system" {
        return Ok(RecognizedBlocks {
            lines: system_lines(rgba, width, height, language)?,
            notice: None,
        });
    }
    match paddle::recognize_lines(rgba, width, height, runtime_dirs) {
        Ok(lines) => Ok(RecognizedBlocks {
            lines,
            notice: None,
        }),
        Err(err) if paddle::is_load_error(&err) => {
            eprintln!("[tip] {err}");
            match system_lines(rgba, width, height, language) {
                Ok(lines) => Ok(RecognizedBlocks {
                    lines,
                    notice: Some("PaddleOCR 未能加载，已改用系统识别".into()),
                }),
                Err(system) => Err(format!("{err} {system}")),
            }
        }
        Err(err) => Err(err),
    }
}

fn system_lines(
    rgba: &[u8],
    width: u32,
    height: u32,
    language: &str,
) -> Result<Vec<layout::OcrLine>, String> {
    #[cfg(windows)]
    {
        return windows::recognize_lines(rgba, width, height, language);
    }
    #[cfg(target_os = "macos")]
    {
        return macos::recognize_lines(rgba, width, height, language);
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = (rgba, width, height, language);
        Err("OCR is not implemented".into())
    }
}

pub fn canonical_engine(engine: &str) -> &'static str {
    match engine.trim() {
        "system" => "system",
        "paddle" => "paddle",
        _ => default_engine(),
    }
}

pub fn default_engine() -> &'static str {
    if cfg!(target_os = "macos") {
        "system"
    } else {
        "paddle"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backend_does_not_invent_text() {
        let engine = backend();
        let err = engine
            .recognize_rgba(&[0, 0, 0, 255], 1, 1, "auto")
            .unwrap_err();
        assert!(!err.is_empty());
    }

    #[test]
    fn paddle_is_default_off_mac_and_system_is_explicit() {
        if cfg!(target_os = "macos") {
            assert_eq!(default_engine(), "system");
        } else {
            assert_eq!(default_engine(), "paddle");
        }
        assert_eq!(canonical_engine("system"), "system");
        assert_eq!(canonical_engine("paddle"), "paddle");
        assert_eq!(canonical_engine("nope"), default_engine());
    }
}
