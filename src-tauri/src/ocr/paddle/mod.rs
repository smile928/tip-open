//! Local PP-OCRv5 (mobile det + rec + angle) through ONNX Runtime.
//!
//! Models are compiled into the binary. `onnxruntime.dll` / `libonnxruntime.so`
//! is loaded at runtime from beside the executable or the app resource directory.
//! The recognizer is the Chinese model, which also reads mixed English.

mod image;
mod post;

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use ort::session::Session;

use super::layout::{OcrLine, merge_lines};
use image::{DET_NORM, REC_NORM, resize_rgba, rot180, to_chw, warp_quad};
use post::{ctc_decode, db_boxes, det_target_size, rec_width, upscale_factor};

const DET_MODEL: &[u8] = include_bytes!("../../../models/det.onnx");
const CLS_MODEL: &[u8] = include_bytes!("../../../models/cls.onnx");
const REC_MODEL: &[u8] = include_bytes!("../../../models/rec.onnx");

struct Engine {
    _env: ort::environment::Environment,
    det: Session,
    cls: Session,
    rec: Session,
    charset: Vec<String>,
}

enum Slot {
    Empty,
    Ready(Engine),
    Failed(String),
}

static ENGINE: Mutex<Slot> = Mutex::new(Slot::Empty);

pub fn is_load_error(message: &str) -> bool {
    message.starts_with("paddle-load:")
}

pub fn recognize(
    rgba: &[u8],
    width: u32,
    height: u32,
    runtime_dirs: &[PathBuf],
) -> Result<String, String> {
    let need = width as usize * height as usize * 4;
    if width == 0 || height == 0 || rgba.len() < need {
        return Err("截图数据无效".into());
    }
    Ok(merge_lines(&recognize_lines(
        rgba,
        width,
        height,
        runtime_dirs,
    )?))
}

pub fn recognize_lines(
    rgba: &[u8],
    width: u32,
    height: u32,
    runtime_dirs: &[PathBuf],
) -> Result<Vec<OcrLine>, String> {
    let need = width as usize * height as usize * 4;
    if width == 0 || height == 0 || rgba.len() < need {
        return Err("截图数据无效".into());
    }
    with_engine(runtime_dirs, |engine| {
        recognize_lines_with(engine, rgba, width, height)
    })
}

fn recognize_lines_with(
    engine: &mut Engine,
    rgba: &[u8],
    width: u32,
    height: u32,
) -> Result<Vec<OcrLine>, String> {
    let started = std::time::Instant::now();
    let factor = upscale_factor(width, height);
    let (base, base_w, base_h) = if factor == 1 {
        (rgba.to_vec(), width, height)
    } else {
        let dw = width.saturating_mul(factor);
        let dh = height.saturating_mul(factor);
        (resize_rgba(rgba, width, height, dw, dh), dw, dh)
    };
    let (target_w, target_h) = det_target_size(base_w, base_h);
    let resized = resize_rgba(&base, base_w, base_h, target_w, target_h);
    let input = to_chw(&resized, target_w, target_h, DET_NORM);
    let (dims, map) = infer(
        &mut engine.det,
        input,
        1,
        3,
        target_h as usize,
        target_w as usize,
    )?;
    let (map_h, map_w) = map_hw(&dims).ok_or_else(|| "检测输出尺寸异常".to_string())?;
    if map_w == 0 || map_h == 0 || map.len() < map_w * map_h {
        return Err("检测输出尺寸异常".into());
    }
    let scale_x = base_w as f32 / map_w as f32;
    let scale_y = base_h as f32 / map_h as f32;
    let boxes = db_boxes(&map, map_w as u32, map_h as u32, scale_x, scale_y);
    let mut lines = Vec::new();
    for found in boxes {
        let (crop, crop_w, crop_h) = warp_quad(&base, base_w, base_h, found.quad);
        let (crop, crop_w, crop_h) = orient(engine, crop, crop_w, crop_h)?;
        let (text, score) = read_line(engine, &crop, crop_w, crop_h)?;
        if text.is_empty() || score < 0.3 {
            continue;
        }
        let quad = found
            .quad
            .map(|(x, y)| (x / factor as f32, y / factor as f32));
        let min_x = quad.iter().map(|point| point.0).fold(f32::MAX, f32::min);
        let min_y = quad.iter().map(|point| point.1).fold(f32::MAX, f32::min);
        let max_x = quad.iter().map(|point| point.0).fold(f32::MIN, f32::max);
        let max_y = quad.iter().map(|point| point.1).fold(f32::MIN, f32::max);
        lines.push(OcrLine {
            text,
            x: min_x,
            y: min_y,
            width: (max_x - min_x).max(1.0),
            height: (max_y - min_y).max(1.0),
        });
    }
    eprintln!(
        "[tip] paddle {} ms lines={}",
        started.elapsed().as_millis(),
        lines.len()
    );
    Ok(lines)
}

