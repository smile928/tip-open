//! macOS screenshot editor on the webview overlay.
//!
//! The model is the same [`Session`] the Windows overlay paints. The overlay
//! page sends pointer and key events here in the monitor's physical pixels
//! and paints the [`EditView`] it gets back on a canvas over the frozen frame.
//! For 复制 / 保存 / 置顶 / 识别文字 the page sends only the annotation layer of
//! the selection; it is blended onto the captured pixels here, so every pixel
//! without a mark is the captured one. 置顶 opens [`crate::pin_mac`]; 长截图
//! leaves the frozen frame for [`crate::longshot`].

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Instant;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, Runtime};

use crate::annotate::{self, Act, Btn, COLORS, Handle, Hit, PxRect, Release, Session, Shape, Tool};
use crate::geom::LogicalRect;
use crate::palette;
use crate::shot::ShotMode;

struct Edit {
    nonce: u64,
    index: usize,
    session: Session,
    pointer: (i32, i32),
    down: (i32, i32),
    last_click: Option<(Instant, i32, i32)>,
    /// Where the open text box commits to.
    text: Option<TextAnchor>,
    /// Chosen in the save panel; the page blanks before the export uses it.
    save_to: Option<PathBuf>,
}

#[derive(Clone, Copy)]
struct TextAnchor {
    x: i32,
    y: i32,
    size: i32,
    color: u32,
}

static EDIT: Mutex<Option<Edit>> = Mutex::new(None);
static SAVE_DIR: Mutex<Option<PathBuf>> = Mutex::new(None);

fn lock() -> std::sync::MutexGuard<'static, Option<Edit>> {
    EDIT.lock().unwrap_or_else(|err| err.into_inner())
}

