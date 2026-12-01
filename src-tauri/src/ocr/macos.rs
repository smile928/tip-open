//! Apple Vision text recognition.
//!
//! `VNRecognizeTextRequest` at accurate level, with 简体中文 and English
//! unless the user picked one language. Observations are grouped by
//! `layout::merge_lines`.

use core_graphics::geometry::CGRect;

use super::OcrEngine;
use super::layout::{OcrLine, merge_lines};

pub struct VisionOcr;

impl VisionOcr {
    pub fn new() -> Self {
        Self
    }
}

impl OcrEngine for VisionOcr {
    fn recognize_rgba(
        &self,
        rgba: &[u8],
        width: u32,
        height: u32,
        language: &str,
    ) -> Result<String, String> {
        let png = crate::pixels::encode_png(rgba, width, height)?;
        let lines = recognize_png(&png, width, height, language)?;
        Ok(merge_lines(&lines))
    }
}

pub fn recognize_lines(
    rgba: &[u8],
    width: u32,
    height: u32,
    language: &str,
) -> Result<Vec<OcrLine>, String> {
    let png = crate::pixels::encode_png(rgba, width, height)?;
    recognize_png(&png, width, height, language)
}

fn recognize_png(
    png: &[u8],
    width: u32,
    height: u32,
    language: &str,
) -> Result<Vec<OcrLine>, String> {
    use cocoa::base::id;
    use objc::{class, msg_send, sel, sel_impl};

    #[link(name = "AppKit", kind = "framework")]
    unsafe extern "C" {}
    #[link(name = "Vision", kind = "framework")]
    unsafe extern "C" {}

    if class_named("VNRecognizeTextRequest").is_none() {
        return Err("这台 Mac 没有 Vision 文字识别".into());
    }

    let pool: id = unsafe { msg_send![class!(NSAutoreleasePool), new] };
    let result = recognize_in_pool(png, width, height, language);
    unsafe {
        let _: () = msg_send![pool, drain];
    }
    result
}

fn recognize_in_pool(
    png: &[u8],
    width: u32,
    height: u32,
    language: &str,
) -> Result<Vec<OcrLine>, String> {
    use cocoa::base::{NO, YES, id, nil};
    use cocoa::foundation::NSString;
    use objc::{class, msg_send, sel, sel_impl};

    unsafe {
        let data: id = msg_send![class!(NSData), dataWithBytes:png.as_ptr() length:png.len()];
        if data.is_null() {
            return Err("无法读取截图".into());
        }
        let rep: id = msg_send![class!(NSBitmapImageRep), imageRepWithData:data];
        if rep.is_null() {
            return Err("无法读取截图".into());
        }
        let cg: *mut std::ffi::c_void = msg_send![rep, CGImage];
        if cg.is_null() {
            return Err("无法读取截图".into());
        }

        let request: id = msg_send![class!(VNRecognizeTextRequest), new];
        if request.is_null() {
            return Err("无法创建文字识别请求".into());
        }
        // VNRequestTextRecognitionLevelAccurate == 0. Fast is 1.
        let _: () = msg_send![request, setRecognitionLevel:0isize];
        let _: () = msg_send![request, setUsesLanguageCorrection:YES];

        let codes: Vec<&str> = match language {
            "zh-Hans" => vec!["zh-Hans"],
            "zh-Hant" => vec!["zh-Hant"],
            "en" => vec!["en-US"],
            _ => vec!["zh-Hans", "en-US"],
        };
        let mut owned = Vec::with_capacity(codes.len());
        for code in &codes {
            owned.push(NSString::alloc(nil).init_str(code));
        }
        let langs: id =
            msg_send![class!(NSArray), arrayWithObjects:owned.as_ptr() count:owned.len()];
        let _: () = msg_send![request, setRecognitionLanguages:langs];

        let options: id = msg_send![class!(NSDictionary), dictionary];
        let handler: id = msg_send![class!(VNImageRequestHandler), alloc];
        let handler: id = msg_send![handler, initWithCGImage:cg options:options];
        if handler.is_null() {
            return Err("无法创建文字识别请求".into());
        }
        let requests: id = msg_send![class!(NSArray), arrayWithObject:request];
        let mut error: id = nil;
        let ok: cocoa::base::BOOL = msg_send![handler, performRequests:requests error:&mut error];
        if ok == NO {
            let message = ns_string(unsafe { error_text(error) });
            if message.is_empty() {
                return Err("识别失败".into());
            }
            return Err(format!("识别失败：{message}"));
        }

        let results: id = msg_send![request, results];
        if results.is_null() {
            return Ok(Vec::new());
        }
        let count: usize = msg_send![results, count];
        let mut lines = Vec::with_capacity(count);
        let pixel_w = width.max(1) as f64;
        let pixel_h = height.max(1) as f64;
        for index in 0..count {
            let observation: id = msg_send![results, objectAtIndex:index];
            if observation.is_null() {
                continue;
            }
            let candidates: id = msg_send![observation, topCandidates:1usize];
            if candidates.is_null() {
                continue;
            }
            let n: usize = msg_send![candidates, count];
            if n == 0 {
                continue;
            }
            let candidate: id = msg_send![candidates, objectAtIndex:0usize];
            let string: id = msg_send![candidate, string];
            let text = ns_string(string);
            if text.trim().is_empty() {
                continue;
            }
            let bounds: CGRect = msg_send![observation, boundingBox];
            let x = (bounds.origin.x * pixel_w) as f32;
            let h = (bounds.size.height * pixel_h) as f32;
            let y = ((1.0 - bounds.origin.y - bounds.size.height) * pixel_h) as f32;
            let w = (bounds.size.width * pixel_w) as f32;
            lines.push(OcrLine {
                text,
                x,
                y,
                width: w.max(1.0),
                height: h.max(1.0),
            });
        }
        Ok(lines)
    }
}

fn class_named(name: &str) -> Option<&'static objc::runtime::Class> {
    objc::runtime::Class::get(name)
}

fn ns_string(value: cocoa::base::id) -> String {
    use objc::{msg_send, sel, sel_impl};
    if value.is_null() {
        return String::new();
    }
    unsafe {
        let bytes: *const i8 = msg_send![value, UTF8String];
        if bytes.is_null() {
            return String::new();
        }
        std::ffi::CStr::from_ptr(bytes)
            .to_string_lossy()
            .into_owned()
    }
}

fn error_text(error: cocoa::base::id) -> cocoa::base::id {
    use objc::{msg_send, sel, sel_impl};
    if error.is_null() {
        return error;
    }
    unsafe { msg_send![error, localizedDescription] }
}