fn orient(
    engine: &mut Engine,
    rgba: Vec<u8>,
    width: u32,
    height: u32,
) -> Result<(Vec<u8>, u32, u32), String> {
    let resized = resize_rgba(&rgba, width, height, 160, 80);
    let input = to_chw(&resized, 160, 80, REC_NORM);
    let (dims, data) = infer(&mut engine.cls, input, 1, 3, 80, 160)?;
    let classes = dims.last().copied().unwrap_or(2).max(0) as usize;
    if classes < 2 || data.len() < classes {
        return Ok((rgba, width, height));
    }
    let mut scores = data[..classes].to_vec();
    if scores.iter().any(|value| *value < 0.0 || *value > 1.0) {
        let max = scores.iter().copied().fold(f32::MIN, f32::max);
        let mut sum = 0.0;
        for value in &mut scores {
            *value = (*value - max).exp();
            sum += *value;
        }
        for value in &mut scores {
            *value /= sum.max(1e-6);
        }
    }
    let mut index = 0usize;
    let mut best = f32::MIN;
    for (item, value) in scores.iter().enumerate() {
        if *value > best {
            best = *value;
            index = item;
        }
    }
    if index == 1 && best >= 0.9 {
        return Ok((rot180(&rgba, width, height), width, height));
    }
    Ok((rgba, width, height))
}

fn read_line(
    engine: &mut Engine,
    rgba: &[u8],
    width: u32,
    height: u32,
) -> Result<(String, f32), String> {
    let target_w = rec_width(width, height);
    let resized = resize_rgba(rgba, width, height, target_w, 48);
    let input = to_chw(&resized, target_w, 48, REC_NORM);
    let (dims, data) = infer(&mut engine.rec, input, 1, 3, 48, target_w as usize)?;
    let classes = dims.last().copied().unwrap_or(0).max(0) as usize;
    if classes == 0 || data.len() < classes {
        return Ok((String::new(), 0.0));
    }
    let steps = data.len() / classes;
    Ok(ctc_decode(&data, steps, classes, &engine.charset))
}

fn infer(
    session: &mut Session,
    chw: Vec<f32>,
    n: usize,
    c: usize,
    h: usize,
    w: usize,
) -> Result<(Vec<i64>, Vec<f32>), String> {
    if chw.len() != n * c * h * w {
        return Err("识别输入尺寸不匹配".into());
    }
    let array = ndarray::Array4::from_shape_vec((n, c, h, w), chw)
        .map_err(|err| format!("识别输入失败：{err}"))?;
    let tensor =
        ort::value::Tensor::from_array(array).map_err(|err| format!("识别输入失败：{err}"))?;
    let outputs = session
        .run(ort::inputs![tensor])
        .map_err(|err| format!("识别失败：{err}"))?;
    let (shape, data) = outputs[0]
        .try_extract_tensor::<f32>()
        .map_err(|err| format!("识别输出失败：{err}"))?;
    Ok((shape.to_vec(), data.to_vec()))
}

fn map_hw(dims: &[i64]) -> Option<(usize, usize)> {
    let dims: Vec<usize> = dims.iter().map(|dim| (*dim).max(0) as usize).collect();
    match dims.as_slice() {
        [_, _, height, width] | [_, height, width] | [height, width] => Some((*height, *width)),
        _ => None,
    }
}

fn with_engine<T>(
    runtime_dirs: &[PathBuf],
    body: impl FnOnce(&mut Engine) -> Result<T, String>,
) -> Result<T, String> {
    let mut slot = ENGINE.lock().unwrap_or_else(|err| err.into_inner());
    if matches!(*slot, Slot::Empty) {
        match load_engine(runtime_dirs) {
            Ok(engine) => *slot = Slot::Ready(engine),
            Err(err) => {
                *slot = Slot::Failed(err.clone());
                return Err(err);
            }
        }
    }
    match &mut *slot {
        Slot::Ready(engine) => body(engine),
        Slot::Failed(err) => Err(err.clone()),
        Slot::Empty => Err("paddle-load: 识别引擎没有就绪".into()),
    }
}