/// Drop the editor with its capture. Called from [`crate::shot::cancel`].
pub fn reset() {
    *lock() = None;
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EditView {
    nonce: u64,
    scale: f64,
    /// Last custom colour, `0xRRGGBB`. Seeds the colour panel.
    custom: u32,
    rect: PxRect,
    shapes: Vec<Shape>,
    draft: Option<Shape>,
    /// Bounds of the selected annotation, drawn with handles.
    selected: Option<PxRect>,
    /// Tail and head of the selected arrow or line, drawn as round handles
    /// in place of [`Self::selected`].
    ends: Option<[(i32, i32); 2]>,
    bar: PxRect,
    sub: Option<PxRect>,
    size_well: Option<PxRect>,
    dividers: Vec<PxRect>,
    buttons: Vec<ButtonView>,
    tip: Option<TipView>,
    /// The selection is being moved or resized: the toolbar is not drawn.
    reshaping: bool,
    /// CSS cursor for the last pointer position.
    cursor: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ButtonView {
    /// `picker`, `copy`, `tool(rect)`, `color(0)`, ...
    id: String,
    rect: PxRect,
    /// Index into [`crate::editor_icons::sources`].
    glyph: Option<u8>,
    icon_px: i32,
    tint: u32,
    /// Plate behind the glyph: `0xRRGGBB`, alpha, corner radius.
    plate: Option<(u32, u8, i32)>,
    /// Colour dot fill, for the swatches.
    swatch: Option<u32>,
    active: bool,
}

#[derive(Serialize)]
struct TipView {
    x: i32,
    y: i32,
    text: &'static str,
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum EditOp {
    /// Open a text box with its top-left here.
    Text { x: i32, y: i32, size: i32, color: u32 },
    /// Open the colour panel, seeded with the last custom colour.
    Pick { rgb: u32 },
    /// `copy`, `save`, `pin`, `long`, `ocr`, `translate`, `note`, or `cancel`. The page runs it, since
    /// it has to blank itself (and for exports, render its layer) first.
    Act { action: &'static str },
}

#[derive(Serialize)]
pub struct EditReply {
    view: EditView,
    op: Option<EditOp>,
}

#[derive(Clone, Serialize)]
struct EditingNotice {
    nonce: u64,
    index: usize,
}

fn closed() -> String {
    "截图已经取消".into()
}

fn rgb_of((red, green, blue): (u8, u8, u8)) -> u32 {
    (u32::from(red) << 16) | (u32::from(green) << 8) | u32::from(blue)
}

fn view(edit: &Edit) -> EditView {
    let session = &edit.session;
    let scale = session.scale_factor();
    let bar = session.toolbar();
    let chip = (6.0 * scale).round().max(4.0) as i32;
    let small = (4.0 * scale).round().max(3.0) as i32;
    let buttons = bar
        .buttons
        .iter()
        .map(|button| {
            let id = button.id;
            let active_tool = matches!(id, Btn::Tool(tool) if session.tool == Some(tool));
            let active_size = matches!(id, Btn::Size(index) if session.size == index);
            let active_color = matches!(id, Btn::Color(index) if session.color == index);
            let hovered = session.hover == Some(id);
            let custom = session.using_custom();
            // Same plates and tints as the Windows painter (`annotate_win`), in
            // the theme's `palette`.
            let p = palette::current();
            let plate_of = |(tone, alpha): palette::Plate, radius: i32| Some((palette::hex(tone), alpha, radius));
            let primary = id == session.primary();
            let plate = if primary {
                plate_of((if hovered { p.primary_hover } else { p.primary }, 255), chip)
            } else if active_tool {
                plate_of(p.tool_plate, chip)
            } else if id == Btn::Cancel && hovered {
                plate_of(p.cancel_plate, chip)
            } else if active_size || (id == Btn::Picker && custom) {
                plate_of(p.on_plate, small)
            } else if hovered && !matches!(id, Btn::Color(_) | Btn::Picker) {
                plate_of(p.hover_plate, chip)
            } else {
                None
            };
            let tint = palette::hex(match id {
                _ if primary => p.on_primary,
                Btn::Cancel if hovered => p.danger,
                Btn::Picker | Btn::Size(_) => {
                    if active_size || hovered || (id == Btn::Picker && custom) {
                        p.ink
                    } else {
                        p.faint
                    }
                }
                _ if active_tool => p.accent,
                _ if hovered => p.ink,
                _ => p.muted,
            });
            let rect = button.rect;
            let icon_px = match id {
                Btn::Picker => f64::from(rect.w) * 14.0 / 20.0,
                Btn::Size(_) => f64::from(rect.h) * 16.0 / 24.0,
                _ => f64::from(rect.w) * 20.0 / 32.0,
            }
            .round()
            .clamp(8.0, 128.0) as i32;
            let swatch = match id {
                Btn::Color(index) => Some(rgb_of(COLORS[index.min(COLORS.len() - 1)])),
                _ => None,
            };
            ButtonView {
                id: format!("{id:?}").to_lowercase(),
                rect,
                glyph: crate::editor_icons::for_button(id).map(|glyph| glyph as u8),
                icon_px,
                tint,
                plate,
                swatch,
                active: active_tool || active_size || active_color,
            }
        })
        .collect();
    let tip = session.hover.and_then(|hover| {
        bar.buttons.iter().find(|button| button.id == hover).map(|button| TipView {
            x: button.rect.x,
            y: button.rect.y,
            text: button.tip,
        })
    });
    EditView {
        nonce: edit.nonce,
        scale,
        custom: session.custom_color(),
        rect: session.rect,
        shapes: session.shapes.clone(),
        draft: session.draft(),
        selected: session
            .selected
            .and_then(|index| session.shapes.get(index))
            .filter(|shape| annotate::endpoints(shape).is_none())
            .map(annotate::bounds),
        ends: session.selected_ends(),
        bar: bar.bar,
        sub: bar.sub,
        size_well: bar.size_well,
        dividers: bar.dividers,
        buttons,
        tip,
        reshaping: session.reshaping(),
        cursor: cursor_at(edit),
    }
}

/// The cursor the Windows overlay shows for the same spot (`cursor_for`).
fn cursor_at(edit: &Edit) -> &'static str {
    let (x, y) = edit.pointer;
    let session = &edit.session;
    if session.over_toolbar(x, y) {
        return "default";
    }
    match session.hit(x, y) {
        Hit::Button(_) => "default",
        Hit::ShapeEnd(_) => "pointer",
        Hit::Handle(Handle::Nw | Handle::Se) | Hit::ShapeHandle(Handle::Nw | Handle::Se) => "nwse-resize",
        Hit::Handle(Handle::Ne | Handle::Sw) | Hit::ShapeHandle(Handle::Ne | Handle::Sw) => "nesw-resize",
        Hit::Handle(Handle::N | Handle::S) | Hit::ShapeHandle(Handle::N | Handle::S) => "ns-resize",
        Hit::Handle(Handle::E | Handle::W) | Hit::ShapeHandle(Handle::E | Handle::W) => "ew-resize",
        Hit::Shape(_) => "move",
        Hit::Inside if edit.text.is_some() || session.tool == Some(Tool::Text) => "text",
        Hit::Inside if session.tool.is_some_and(|tool| tool.draws()) => "crosshair",
        Hit::Inside => "move",
        Hit::Outside => "default",
    }
}

fn act_name(act: Act) -> Option<&'static str> {
    Some(match act {
        Act::Copy => "copy",
        Act::Save => "save",
        Act::Ocr => "ocr",
        Act::Translate => "translate",
        Act::Pin => "pin",
        Act::Long => "long",
        Act::Note => "note",
        Act::Cancel => "cancel",
        // Only the Windows overlay edits a note's picture.
        Act::Apply => return None,
    })
}

fn act(action: &'static str) -> Option<EditOp> {
    Some(EditOp::Act { action })
}

/// The selection becomes an editor on its monitor. The other overlays keep
/// their dimmed frame but stop aiming.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub fn edit_begin(
    app: AppHandle,
    index: usize,
    nonce: u64,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    view_width: f64,
    view_height: f64,
) -> Result<EditView, String> {
    let (screen_w, screen_h, scale) = crate::shot::begin_edit(nonce, index).ok_or_else(closed)?;
    let rect = crate::geom::map_css_rect(
        LogicalRect { x, y, width, height },
        view_width,
        view_height,
        screen_w,
        screen_h,
    )
    .ok_or_else(|| "选区太小".to_string())?;
    let session = Session::new(
        PxRect {
            x: rect.x as i32,
            y: rect.y as i32,
            w: rect.width as i32,
            h: rect.height as i32,
        },
        screen_w as i32,
        screen_h as i32,
        scale,
    );
    let edit = Edit {
        nonce,
        index,
        session,
        pointer: (rect.x as i32, rect.y as i32),
        down: (0, 0),
        last_click: None,
        text: None,
        save_to: None,
    };
    let out = view(&edit);
    *lock() = Some(edit);
    crate::shot::log_note(&format!("edit enter {}x{}", rect.width, rect.height));
    let _ = app.emit("tip:overlay-editing", EditingNotice { nonce, index });
    focus_editor(&app, index);
    Ok(out)
}

/// `kind` is `down`, `move`, `up`, or `right` (a right-button release).
#[tauri::command]
pub fn edit_pointer(kind: String, x: f64, y: f64) -> Result<EditReply, String> {
    let (x, y) = (x.round() as i32, y.round() as i32);
    let mut guard = lock();
    let edit = guard.as_mut().ok_or_else(closed)?;
    edit.pointer = (x, y);
    let op = match kind.as_str() {
        "down" => {
            edit.down = (x, y);
            edit.session.pointer_down(x, y);
            None
        }
        "move" => {
            edit.session.pointer_move(x, y);
            None
        }
        "up" => release(edit, x, y),
        "right" => right_click(),
        _ => None,
    };
    Ok(EditReply { view: view(edit), op })
}

fn release(edit: &mut Edit, x: i32, y: i32) -> Option<EditOp> {
    match edit.session.pointer_up(x, y) {
        Release::Fired(fired) => act_name(fired).and_then(act),
        Release::PickColor => Some(EditOp::Pick {
            rgb: edit.session.custom_color(),
        }),
        Release::Idle => {
            let (down_x, down_y) = edit.down;
            if f64::from(x - down_x).hypot(f64::from(y - down_y)) > 6.0 {
                edit.last_click = None;
                return None;
            }
            if let Some(Release::PlaceText { x, y, size, color }) = edit.session.text_anchor(x, y) {
                edit.last_click = None;
                edit.text = Some(TextAnchor { x, y, size, color });
                return Some(EditOp::Text { x, y, size, color });
            }
            let limit = double_click_ms();
            let previous = edit.last_click.take();
            let double = previous.is_some_and(|(when, last_x, last_y)| {
                when.elapsed().as_millis() <= limit && (x - last_x).abs() <= 8 && (y - last_y).abs() <= 8
            });
            let inside = matches!(edit.session.hit(x, y), Hit::Inside | Hit::Handle(_) | Hit::Shape(_));
            if double && inside {
                return act("copy");
            }
            edit.last_click = Some((Instant::now(), x, y));
            None
        }
        Release::Undo | Release::Redo | Release::PlaceText { .. } => None,
    }
}

/// A right click anywhere leaves the editor, as on Windows.
fn right_click() -> Option<EditOp> {
    act("cancel")
}

/// A `keydown` from the editor page. `ctrl` is Command or Control.
#[tauri::command]
pub fn edit_key(code: String, ctrl: bool, shift: bool) -> Result<EditReply, String> {
    use crate::annotate::EditorCmd;

    let mut guard = lock();
    let edit = guard.as_mut().ok_or_else(closed)?;
    let typing = edit.text.is_some();
    let cmd = web_vk(&code).and_then(|(vk, scan)| annotate::editor_command(vk, scan, ctrl, shift, typing));
    let op = match cmd {
        Some(EditorCmd::Undo) => {
            edit.session.undo();
            None
        }
        Some(EditorCmd::Redo) => {
            edit.session.redo();
            None
        }
        Some(EditorCmd::Delete) => {
            edit.session.delete_selected();
            None
        }
        Some(EditorCmd::Paste) => {
            edit.session.paste_clipboard();
            None
        }
        Some(EditorCmd::Duplicate) => {
            edit.session.duplicate_selected();
            None
        }
        Some(EditorCmd::CopyMark) => {
            if edit.session.copy_selected() {
                None
            } else {
                act("copy")
            }
        }
        Some(EditorCmd::Copy) => act("copy"),
        Some(EditorCmd::Save) => act("save"),
        Some(EditorCmd::Cancel) => act("cancel"),
        Some(EditorCmd::EndText) => {
            edit.text = None;
            None
        }
        None => None,
    };
    Ok(EditReply { view: view(edit), op })
}

/// `KeyboardEvent.code` to the virtual key and scan code the shared shortcut
/// table matches on. Physical keys, so a non-Latin layout still undoes.
fn web_vk(code: &str) -> Option<(u32, u32)> {
    Some(match code {
        "Escape" => (0x1B, 0x01),
        "Backspace" => (0x08, 0x0E),
        "Delete" => (0x2E, 0x53),
        "Enter" | "NumpadEnter" => (0x0D, 0x1C),
        "KeyZ" => (0x5A, 0x2C),
        "KeyY" => (0x59, 0x15),
        "KeyS" => (0x53, 0x1F),
        "KeyC" => (0x43, 0x2E),
        "KeyV" => (0x56, 0x2F),
        "KeyD" => (0x44, 0x20),
        _ => return None,
    })
}

/// Closes the text box. `None` discards it.
#[tauri::command]
pub fn edit_text(text: Option<String>) -> Result<EditView, String> {
    let mut guard = lock();
    let edit = guard.as_mut().ok_or_else(closed)?;
    if let (Some(anchor), Some(text)) = (edit.text.take(), text) {
        edit.session.add_text(anchor.x, anchor.y, text, anchor.size, anchor.color);
    }
    Ok(view(edit))
}

/// A colour from the panel becomes the stroke colour and the remembered custom one.
#[tauri::command]
pub fn edit_color(rgb: u32) -> Result<EditView, String> {
    let mut guard = lock();
    let edit = guard.as_mut().ok_or_else(closed)?;
    edit.session.apply_custom(rgb);
    Ok(view(edit))
}

#[tauri::command]
pub fn edit_glyphs() -> Vec<&'static str> {
    crate::editor_icons::sources().to_vec()
}

