//! Windows.Media.Ocr via WinRT.
//!
//! `SoftwareBitmap::CreateCopyFromBuffer` and `OcrEngine` have been in
//! Windows 10 since 1809 (build 17763). Windows 10 LTSC 2021 is build 19044,
//! so this path does not call anything newer than that. Recognition runs on
//! the caller thread; the screenshot command is not the UI thread, which
//! avoids `RecognizeAsync` completing back onto a blocked STA.

use super::OcrEngine;
use super::layout::{OcrLine, merge_lines, pick_ocr_language};

pub struct WindowsOcr;

impl WindowsOcr {
    pub fn new() -> Self {
        Self
    }
}

impl OcrEngine for WindowsOcr {
    fn recognize_rgba(
        &self,
        rgba: &[u8],
        width: u32,
        height: u32,
        language: &str,
    ) -> Result<String, String> {
        recognize(rgba, width, height, language)
    }
}

pub fn recognize_lines(
    rgba: &[u8],
    width: u32,
    height: u32,
    language: &str,
) -> Result<Vec<OcrLine>, String> {
    let need = (width as usize)
        .saturating_mul(height as usize)
        .saturating_mul(4);
    if width == 0
        || height == 0
        || rgba.len() < need
        || width > i32::MAX as u32
        || height > i32::MAX as u32
    {
        return Err("截图数据无效".into());
    }
    let tag = chosen_language(language)?;
    recognize_tag(&rgba[..need], width, height, &tag)
}

fn recognize(rgba: &[u8], width: u32, height: u32, language: &str) -> Result<String, String> {
    Ok(merge_lines(&recognize_lines(
        rgba, width, height, language,
    )?))
}

fn chosen_language(preference: &str) -> Result<String, String> {
    use windows::Globalization::Language;
    use windows::Media::Ocr::OcrEngine;
    use windows::System::UserProfile::GlobalizationPreferences;
    use windows::core::HSTRING;

    let available_langs = OcrEngine::AvailableRecognizerLanguages()
        .map_err(|err| format!("无法读取光学字符识别语言：{err}"))?;
    let mut available = Vec::new();
    let count = available_langs
        .Size()
        .map_err(|err| format!("无法读取光学字符识别语言：{err}"))?;
    for index in 0..count {
        if let Ok(language) = available_langs.GetAt(index) {
            if let Ok(tag) = language.LanguageTag() {
                let tag = tag.to_string();
                if !tag.is_empty() {
                    available.push(tag);
                }
            }
        }
    }

    let mut profile = Vec::new();
    if let Ok(languages) = GlobalizationPreferences::Languages() {
        if let Ok(count) = languages.Size() {
            for index in 0..count {
                if let Ok(tag) = languages.GetAt(index) {
                    profile.push(tag.to_string());
                }
            }
        }
    }

    let tag = pick_ocr_language(preference, &profile, &available)?;
    let language = Language::CreateLanguage(&HSTRING::from(&tag))
        .map_err(|err| format!("无法使用识别语言 {tag}：{err}"))?;
    let supported = OcrEngine::IsLanguageSupported(&language).unwrap_or(false);
    if !supported {
        return Err(super::layout::ocr_pack_missing_message(
            super::layout::canonical_ocr_lang(&tag),
        ));
    }
    Ok(tag)
}

fn recognize_tag(rgba: &[u8], width: u32, height: u32, tag: &str) -> Result<Vec<OcrLine>, String> {
    use windows::Globalization::Language;
    use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
    use windows::Media::Ocr::OcrEngine;
    use windows::Storage::Streams::DataWriter;
    use windows::core::HSTRING;

    let language = Language::CreateLanguage(&HSTRING::from(tag))
        .map_err(|err| format!("无法使用识别语言 {tag}：{err}"))?;
    let engine = OcrEngine::TryCreateFromLanguage(&language).map_err(|_| {
        super::layout::ocr_pack_missing_message(super::layout::canonical_ocr_lang(tag))
    })?;

    let mut bgra = vec![0u8; rgba.len()];
    for pixel in 0..(rgba.len() / 4) {
        let i = pixel * 4;
        bgra[i] = rgba[i + 2];
        bgra[i + 1] = rgba[i + 1];
        bgra[i + 2] = rgba[i];
        bgra[i + 3] = 255;
    }

    let writer = DataWriter::new().map_err(|err| format!("无法准备识别图像：{err}"))?;
    writer
        .WriteBytes(&bgra)
        .map_err(|err| format!("无法准备识别图像：{err}"))?;
    let buffer = writer
        .DetachBuffer()
        .map_err(|err| format!("无法准备识别图像：{err}"))?;
    let bitmap = SoftwareBitmap::CreateCopyFromBuffer(
        &buffer,
        BitmapPixelFormat::Bgra8,
        width as i32,
        height as i32,
    )
    .map_err(|err| format!("无法准备识别图像：{err}"))?;

    let result = engine
        .RecognizeAsync(&bitmap)
        .map_err(|err| format!("识别失败：{err}"))?
        .get()
        .map_err(|err| format!("识别失败：{err}"))?;

    let mut pieces = Vec::new();
    let lines = result.Lines().map_err(|err| format!("识别失败：{err}"))?;
    let line_count = lines.Size().map_err(|err| format!("识别失败：{err}"))?;
    for index in 0..line_count {
        let line = lines
            .GetAt(index)
            .map_err(|err| format!("识别失败：{err}"))?;
        let words = match line.Words() {
            Ok(words) => words,
            Err(_) => continue,
        };
        let word_count = words.Size().unwrap_or(0);
        if word_count == 0 {
            let text = line
                .Text()
                .map(|value| value.to_string())
                .unwrap_or_default();
            if !text.trim().is_empty() {
                pieces.push(OcrLine {
                    text,
                    x: 0.0,
                    y: index as f32 * 40.0,
                    width: 10.0,
                    height: 32.0,
                });
            }
            continue;
        }
        for word_index in 0..word_count {
            let Ok(word) = words.GetAt(word_index) else {
                continue;
            };
            let text = word
                .Text()
                .map(|value| value.to_string())
                .unwrap_or_default();
            let rect = word.BoundingRect().unwrap_or_default();
            pieces.push(OcrLine {
                text,
                x: rect.X,
                y: rect.Y,
                width: rect.Width.max(1.0),
                height: rect.Height.max(1.0),
            });
        }
    }
    Ok(pieces)
}