fn load_engine(runtime_dirs: &[PathBuf]) -> Result<Engine, String> {
    let library = find_library(runtime_dirs)?;
    let env = ort::init_from(&library)
        .map_err(|err| format!("paddle-load: 无法加载 ONNX Runtime：{err}"))?
        .build()
        .map_err(|err| format!("paddle-load: 无法初始化 ONNX Runtime：{err}"))?;
    let det = session(&env, DET_MODEL)?;
    let cls = session(&env, CLS_MODEL)?;
    let rec = session(&env, REC_MODEL)?;
    eprintln!("[tip] PaddleOCR ready ({})", library.display());
    Ok(Engine {
        _env: env,
        det,
        cls,
        rec,
        charset: charset(),
    })
}

fn session(env: &ort::environment::Environment, model: &[u8]) -> Result<Session, String> {
    Session::builder(env)
        .map_err(|err| format!("paddle-load: 无法创建识别会话：{err}"))?
        .with_intra_threads(4)
        .map_err(|err| format!("paddle-load: 无法创建识别会话：{err}"))?
        .commit_from_memory(model)
        .map_err(|err| format!("paddle-load: 无法加载识别模型：{err}"))
}

fn charset() -> Vec<String> {
    let mut lines: Vec<String> = include_str!("../../../models/ppocrv5_dict.txt")
        .lines()
        .map(|line| line.to_string())
        .collect();
    lines.push(" ".to_string());
    lines
}

fn find_library(runtime_dirs: &[PathBuf]) -> Result<PathBuf, String> {
    let name = library_name();
    let mut candidates = Vec::new();
    if let Ok(path) = std::env::var("ORT_DYLIB_PATH") {
        if !path.trim().is_empty() {
            candidates.push(PathBuf::from(path));
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            push_names(&mut candidates, dir, name);
        }
    }
    for dir in runtime_dirs {
        push_names(&mut candidates, dir, name);
    }
    candidates
        .into_iter()
        .find(|path| path.is_file())
        .ok_or_else(|| {
            format!("paddle-load: 找不到 {name}。请把 ONNX Runtime 和 Tip 放在同一目录。")
        })
}

fn push_names(candidates: &mut Vec<PathBuf>, dir: &Path, name: &str) {
    candidates.push(dir.join(name));
    candidates.push(dir.join("runtime").join(name));
}

fn library_name() -> &'static str {
    if cfg!(windows) {
        "onnxruntime.dll"
    } else if cfg!(target_os = "macos") {
        "libonnxruntime.dylib"
    } else {
        "libonnxruntime.so"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_errors_are_marked() {
        assert!(is_load_error("paddle-load: 找不到 onnxruntime.dll"));
        assert!(!is_load_error("识别失败"));
    }

    #[test]
    fn missing_runtime_does_not_invent_text() {
        if std::env::var_os("ORT_DYLIB_PATH").is_some() {
            return;
        }
        let err = recognize(&[255, 255, 255, 255], 1, 1, &[]).unwrap_err();
        assert!(is_load_error(&err), "{err}");
    }

    #[test]
    #[ignore = "needs ORT_DYLIB_PATH and reads tests/fixtures/ocr-sample.png"]
    fn paddle_times_a_sample_image() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ocr-sample.png");
        let bytes = std::fs::read(&path).unwrap();
        let (rgba, width, height) = decode_png(&bytes);
        let started = std::time::Instant::now();
        let text = recognize(&rgba, width, height, &[]).unwrap();
        let first_ms = started.elapsed().as_millis();
        let started = std::time::Instant::now();
        let again = recognize(&rgba, width, height, &[]).unwrap();
        let second_ms = started.elapsed().as_millis();
        eprintln!("[tip-bench] paddle first {first_ms} ms, second {second_ms} ms: {text}");
        assert_eq!(again, text);
        assert!(text.contains("Hello"), "{text}");
        assert!(text.contains("123"), "{text}");
        assert!(
            text.chars()
                .any(|ch| ('\u{4e00}'..='\u{9fff}').contains(&ch)),
            "{text}"
        );
    }

    fn decode_png(bytes: &[u8]) -> (Vec<u8>, u32, u32) {
        let decoder = png::Decoder::new(std::io::Cursor::new(bytes));
        let mut reader = decoder.read_info().unwrap();
        let mut buf = vec![0; reader.output_buffer_size()];
        let info = reader.next_frame(&mut buf).unwrap();
        let pixels = &buf[..info.buffer_size()];
        let rgba = match info.color_type {
            png::ColorType::Rgba => pixels.to_vec(),
            png::ColorType::Rgb => {
                let mut out = Vec::with_capacity(pixels.len() / 3 * 4);
                for chunk in pixels.chunks(3) {
                    out.extend_from_slice(chunk);
                    out.push(255);
                }
                out
            }
            other => panic!("unsupported color {other:?}"),
        };
        (rgba, info.width, info.height)
    }
}