/// A click on another monitor's overlay made that window key; give the
/// keyboard back to the editor.
#[tauri::command]
pub fn edit_focus(app: AppHandle) {
    let index = lock().as_ref().map(|edit| edit.index);
    if let Some(index) = index {
        focus_editor(&app, index);
    }
}

fn focus_editor<R: Runtime>(app: &AppHandle<R>, index: usize) {
    if let Some(window) = app.get_webview_window(&crate::shot::slot_label(index)) {
        let _ = window.set_focus();
    }
}

/// 保存 asks for the file first. `false` when the panel was cancelled, and the
/// editor stays.
#[tauri::command]
pub fn edit_choose_save(app: AppHandle) -> Result<bool, String> {
    let index = lock().as_ref().map(|edit| edit.index).ok_or_else(closed)?;
    let dir = save_dir(&app);
    let _ = std::fs::create_dir_all(&dir);
    let name = stamp_name();
    let chosen = on_main(&app, move || choose_save_path(&dir, &name, "保存截图", "png"))?;
    // The panel took key status; the overlay keeps the keyboard either way.
    focus_editor(&app, index);
    let mut guard = lock();
    let edit = guard.as_mut().ok_or_else(closed)?;
    edit.save_to = chosen;
    Ok(edit.save_to.is_some())
}

/// Finish the edit. The body is the selection's annotation layer as straight
/// RGBA, `rect.w × rect.h`; 原位翻译 sends none, since OCR should read the
/// original text, and 长截图 none, since it captures the screen again. Headers: `x-tip-action`, `x-tip-nonce`.
#[tauri::command]
pub fn edit_export(app: AppHandle, request: tauri::ipc::Request<'_>) -> Result<(), String> {
    let header = |name: &str| {
        request
            .headers()
            .get(name)
            .and_then(|value| value.to_str().ok())
            .map(str::to_string)
            .ok_or_else(|| format!("缺少 {name}"))
    };
    let action = header("x-tip-action")?;
    let nonce: u64 = header("x-tip-nonce")?.parse().map_err(|_| closed())?;
    let layer: &[u8] = match request.body() {
        tauri::ipc::InvokeBody::Raw(bytes) => bytes,
        _ => &[],
    };
    let (rect, anno, save_to) = {
        let guard = lock();
        let edit = guard.as_ref().filter(|edit| edit.nonce == nonce).ok_or_else(closed)?;
        (edit.session.rect, edit.session.shapes.len(), edit.save_to.clone())
    };
    let geom = crate::geom::PxRect {
        x: rect.x.max(0) as u32,
        y: rect.y.max(0) as u32,
        width: rect.w.max(0) as u32,
        height: rect.h.max(0) as u32,
    };
    if action != "translate" && action != "long" && layer.len() != geom.width as usize * geom.height as usize * 4 {
        return Err("标注图层和选区大小不一致".into());
    }
    crate::shot::log_note(&format!(
        "edit action={action} size={}x{} anno={anno}",
        geom.width, geom.height
    ));
    match action.as_str() {
        "copy" | "save" => {
            let png = crate::shot::with_edit_screen(nonce, |screen| {
                let rgba = composed(screen, geom, layer)?;
                crate::pixels::encode_png(&rgba, geom.width, geom.height)
            })
            .ok_or_else(closed)??;
            if action == "copy" {
                crate::clipboard::write_png(&png)?;
            } else {
                let path = save_to.ok_or_else(|| "还没有选择保存位置".to_string())?;
                std::fs::write(&path, &png).map_err(|err| format!("保存失败：{err}"))?;
                if let Some(parent) = path.parent() {
                    remember_dir(&app, parent);
                }
            }
            crate::shot::end_edit(&app, nonce);
            Ok(())
        }
        "ocr" => {
            let mut screen = crate::shot::end_edit(&app, nonce).ok_or_else(closed)?;
            let rgba = composed(&screen, geom, layer)?;
            burn(&mut screen, geom, &rgba);
            crate::shot::deliver(&app, ShotMode::Copy, screen, geom)
        }
        "translate" => {
            let screen = crate::shot::end_edit(&app, nonce).ok_or_else(closed)?;
            crate::shot::deliver(&app, ShotMode::InPlace, screen, geom)
        }
        "pin" => {
            let screen = crate::shot::end_edit(&app, nonce).ok_or_else(closed)?;
            let rgba = composed(&screen, geom, layer)?;
            let place = crate::pin_mac::Place {
                x: screen.origin_x + rect.x,
                y: screen.origin_y + rect.y,
                scale: screen.scale,
                max_w: f64::from(screen.width) / screen.scale * 0.9,
                max_h: f64::from(screen.height) / screen.scale * 0.9,
            };
            let handle = app.clone();
            on_loop(&app, move || crate::pin_mac::open(&handle, rgba, geom.width, geom.height, place))
        }
        "note" => {
            let screen = crate::shot::end_edit(&app, nonce).ok_or_else(closed)?;
            let rgba = composed(&screen, geom, layer)?;
            let png = crate::pixels::encode_png(&rgba, geom.width, geom.height)?;
            crate::notes::receive(
                &app,
                crate::notes::NoteOut::New {
                    png,
                    width: geom.width,
                    height: geom.height,
                    x: screen.origin_x + rect.x,
                    y: screen.origin_y + rect.y,
                    scale: screen.scale,
                },
            );
            Ok(())
        }
        "long" => {
            let screen = crate::shot::end_edit(&app, nonce).ok_or_else(closed)?;
            let monitor = crate::shot::monitor_for(&app, &screen);
            let handle = app.clone();
            on_loop(&app, move || crate::longshot::start(&handle, monitor, geom))
        }
        _ => Err(format!("未知操作 {action}")),
    }
}

/// Leave the page's IPC call first; windows are made from the event loop, as
/// for 录屏. The editor is gone by then, so a failure is a toast.
fn on_loop<R: Runtime>(app: &AppHandle<R>, body: impl FnOnce() -> Result<(), String> + Send + 'static) -> Result<(), String> {
    let handle = app.clone();
    app.run_on_main_thread(move || {
        if let Err(err) = body() {
            crate::window::show_toast(&handle, err, None);
        }
    })
    .map_err(|err| err.to_string())
}

/// The captured selection as RGBA with the layer blended over it.
fn composed(
    screen: &crate::screenshot::FrozenScreen,
    rect: crate::geom::PxRect,
    layer: &[u8],
) -> Result<Vec<u8>, String> {
    let mut rgba = crate::pixels::crop_bgra_as_rgba(&screen.bgra, screen.width, screen.height, rect)?;
    blend_over(&mut rgba, layer)?;
    Ok(rgba)
}

/// Straight-alpha `layer` over opaque `base`, both RGBA of the same size.
fn blend_over(base: &mut [u8], layer: &[u8]) -> Result<(), String> {
    if base.len() != layer.len() {
        return Err("标注图层和选区大小不一致".into());
    }
    for (dst, src) in base.chunks_exact_mut(4).zip(layer.chunks_exact(4)) {
        let alpha = u32::from(src[3]);
        if alpha == 0 {
            continue;
        }
        for channel in 0..3 {
            let mixed = u32::from(src[channel]) * alpha + u32::from(dst[channel]) * (255 - alpha);
            dst[channel] = ((mixed + 127) / 255) as u8;
        }
    }
    Ok(())
}

/// Write the composed selection back into the frame, so OCR reads the marks
/// the user drew over it, as on Windows.
fn burn(screen: &mut crate::screenshot::FrozenScreen, rect: crate::geom::PxRect, rgba: &[u8]) {
    let stride = screen.width as usize * 4;
    let row = rect.width as usize * 4;
    for line in 0..rect.height as usize {
        let src = &rgba[line * row..(line + 1) * row];
        let start = (rect.y as usize + line) * stride + rect.x as usize * 4;
        let Some(dst) = screen.bgra.get_mut(start..start + row) else {
            return;
        };
        for (out, pixel) in dst.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
            out[0] = pixel[2];
            out[1] = pixel[1];
            out[2] = pixel[0];
            out[3] = 255;
        }
    }
}

fn config_file<R: Runtime>(app: &AppHandle<R>) -> Option<PathBuf> {
    app.path().app_config_dir().ok().map(|dir| dir.join("config.json"))
}

/// Last folder saved to this run, then the configured one, then ~/Pictures/Tip.
pub(crate) fn save_dir<R: Runtime>(app: &AppHandle<R>) -> PathBuf {
    if let Some(dir) = SAVE_DIR.lock().unwrap_or_else(|err| err.into_inner()).clone() {
        return dir;
    }
    let configured = config_file(app)
        .and_then(|file| crate::config::load_from(&file).ok())
        .map(|config| config.annotate_save_dir.trim().to_string())
        .unwrap_or_default();
    if !configured.is_empty() {
        return PathBuf::from(configured);
    }
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    home.join("Pictures").join("Tip")
}

pub(crate) fn remember_dir<R: Runtime>(app: &AppHandle<R>, dir: &Path) {
    if dir.as_os_str().is_empty() {
        return;
    }
    *SAVE_DIR.lock().unwrap_or_else(|err| err.into_inner()) = Some(dir.to_path_buf());
    let Some(file) = config_file(app) else {
        return;
    };
    let Ok(mut config) = crate::config::load_from(&file) else {
        return;
    };
    config.annotate_save_dir = dir.to_string_lossy().to_string();
    let _ = crate::config::save_to(&file, &config);
}

fn ns_str(text: &str) -> cocoa::base::id {
    use cocoa::base::nil;
    use cocoa::foundation::NSString;
    unsafe { NSString::alloc(nil).init_str(text) }
}

fn ns_release(object: cocoa::base::id) {
    use objc::{msg_send, sel, sel_impl};
    if !object.is_null() {
        unsafe {
            let _: () = msg_send![object, release];
        }
    }
}

/// `Tip-YYYYMMDD-HHMMSS.png` in local time, like the Windows editor.
pub(crate) fn stamp_name() -> String {
    use cocoa::base::id;
    use objc::{class, msg_send, sel, sel_impl};

    let stamp = unsafe {
        let formatter: id = msg_send![class!(NSDateFormatter), new];
        let posix = ns_str("en_US_POSIX");
        let locale: id = msg_send![class!(NSLocale), localeWithLocaleIdentifier: posix];
        let _: () = msg_send![formatter, setLocale: locale];
        let pattern = ns_str("yyyyMMdd-HHmmss");
        let _: () = msg_send![formatter, setDateFormat: pattern];
        let now: id = msg_send![class!(NSDate), date];
        let text: id = msg_send![formatter, stringFromDate: now];
        let stamp = rust_string(text);
        ns_release(pattern);
        ns_release(posix);
        ns_release(formatter);
        stamp
    };
    format!("Tip-{}.png", stamp.unwrap_or_else(|| "screenshot".into()))
}

fn rust_string(value: cocoa::base::id) -> Option<String> {
    use cocoa::foundation::NSString;
    if value.is_null() {
        return None;
    }
    let ptr = unsafe { value.UTF8String() };
    if ptr.is_null() {
        return None;
    }
    Some(unsafe { std::ffi::CStr::from_ptr(ptr) }.to_string_lossy().into_owned())
}

/// The system save panel, modal. Its level is above the floating overlays.
/// `ext` is the only file type offered, such as `png`.
pub(crate) fn choose_save_path(dir: &Path, name: &str, title: &str, ext: &str) -> Option<PathBuf> {
    use cocoa::base::{YES, id};
    use objc::{class, msg_send, sel, sel_impl};

    /// `NSModalResponseOK`.
    const OK: isize = 1;
    unsafe {
        let panel: id = msg_send![class!(NSSavePanel), savePanel];
        if panel.is_null() {
            return None;
        }
        let title = ns_str(title);
        let field = ns_str(name);
        let folder = ns_str(&dir.to_string_lossy());
        let ext = ns_str(ext);
        let _: () = msg_send![panel, setTitle: title];
        let _: () = msg_send![panel, setNameFieldStringValue: field];
        let url: id = msg_send![class!(NSURL), fileURLWithPath: folder isDirectory: YES];
        let _: () = msg_send![panel, setDirectoryURL: url];
        let types: id = msg_send![class!(NSArray), arrayWithObject: ext];
        let _: () = msg_send![panel, setAllowedFileTypes: types];
        let _: () = msg_send![panel, setCanCreateDirectories: YES];
        let response: isize = msg_send![panel, runModal];
        for object in [title, field, folder, ext] {
            ns_release(object);
        }
        if response != OK {
            return None;
        }
        let chosen: id = msg_send![panel, URL];
        if chosen.is_null() {
            return None;
        }
        let path: id = msg_send![chosen, path];
        rust_string(path).map(PathBuf::from)
    }
}

/// AppKit panels run on the main thread. A sync command already does.
fn on_main<R: Runtime, T: Send + 'static>(
    app: &AppHandle<R>,
    body: impl FnOnce() -> T + Send + 'static,
) -> Result<T, String> {
    use objc::{class, msg_send, sel, sel_impl};
    let main: bool = unsafe { msg_send![class!(NSThread), isMainThread] };
    if main {
        return Ok(body());
    }
    let (send, recv) = std::sync::mpsc::channel();
    app.run_on_main_thread(move || {
        let _ = send.send(body());
    })
    .map_err(|err| err.to_string())?;
    recv.recv().map_err(|err| err.to_string())
}

fn double_click_ms() -> u128 {
    use objc::{class, msg_send, sel, sel_impl};
    let seconds: f64 = unsafe { msg_send![class!(NSEvent), doubleClickInterval] };
    if seconds.is_finite() && seconds > 0.0 {
        (seconds * 1000.0) as u128
    } else {
        500
    }
}

#[cfg(test)]
mod tests {
    use super::{blend_over, burn};

    #[test]
    fn a_clear_layer_keeps_the_captured_pixels() {
        let mut base = vec![10, 20, 30, 255, 200, 100, 50, 255];
        blend_over(&mut base, &[255, 0, 0, 0, 0, 0, 255, 255]).unwrap();
        assert_eq!(base, vec![10, 20, 30, 255, 0, 0, 255, 255]);
    }

    #[test]
    fn a_translucent_mark_mixes_with_the_frame() {
        let mut base = vec![0, 0, 0, 255];
        blend_over(&mut base, &[255, 255, 255, 128]).unwrap();
        assert_eq!(base, vec![128, 128, 128, 255]);
        assert!(blend_over(&mut base, &[0; 8]).is_err());
    }

    #[test]
    fn burn_writes_bgra_inside_the_rect_only() {
        let mut screen = crate::screenshot::FrozenScreen {
            name: String::new(),
            origin_x: 0,
            origin_y: 0,
            width: 2,
            height: 2,
            scale: 1.0,
            bgra: vec![0; 16],
        };
        let rect = crate::geom::PxRect { x: 1, y: 1, width: 1, height: 1 };
        burn(&mut screen, rect, &[1, 2, 3, 255]);
        assert_eq!(&screen.bgra[12..16], &[3, 2, 1, 255]);
        assert!(screen.bgra[..12].iter().all(|byte| *byte == 0));
    }
}
