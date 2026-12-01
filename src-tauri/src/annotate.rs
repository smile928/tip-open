//! Screenshot editor model. Geometry only: the Windows overlay paints it, and
//! on macOS the webview overlay paints the view `annotate_mac` derives from it.
//!
//! 截图翻译 / 原位翻译 / OCR never construct a [`Session`]. Their mouse-up still
//! confirms immediately. Long screenshot and recording are later.

use std::sync::atomic::{AtomicU32, Ordering};

/// `WM_APP` + n. Shared with the overlay keyboard hook.
pub const MSG_CANCEL: u32 = 0x8001;
pub const MSG_UNDO: u32 = 0x8002;
pub const MSG_REDO: u32 = 0x8003;
pub const MSG_SAVE: u32 = 0x8004;
pub const MSG_COPY: u32 = 0x8005;
pub const MSG_TEXT_COMMIT: u32 = 0x8006;
pub const MSG_TEXT_CANCEL: u32 = 0x8007;
pub const MSG_DELETE: u32 = 0x8008;
/// Posted by the low-level hook. `wparam` is the virtual key, `lparam` packs the scan code and modifiers.
pub const MSG_KEY: u32 = 0x8009;
/// Posted by the low-level hook for every key while the editor is open. `wparam` is the virtual key.
/// `lparam` is `(scan & 0xFF) | (down << 8)`.
pub const MSG_RAW: u32 = 0x800A;

/// What an editor shortcut should do. `EndText` only happens while a text box is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditorCmd {
    Undo,
    Redo,
    Delete,
    /// Enter copies the composited image and closes.
    Copy,
    Save,
    Cancel,
    EndText,
    /// Ctrl+C. The overlay copies the selected annotation, or the image when nothing is selected.
    CopyMark,
    Paste,
    Duplicate,
}

/// Shortcut from a virtual key and a hardware scan code.
///
/// Letter keys match the layout's virtual key, and also the physical scan code
/// when the virtual key is an IME packet (`VK_PROCESSKEY`) rather than Z/Y/S.
/// Delete, Backspace, and Esc are not character keys, so both identities count.
/// While `typing` is set, only Esc is a command; Delete, Backspace, and Ctrl+Z
/// stay with the text box.
pub fn editor_command(vk: u32, scan: u32, ctrl: bool, shift: bool, typing: bool) -> Option<EditorCmd> {
    let scan = scan & 0xFF;
    if is_esc(vk, scan) {
        return Some(if typing { EditorCmd::EndText } else { EditorCmd::Cancel });
    }
    if typing {
        return None;
    }
    if ctrl && is_z(vk, scan) {
        return Some(if shift { EditorCmd::Redo } else { EditorCmd::Undo });
    }
    if ctrl && is_y(vk, scan) {
        return Some(EditorCmd::Redo);
    }
    if ctrl && is_s(vk, scan) {
        return Some(EditorCmd::Save);
    }
    if ctrl && is_c(vk, scan) {
        return Some(EditorCmd::CopyMark);
    }
    if ctrl && is_v(vk, scan) {
        return Some(EditorCmd::Paste);
    }
    if ctrl && is_d(vk, scan) {
        return Some(EditorCmd::Duplicate);
    }
    if is_enter(vk, scan) {
        return Some(EditorCmd::Copy);
    }
    if is_delete(vk, scan) || is_back(vk, scan) {
        return Some(EditorCmd::Delete);
    }
    None
}

/// Log name for a shortcut key, including keys that are deliberately not handled.
pub fn editor_key_name(vk: u32, scan: u32, ctrl: bool, shift: bool) -> Option<&'static str> {
    let scan = scan & 0xFF;
    if is_esc(vk, scan) {
        return Some("esc");
    }
    if is_back(vk, scan) {
        return Some("backspace");
    }
    if is_delete(vk, scan) {
        return Some("delete");
    }
    if ctrl && is_z(vk, scan) {
        return Some(if shift { "ctrl+shift+z" } else { "ctrl+z" });
    }
    if ctrl && is_y(vk, scan) {
        return Some("ctrl+y");
    }
    if ctrl && is_s(vk, scan) {
        return Some("ctrl+s");
    }
    if ctrl && is_c(vk, scan) {
        return Some("ctrl+c");
    }
    if ctrl && is_v(vk, scan) {
        return Some("ctrl+v");
    }
    if ctrl && is_d(vk, scan) {
        return Some("ctrl+d");
    }
    if is_enter(vk, scan) {
        return Some("enter");
    }
    None
}

fn is_esc(vk: u32, scan: u32) -> bool {
    vk == 0x1B || scan == 0x01
}

fn is_back(vk: u32, scan: u32) -> bool {
    vk == 0x08 || scan == 0x0E
}

fn is_enter(vk: u32, scan: u32) -> bool {
    vk == 0x0D || scan == 0x1C
}

fn is_delete(vk: u32, scan: u32) -> bool {
    if vk == 0x2E {
        return true;
    }
    // VK_S is 0x53, the same number as the Delete scan code. Don't mix them.
    vk != 0x53 && scan == 0x53
}

fn is_z(vk: u32, scan: u32) -> bool {
    if vk == 0x5A {
        return true;
    }
    if matches!(vk, 0x59 | 0x53 | 0x2E | 0x08 | 0x1B | 0x0D) {
        return false;
    }
    scan == 0x2C
}

fn is_y(vk: u32, scan: u32) -> bool {
    if vk == 0x59 {
        return true;
    }
    if matches!(vk, 0x5A | 0x53 | 0x2E | 0x08 | 0x1B | 0x0D) {
        return false;
    }
    scan == 0x15
}

fn is_s(vk: u32, scan: u32) -> bool {
    if vk == 0x53 {
        return true;
    }
    if matches!(vk, 0x5A | 0x59 | 0x43 | 0x56 | 0x44 | 0x2E | 0x08 | 0x1B | 0x0D) {
        return false;
    }
    scan == 0x1F
}

fn is_c(vk: u32, scan: u32) -> bool {
    if vk == 0x43 {
        return true;
    }
    // Scan 0x2E is physical C. VK_DELETE is also 0x2E, so a real Delete key is not C.
    if matches!(vk, 0x5A | 0x59 | 0x53 | 0x56 | 0x44 | 0x2E | 0x08 | 0x1B | 0x0D) {
        return false;
    }
    scan == 0x2E
}

fn is_v(vk: u32, scan: u32) -> bool {
    if vk == 0x56 {
        return true;
    }
    if matches!(vk, 0x5A | 0x59 | 0x53 | 0x43 | 0x44 | 0x2E | 0x08 | 0x1B | 0x0D) {
        return false;
    }
    scan == 0x2F
}

fn is_d(vk: u32, scan: u32) -> bool {
    if vk == 0x44 {
        return true;
    }
    if matches!(vk, 0x5A | 0x59 | 0x53 | 0x43 | 0x56 | 0x2E | 0x08 | 0x1B | 0x0D) {
        return false;
    }
    scan == 0x20
}

/// `edit hook installed ok=<0|1> err=<GetLastError> thread=<id>`
pub fn hook_installed_line(ok: bool, err: u32, thread: u32) -> String {
    format!("edit hook installed ok={} err={err} thread={thread}", u8::from(ok))
}

/// `edit raw vk=<n> scan=<n> down=<0|1>`
pub fn raw_key_line(vk: u32, scan: u32, down: bool) -> String {
    format!("edit raw vk={vk} scan={} down={}", scan & 0xFF, u8::from(down))
}

/// Foreground and focus windows compared with the editor window.
pub fn focus_probe_line(
    fg: bool,
    fore: u64,
    fore_class: &str,
    focus: u64,
    focus_class: &str,
    ours: u64,
    ours_class: &str,
) -> String {
    format!(
        "edit focus fg={} fore={fore:x} class={fore_class} focus={focus:x} class={focus_class} ours={ours:x} class={ours_class}",
        u8::from(fg)
    )
}

/// Webview `keydown` forwarded through the editor invoke.
pub fn web_key_line(key: &str, code: &str, ctrl: bool, shift: bool, alt: bool) -> String {
    format!(
        "edit web key={} code={} ctrl={} shift={} alt={}",
        log_token(key),
        log_token(code),
        u8::from(ctrl),
        u8::from(shift),
        u8::from(alt)
    )
}

fn log_token(text: &str) -> String {
    let token: String = text
        .chars()
        .map(|ch| if ch.is_control() || ch.is_whitespace() { '_' } else { ch })
        .take(40)
        .collect();
    if token.is_empty() { "_".to_string() } else { token }
}

/// Two deliveries of the same shortcut (hook plus the focused window) inside this
/// many milliseconds are one action. `GetTickCount` wraps; the subtract does too.
pub fn shortcut_is_repeat(previous_token: u32, previous_tick: u32, token: u32, tick: u32) -> bool {
    previous_token == token && tick.wrapping_sub(previous_tick) < 25
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct PxRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl PxRect {
    pub fn contains(self, x: i32, y: i32) -> bool {
        x >= self.x && y >= self.y && x < self.x.saturating_add(self.w) && y < self.y.saturating_add(self.h)
    }

    pub fn right(self) -> i32 {
        self.x.saturating_add(self.w)
    }

    pub fn bottom(self) -> i32 {
        self.y.saturating_add(self.h)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Rect,
    Ellipse,
    Arrow,
    Line,
    Pen,
    Marker,
    Mosaic,
    Text,
    Badge,
}

impl Tool {
    pub fn tip(self) -> &'static str {
        match self {
            Self::Rect => "矩形",
            Self::Ellipse => "椭圆",
            Self::Arrow => "箭头",
            Self::Line => "直线",
            Self::Pen => "画笔",
            Self::Marker => "荧光笔",
            Self::Mosaic => "马赛克",
            Self::Text => "文字",
            Self::Badge => "序号标注",
        }
    }

    pub fn draws(self) -> bool {
        !matches!(self, Self::Text)
    }
}

pub const TOOLS: [Tool; 9] = [
    Tool::Rect,
    Tool::Ellipse,
    Tool::Arrow,
    Tool::Line,
    Tool::Pen,
    Tool::Marker,
    Tool::Mosaic,
    Tool::Text,
    Tool::Badge,
];

/// 红, 橙, 黄, 绿, 蓝, 白, 黑. Order matches the designer toolbar.
pub const COLORS: [(u8, u8, u8); 7] = [
    (0xef, 0x44, 0x44),
    (0xf9, 0x73, 0x16),
    (0xea, 0xb3, 0x08),
    (0x22, 0xc5, 0x5e),
    (0x3b, 0x82, 0xf6),
    (0xff, 0xff, 0xff),
    (0x18, 0x18, 0x1b),
];

/// Seed for ChooseColor before the user has confirmed a custom colour.
pub const DEFAULT_CUSTOM: u32 = 0x003B_82F6;

static LAST_CUSTOM: AtomicU32 = AtomicU32::new(DEFAULT_CUSTOM);

pub fn last_custom() -> u32 {
    LAST_CUSTOM.load(Ordering::Relaxed) & 0x00FF_FFFF
}

pub fn remember_custom(rgb: u32) -> u32 {
    let rgb = rgb & 0x00FF_FFFF;
    LAST_CUSTOM.store(rgb, Ordering::Relaxed);
    rgb
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Btn {
    Tool(Tool),
    Undo,
    Redo,
    Copy,
    Save,
    Pin,
    Long,
    Ocr,
    Translate,
    /// 便利贴: the selection becomes a sticky note on the desktop.
    Note,
    /// The primary action of a note's picture editor: write it back to the note.
    Apply,
    Cancel,
    Color(usize),
    /// Opens the native colour dialog. Not a stroke colour by itself.
    Picker,
    Size(usize),
}

impl Btn {
    pub fn tip(self) -> &'static str {
        match self {
            Self::Tool(tool) => tool.tip(),
            Self::Undo => "撤销",
            Self::Redo => "重做",
            Self::Copy => "完成并复制",
            Self::Save => "保存",
            Self::Pin => "置顶",
            Self::Long => "长截图",
            Self::Ocr => "识别文字",
            Self::Translate => "原位翻译",
            Self::Note => "便利贴",
            Self::Apply => "完成并保存到便签",
            Self::Cancel => "取消",
            Self::Color(index) => ["红", "橙", "黄", "绿", "蓝", "白", "黑"][index.min(COLORS.len() - 1)],
            Self::Picker => "自定义调色板",
            Self::Size(_) => "粗细",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    Copy,
    Save,
    Pin,
    Long,
    Ocr,
    Translate,
    Note,
    Apply,
    Cancel,
}

impl Btn {
    fn action(self) -> Option<Act> {
        match self {
            Self::Copy => Some(Act::Copy),
            Self::Save => Some(Act::Save),
            Self::Pin => Some(Act::Pin),
            Self::Long => Some(Act::Long),
            Self::Ocr => Some(Act::Ocr),
            Self::Translate => Some(Act::Translate),
            Self::Note => Some(Act::Note),
            Self::Apply => Some(Act::Apply),
            Self::Cancel => Some(Act::Cancel),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Handle {
    Nw,
    N,
    Ne,
    E,
    Se,
    S,
    Sw,
    W,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Shape {
    Rect {
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        color: u32,
        width: i32,
    },
    Ellipse {
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        color: u32,
        width: i32,
    },
    Arrow {
        x0: i32,
        y0: i32,
        x1: i32,
        y1: i32,
        color: u32,
        width: i32,
    },
    Line {
        x0: i32,
        y0: i32,
        x1: i32,
        y1: i32,
        color: u32,
        width: i32,
    },
    Pen {
        pts: Vec<(i32, i32)>,
        color: u32,
        width: i32,
    },
    Marker {
        pts: Vec<(i32, i32)>,
        color: u32,
        width: i32,
    },
    Mosaic {
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        block: i32,
    },
    Text {
        x: i32,
        y: i32,
        text: String,
        color: u32,
        size: i32,
    },
    Badge {
        x: i32,
        y: i32,
        n: u32,
        color: u32,
        radius: i32,
    },
}

#[derive(Debug, Clone)]
pub struct ToolButton {
    pub id: Btn,
    pub rect: PxRect,
    pub tip: &'static str,
}

#[derive(Debug, Clone)]
pub struct Toolbar {
    pub bar: PxRect,
    pub sub: Option<PxRect>,
    pub buttons: Vec<ToolButton>,
    pub above: bool,
    /// 1px separators. Coordinates are physical pixels.
    pub dividers: Vec<PxRect>,
    /// Dark well behind the three size marks.
    pub size_well: Option<PxRect>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    Button(Btn),
    Handle(Handle),
    ShapeHandle(Handle),
    /// An end of the selected arrow or line: 0 is the tail, 1 the head.
    ShapeEnd(usize),
    Shape(usize),
    Inside,
    Outside,
}

#[derive(Clone, Copy)]
enum Kind {
    Draw,
    MoveShape,
    MoveSel,
    Resize,
    ResizeShape,
    DragEnd,
    Button,
}

fn gesture_kind(gesture: &Gesture) -> Kind {
    match gesture {
        Gesture::Draw { .. } => Kind::Draw,
        Gesture::MoveShape { .. } => Kind::MoveShape,
        Gesture::MoveSel { .. } => Kind::MoveSel,
        Gesture::Resize { .. } => Kind::Resize,
        Gesture::ResizeShape { .. } => Kind::ResizeShape,
        Gesture::DragEnd { .. } => Kind::DragEnd,
        Gesture::Button { .. } => Kind::Button,
    }
}

#[derive(Debug)]
enum Gesture {
    Draw {
        tool: Tool,
        origin: (i32, i32),
        points: Vec<(i32, i32)>,
        current: (i32, i32),
    },
    MoveShape {
        index: usize,
        last: (i32, i32),
        moved: bool,
    },
    MoveSel {
        grab_x: i32,
        grab_y: i32,
    },
    Resize {
        handle: Handle,
        base: PxRect,
    },
    ResizeShape {
        index: usize,
        handle: Handle,
        base_bounds: PxRect,
        base_shape: Shape,
        moved: bool,
    },
    DragEnd {
        index: usize,
        end: usize,
        moved: bool,
    },
    Button {
        id: Btn,
        rect: PxRect,
    },
}

pub struct Session {
    pub rect: PxRect,
    /// `None` until the user picks a tool. Dragging inside the selection then moves it.
    pub tool: Option<Tool>,
    /// Index into [`COLORS`], or `COLORS.len()` when [`Self::custom`] is active.
    pub color: usize,
    /// Last custom colour, `0x00RRGGBB`. Remembered for the process.
    pub custom: u32,
    pub size: usize,
    pub shapes: Vec<Shape>,
    pub selected: Option<usize>,
    pub hover: Option<Btn>,
    undo: Vec<Vec<Shape>>,
    redo: Vec<Vec<Shape>>,
    /// Internal annotation clipboard. Not the system clipboard.
    clipboard: Option<Shape>,
    next_badge: u32,
    screen_w: i32,
    screen_h: i32,
    scale: f64,
    gesture: Option<Gesture>,
    snapshotted: bool,
    /// A sticky note's picture: the selection is the picture and cannot move
    /// or resize, and the toolbar ends in 保存到便签 / 保存 / 取消.
    fixed: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Release {
    Idle,
    Fired(Act),
    Undo,
    Redo,
    PlaceText { x: i32, y: i32, size: i32, color: u32 },
    /// The custom-colour button. The overlay opens ChooseColor after dropping its lock.
    PickColor,
}

impl Session {
    pub fn new(rect: PxRect, screen_w: i32, screen_h: i32, scale: f64) -> Self {
        Self {
            rect: clamp_rect(rect, screen_w, screen_h, 8),
            tool: None,
            color: 0,
            custom: last_custom(),
            size: 1,
            shapes: Vec::new(),
            selected: None,
            hover: None,
            undo: Vec::new(),
            redo: Vec::new(),
            clipboard: None,
            next_badge: 1,
            screen_w,
            screen_h,
            scale: if scale.is_finite() && scale > 0.0 { scale } else { 1.0 },
            gesture: None,
            snapshotted: false,
            fixed: false,
        }
    }

    /// The editor over a sticky note's picture, placed at `rect`.
    pub fn for_note(rect: PxRect, screen_w: i32, screen_h: i32, scale: f64) -> Self {
        Self { fixed: true, ..Self::new(rect, screen_w, screen_h, scale) }
    }

    pub fn fixed(&self) -> bool {
        self.fixed
    }

    /// The filled button; Enter and a double click run it too.
    pub fn primary(&self) -> Btn {
        if self.fixed { Btn::Apply } else { Btn::Copy }
    }

    pub fn primary_act(&self) -> Act {
        if self.fixed { Act::Apply } else { Act::Copy }
    }

    pub fn toolbar(&self) -> Toolbar {
        layout_toolbar(self.rect, self.screen_w, self.screen_h, self.scale, self.tool, self.fixed)
    }

    /// The selection is being moved or resized. The toolbar hides until the
    /// button comes up, so only the selection repaints while it follows the mouse.
    pub fn reshaping(&self) -> bool {
        matches!(self.gesture, Some(Gesture::MoveSel { .. } | Gesture::Resize { .. }))
    }

    /// No button is held down.
    pub fn idle(&self) -> bool {
        self.gesture.is_none()
    }

    /// Everything the gesture in progress paints that the next move can
    /// change: the draft being drawn, or the annotation being moved or resized
    /// with its handles. `None` for gestures that change more than that.
    pub fn gesture_bounds(&self) -> Option<PxRect> {
        let shape = match self.gesture.as_ref()? {
            Gesture::Draw { .. } => self.draft()?,
            Gesture::MoveShape { index, .. } | Gesture::ResizeShape { index, .. } | Gesture::DragEnd { index, .. } => {
                self.shapes.get(*index)?.clone()
            }
            _ => return None,
        };
        // Handles sit on the bounds.
        let handle = (8.0 * self.scale).round() as i32 + 2;
        Some(inflate(bounds(&shape), handle))
    }

    pub fn stroke_px(&self) -> i32 {
        widths(self.scale)[self.size.min(2)]
    }

    pub fn font_px(&self) -> i32 {
        fonts(self.scale)[self.size.min(2)]
    }

    pub fn block_px(&self) -> i32 {
        blocks(self.scale)[self.size.min(2)]
    }

    pub fn color_rgb(&self) -> u32 {
        if self.color >= COLORS.len() {
            return self.custom & 0x00FF_FFFF;
        }
        let (r, g, b) = COLORS[self.color];
        (u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b)
    }

    pub fn custom_color(&self) -> u32 {
        self.custom & 0x00FF_FFFF
    }

    pub fn using_custom(&self) -> bool {
        self.color >= COLORS.len()
    }

    /// Selects the custom colour and remembers it for the next ChooseColor.
    pub fn apply_custom(&mut self, rgb: u32) {
        self.custom = remember_custom(rgb);
        self.color = COLORS.len();
    }

    pub fn scale_factor(&self) -> f64 {
        self.scale
    }

    pub fn draft(&self) -> Option<Shape> {
        let Gesture::Draw { tool, origin, points, current } = self.gesture.as_ref()? else {
            return None;
        };
        draft_shape(*tool, *origin, points, *current, self.color_rgb(), self.stroke_px(), self.font_px(), self.block_px(), self.next_badge, self.scale)
    }

    pub fn pointer_move(&mut self, x: i32, y: i32) -> bool {
        let bar = self.toolbar();
        self.hover = bar.buttons.iter().find(|button| button.rect.contains(x, y)).map(|button| button.id);
        let Some(kind) = self.gesture.as_ref().map(gesture_kind) else {
            return false;
        };
        match kind {
            Kind::Draw => {
                let rect = self.rect;
                let (x, y) = clamp_pt(x, y, rect);
                let Some(Gesture::Draw { points, current, tool, .. }) = self.gesture.as_mut() else {
                    return false;
                };
                *current = (x, y);
                if matches!(tool, Tool::Pen | Tool::Marker) {
                    let last = points.last().copied().unwrap_or((x, y));
                    if (x - last.0).abs() + (y - last.1).abs() >= 1 {
                        points.push((x, y));
                    }
                }
                true
            }
            Kind::MoveShape => {
                let Some(Gesture::MoveShape { index, last, moved }) = self.gesture.as_ref() else {
                    return false;
                };
                let (index, last, moved) = (*index, *last, *moved);
                let dx = x - last.0;
                let dy = y - last.1;
                if dx == 0 && dy == 0 {
                    return false;
                }
                if !moved && !self.snapshotted {
                    self.snapshot();
                    self.snapshotted = true;
                }
                let rect = self.rect;
                let adjustment = self.shapes.get(index).map(|shape| clamp_delta(bounds(shape), rect, dx, dy));
                if let Some((dx, dy)) = adjustment {
                    if let Some(shape) = self.shapes.get_mut(index) {
                        nudge(shape, dx, dy);
                    }
                }
                if let Some(Gesture::MoveShape { last, moved, .. }) = self.gesture.as_mut() {
                    *last = (x, y);
                    *moved = true;
                }
                true
            }
            Kind::MoveSel => {
                let Some(Gesture::MoveSel { grab_x, grab_y }) = self.gesture.as_ref() else {
                    return false;
                };
                let (grab_x, grab_y) = (*grab_x, *grab_y);
                let mut next = self.rect;
                next.x = x - grab_x;
                next.y = y - grab_y;
                self.rect = clamp_rect(next, self.screen_w, self.screen_h, 8);
                true
            }
            Kind::Resize => {
                let Some(Gesture::Resize { handle, base }) = self.gesture.as_ref() else {
                    return false;
                };
                let (handle, base) = (*handle, *base);
                self.rect = clamp_rect(resized(base, handle, x, y), self.screen_w, self.screen_h, 8);
                true
            }
            Kind::ResizeShape => {
                let Some(Gesture::ResizeShape { index, handle, base_bounds, base_shape, moved }) = self.gesture.as_ref() else {
                    return false;
                };
                let (index, handle, base_bounds, moved) = (*index, *handle, *base_bounds, *moved);
                let base_shape = base_shape.clone();
                let sel = self.rect;
                let next = resize_inside(base_bounds, handle, x, y, sel);
                if next == base_bounds && !moved {
                    return false;
                }
                if !moved && !self.snapshotted {
                    self.snapshot();
                    self.snapshotted = true;
                }
                let mut shape = scale_shape(&base_shape, base_bounds, next);
                pull_inside(&mut shape, sel);
                if let Some(slot) = self.shapes.get_mut(index) {
                    *slot = shape;
                }
                if let Some(Gesture::ResizeShape { moved, .. }) = self.gesture.as_mut() {
                    *moved = true;
                }
                true
            }
            Kind::DragEnd => {
                let Some(Gesture::DragEnd { index, end, moved }) = self.gesture.as_ref() else {
                    return false;
                };
                let (index, end, moved) = (*index, *end, *moved);
                let point = clamp_pt(x, y, self.rect);
                let Some(ends) = self.shapes.get(index).and_then(endpoints) else {
                    return false;
                };
                if ends[end] == point {
                    return false;
                }
                if !moved && !self.snapshotted {
                    self.snapshot();
                    self.snapshotted = true;
                }
                if let Some(shape) = self.shapes.get_mut(index) {
                    set_endpoint(shape, end, point);
                }
                if let Some(Gesture::DragEnd { moved, .. }) = self.gesture.as_mut() {
                    *moved = true;
                }
                true
            }
            Kind::Button => false,
        }
    }

    pub fn pointer_down(&mut self, x: i32, y: i32) {
        self.gesture = None;
        self.snapshotted = false;
        let bar = self.toolbar();
        if let Some(button) = bar.buttons.iter().find(|button| button.rect.contains(x, y)) {
            self.gesture = Some(Gesture::Button { id: button.id, rect: button.rect });
            return;
        }
        if let (Some(index), Some(end)) = (self.selected, self.shape_end_at(x, y)) {
            self.gesture = Some(Gesture::DragEnd { index, end, moved: false });
            return;
        }
        let handle_r = (7.0 * self.scale).round().max(6.0) as i32;
        if let Some(handle) = hit_handle(self.rect, x, y, handle_r).filter(|_| !self.fixed) {
            self.gesture = Some(Gesture::Resize { handle, base: self.rect });
            self.selected = None;
            return;
        }
        if let Some(handle) = self.shape_handle_at(x, y) {
            if let Some(index) = self.selected {
                if let Some(base_shape) = self.shapes.get(index).cloned() {
                    let base_bounds = bounds(&base_shape);
                    self.gesture = Some(Gesture::ResizeShape {
                        index,
                        handle,
                        base_bounds,
                        base_shape,
                        moved: false,
                    });
                }
            }
            return;
        }
        if let Some(index) = self.hit_shape(x, y) {
            self.selected = Some(index);
            self.gesture = Some(Gesture::MoveShape { index, last: (x, y), moved: false });
            return;
        }
        if let Some(handle) = edge_handle(self.rect, x, y, handle_r).filter(|_| !self.fixed) {
            self.gesture = Some(Gesture::Resize { handle, base: self.rect });
            self.selected = None;
            return;
        }
        let bar_hit = bar.bar.contains(x, y) || bar.sub.is_some_and(|sub| sub.contains(x, y));
        if bar_hit {
            return;
        }
        if !self.rect.contains(x, y) {
            return;
        }
        if self.tool == Some(Tool::Text) {
            return;
        }
        if let Some(tool) = self.tool.filter(|tool| tool.draws()) {
            let origin = if tool == Tool::Badge {
                let radius = (14.0 * self.scale).round().max(10.0) as i32;
                clamp_badge(x, y, radius, self.rect)
            } else {
                clamp_pt(x, y, self.rect)
            };
            self.gesture = Some(Gesture::Draw {
                tool,
                origin,
                points: vec![origin],
                current: origin,
            });
            return;
        }
        self.selected = None;
        if self.fixed {
            return;
        }
        self.gesture = Some(Gesture::MoveSel {
            grab_x: x - self.rect.x,
            grab_y: y - self.rect.y,
        });
    }

    pub fn pointer_up(&mut self, x: i32, y: i32) -> Release {
        let gesture = self.gesture.take();
        self.snapshotted = false;
        let Some(gesture) = gesture else {
            return Release::Idle;
        };
        match gesture {
            Gesture::Button { id, rect } => {
                if !rect.contains(x, y) {
                    return Release::Idle;
                }
                match id {
                    Btn::Tool(tool) => {
                        self.tool = Some(tool);
                        self.selected = None;
                        Release::Idle
                    }
                    Btn::Color(index) => {
                        if index < COLORS.len() {
                            self.color = index;
                        }
                        Release::Idle
                    }
                    Btn::Size(index) => {
                        self.size = index.min(2);
                        Release::Idle
                    }
                    Btn::Picker => Release::PickColor,
                    Btn::Undo => {
                        self.undo();
                        Release::Undo
                    }
                    Btn::Redo => {
                        self.redo();
                        Release::Redo
                    }
                    other => other.action().map(Release::Fired).unwrap_or(Release::Idle),
                }
            }
            Gesture::Draw { tool, origin, points, current } => {
                if tool == Tool::Text {
                    return Release::Idle;
                }
                let Some(mut shape) = draft_shape(tool, origin, &points, current, self.color_rgb(), self.stroke_px(), self.font_px(), self.block_px(), self.next_badge, self.scale) else {
                    return Release::Idle;
                };
                pull_inside(&mut shape, self.rect);
                if !shape_is_real(&shape) || accidental_click(&shape, self.scale) {
                    self.resolve_click(origin.0, origin.1, current.0, current.1);
                    return Release::Idle;
                }
                self.snapshot();
                if matches!(shape, Shape::Badge { .. }) {
                    self.next_badge = self.next_badge.saturating_add(1);
                }
                self.shapes.push(shape);
                self.selected = Some(self.shapes.len() - 1);
                Release::Idle
            }
            Gesture::MoveShape { .. }
            | Gesture::MoveSel { .. }
            | Gesture::Resize { .. }
            | Gesture::ResizeShape { .. }
            | Gesture::DragEnd { .. } => Release::Idle,
        }
    }

    /// Text tool click inside the selection, when the press did not hit chrome.
    pub fn text_anchor(&self, x: i32, y: i32) -> Option<Release> {
        if self.tool != Some(Tool::Text) || !self.rect.contains(x, y) {
            return None;
        }
        if self.toolbar().buttons.iter().any(|button| button.rect.contains(x, y)) {
            return None;
        }
        if hit_handle(self.rect, x, y, (7.0 * self.scale).round().max(6.0) as i32).is_some() {
            return None;
        }
        if self.shape_end_at(x, y).is_some() || self.shape_handle_at(x, y).is_some() {
            return None;
        }
        if self.hit_shape(x, y).is_some() {
            return None;
        }
        Some(Release::PlaceText {
            x,
            y,
            size: self.font_px(),
            color: self.color_rgb(),
        })
    }

    pub fn add_text(&mut self, x: i32, y: i32, text: String, size: i32, color: u32) {
        let text = text.trim().to_string();
        if text.is_empty() {
            return;
        }
        self.snapshot();
        let (x, y) = clamp_pt(x, y, self.rect);
        let mut shape = Shape::Text { x, y, text, color, size };
        pull_inside(&mut shape, self.rect);
        self.shapes.push(shape);
        self.selected = Some(self.shapes.len() - 1);
    }

    pub fn undo(&mut self) -> bool {
        let Some(prev) = self.undo.pop() else {
            return false;
        };
        self.redo.push(std::mem::replace(&mut self.shapes, prev));
        if self.redo.len() > 40 {
            self.redo.remove(0);
        }
        self.selected = None;
        self.gesture = None;
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo.pop() else {
            return false;
        };
        self.undo.push(std::mem::replace(&mut self.shapes, next));
        self.selected = None;
        self.gesture = None;
        true
    }

    /// Copy the selected annotation into the internal clipboard.
    pub fn copy_selected(&mut self) -> bool {
        let Some(index) = self.selected else {
            return false;
        };
        let Some(shape) = self.shapes.get(index).cloned() else {
            self.selected = None;
            return false;
        };
        self.clipboard = Some(shape);
        true
    }

    /// Paste the internal clipboard, shifted about 16px and clamped inside the selection.
    pub fn paste_clipboard(&mut self) -> bool {
        let Some(source) = self.clipboard.clone() else {
            return false;
        };
        let step = paste_step(self.scale);
        let mut shape = source;
        nudge(&mut shape, step, step);
        pull_inside(&mut shape, self.rect);
        self.snapshot();
        self.clipboard = Some(shape.clone());
        self.shapes.push(shape);
        self.selected = Some(self.shapes.len() - 1);
        true
    }

    /// Ctrl+D. Duplicate the selection the same way a paste would.
    pub fn duplicate_selected(&mut self) -> bool {
        self.copy_selected() && self.paste_clipboard()
    }

    pub fn delete_selected(&mut self) -> bool {
        let Some(index) = self.selected else {
            return false;
        };
        if index >= self.shapes.len() {
            self.selected = None;
            return false;
        }
        self.snapshot();
        self.shapes.remove(index);
        self.selected = None;
        true
    }

    pub fn hit(&self, x: i32, y: i32) -> Hit {
        if let Some(button) = self.toolbar().buttons.iter().find(|button| button.rect.contains(x, y)) {
            return Hit::Button(button.id);
        }
        if let Some(end) = self.shape_end_at(x, y) {
            return Hit::ShapeEnd(end);
        }
        let handle_r = (7.0 * self.scale).round().max(6.0) as i32;
        if let Some(handle) = hit_handle(self.rect, x, y, handle_r).filter(|_| !self.fixed) {
            return Hit::Handle(handle);
        }
        if let Some(handle) = self.shape_handle_at(x, y) {
            return Hit::ShapeHandle(handle);
        }
        if let Some(index) = self.hit_shape(x, y) {
            return Hit::Shape(index);
        }
        if let Some(handle) = edge_handle(self.rect, x, y, handle_r).filter(|_| !self.fixed) {
            return Hit::Handle(handle);
        }
        if self.rect.contains(x, y) {
            return Hit::Inside;
        }
        Hit::Outside
    }

    fn hit_shape(&self, x: i32, y: i32) -> Option<usize> {
        self.hit_shape_pad(x, y, hit_band(self.scale))
    }

    pub fn over_toolbar(&self, x: i32, y: i32) -> bool {
        let bar = self.toolbar();
        bar.bar.contains(x, y) || bar.sub.is_some_and(|sub| sub.contains(x, y))
    }

    fn hit_shape_pad(&self, x: i32, y: i32, pad: i32) -> Option<usize> {
        self.shapes.iter().enumerate().rev().find_map(|(index, shape)| shape_hit(shape, x, y, pad).then_some(index))
    }

    /// A short press selects the annotation under the cursor instead of starting a new one.
    fn resolve_click(&mut self, x0: i32, y0: i32, x1: i32, y1: i32) {
        let pad = (14.0 * self.scale).round().max(12.0) as i32;
        if let Some(index) = self.hit_shape_pad(x1, y1, pad).or_else(|| self.hit_shape_pad(x0, y0, pad)) {
            self.selected = Some(index);
        } else {
            self.selected = None;
        }
    }

    fn shape_handle_at(&self, x: i32, y: i32) -> Option<Handle> {
        let index = self.selected?;
        let shape = self.shapes.get(index)?;
        if endpoints(shape).is_some() {
            return None;
        }
        let radius = (6.0 * self.scale).round().max(5.0) as i32;
        hit_handle(bounds(shape), x, y, radius)
    }

    /// The end of the selected arrow or line under the cursor. Drawn as
    /// [`end_handle_px`] dots but grabbed from a little further out.
    fn shape_end_at(&self, x: i32, y: i32) -> Option<usize> {
        let ends = endpoints(self.shapes.get(self.selected?)?)?;
        let reach = f64::from((10.0 * self.scale).round().max(8.0) as i32);
        let dist = |(px, py): (i32, i32)| f64::from(px - x).hypot(f64::from(py - y));
        // The head first: on a short arrow the two reaches overlap.
        [1, 0].into_iter().filter(|&end| dist(ends[end]) <= reach).min_by(|&a, &b| dist(ends[a]).total_cmp(&dist(ends[b])))
    }

    /// The ends of the selected arrow or line, drawn as round handles
    /// instead of a box.
    pub fn selected_ends(&self) -> Option<[(i32, i32); 2]> {
        endpoints(self.shapes.get(self.selected?)?)
    }

    fn snapshot(&mut self) {
        self.undo.push(self.shapes.clone());
        if self.undo.len() > 40 {
            self.undo.remove(0);
        }
        self.redo.clear();
    }
}

pub fn widths(scale: f64) -> [i32; 3] {
    [2.0, 4.0, 8.0].map(|css| (css * scale).round().max(1.0) as i32)
}

pub fn fonts(scale: f64) -> [i32; 3] {
    [18.0, 28.0, 44.0].map(|css| (css * scale).round().max(10.0) as i32)
}

pub fn blocks(scale: f64) -> [i32; 3] {
    [8.0, 14.0, 22.0].map(|css| (css * scale).round().max(4.0) as i32)
}

/// An arrow annotation: a dart head (a sharp tip, swept-back wings, a notch
/// between them) on a shaft with round ends. `ShotEditor.tsx` draws the same.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ArrowGeom {
    pub tail: (f64, f64),
    /// Where the shaft ends, inside the head.
    pub neck: (f64, f64),
    /// Tip, one wing, the notch, the other wing.
    pub head: [(f64, f64); 4],
}

pub fn arrow_geom(x0: i32, y0: i32, x1: i32, y1: i32, width: i32) -> ArrowGeom {
    let w = f64::from(width.max(2));
    let (tx, ty) = (f64::from(x1), f64::from(y1));
    let (dx, dy) = (tx - f64::from(x0), ty - f64::from(y0));
    let len = dx.hypot(dy);
    let (ux, uy) = if len < 0.5 { (1.0, 0.0) } else { (dx / len, dy / len) };
    // A short arrow keeps its proportions with a smaller head.
    let head = (w * 4.0 + 10.0).min((len * 0.7).max(w * 2.0));
    let half = head * 0.38;
    let back = |d: f64| (tx - ux * d, ty - uy * d);
    let (bx, by) = back(head);
    ArrowGeom {
        tail: (f64::from(x0), f64::from(y0)),
        neck: back(head * 0.5),
        head: [(tx, ty), (bx - uy * half, by + ux * half), back(head * 0.7), (bx + uy * half, by - ux * half)],
    }
}

/// Tail and head of an arrow or line. Other shapes resize by their box.
pub fn endpoints(shape: &Shape) -> Option<[(i32, i32); 2]> {
    match *shape {
        Shape::Arrow { x0, y0, x1, y1, .. } | Shape::Line { x0, y0, x1, y1, .. } => Some([(x0, y0), (x1, y1)]),
        _ => None,
    }
}

fn set_endpoint(shape: &mut Shape, end: usize, (x, y): (i32, i32)) {
    if let Shape::Arrow { x0, y0, x1, y1, .. } | Shape::Line { x0, y0, x1, y1, .. } = shape {
        if end == 0 {
            (*x0, *y0) = (x, y);
        } else {
            (*x1, *y1) = (x, y);
        }
    }
}

/// Radius of the round handle on each end of a selected arrow or line.
/// `ShotEditor.tsx` uses the same.
pub fn end_handle_px(scale: f64) -> i32 {
    (5.0 * scale).round().clamp(4.0, 10.0) as i32
}

pub fn bounds(shape: &Shape) -> PxRect {
    match *shape {
        Shape::Rect { x, y, w, h, width, .. } | Shape::Ellipse { x, y, w, h, width, .. } => inflate(PxRect { x, y, w, h }, width),
        Shape::Mosaic { x, y, w, h, .. } => PxRect { x, y, w, h },
        Shape::Arrow { x0, y0, x1, y1, width, .. } => {
            let geom = arrow_geom(x0, y0, x1, y1, width);
            let pts: Vec<(i32, i32)> = std::iter::once(geom.tail)
                .chain(geom.head)
                .map(|(x, y)| (x.round() as i32, y.round() as i32))
                .collect();
            inflate(rect_of_points(&pts), (width / 2 + 2).max(8))
        }
        Shape::Line { x0, y0, x1, y1, width, .. } => inflate(rect_of_points(&[(x0, y0), (x1, y1)]), width.max(8)),
        Shape::Pen { ref pts, width, .. } | Shape::Marker { ref pts, width, .. } => inflate(rect_of_points(pts), width.max(4)),
        Shape::Text { x, y, ref text, size, .. } => {
            let lines: Vec<&str> = if text.is_empty() { vec![""] } else { text.split('\n').collect() };
            let cols = lines.iter().map(|line| line.chars().count()).max().unwrap_or(1).max(1) as i32;
            let rows = lines.len().max(1) as i32;
            let line_h = (size as f64 * 1.3).round() as i32;
            PxRect { x, y, w: cols * size, h: line_h * rows }
        }
        Shape::Badge { x, y, radius, .. } => PxRect {
            x: x - radius,
            y: y - radius,
            w: radius * 2,
            h: radius * 2,
        },
    }
}

fn inflate(rect: PxRect, pad: i32) -> PxRect {
    PxRect {
        x: rect.x - pad,
        y: rect.y - pad,
        w: rect.w + pad * 2,
        h: rect.h + pad * 2,
    }
}

fn rect_of_points(pts: &[(i32, i32)]) -> PxRect {
    let Some((mut min_x, mut min_y)) = pts.first().copied() else {
        return PxRect { x: 0, y: 0, w: 0, h: 0 };
    };
    let (mut max_x, mut max_y) = (min_x, min_y);
    for (x, y) in pts.iter().copied() {
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x);
        max_y = max_y.max(y);
    }
    PxRect { x: min_x, y: min_y, w: (max_x - min_x).max(1), h: (max_y - min_y).max(1) }
}

fn hit_band(scale: f64) -> i32 {
    (6.0 * scale).round().max(6.0) as i32
}

fn paste_step(scale: f64) -> i32 {
    (16.0 * scale).round().max(16.0) as i32
}

fn shape_hit(shape: &Shape, x: i32, y: i32, pad: i32) -> bool {
    match shape {
        Shape::Line { x0, y0, x1, y1, width, .. } | Shape::Arrow { x0, y0, x1, y1, width, .. } => {
            dist_seg(x, y, *x0, *y0, *x1, *y1) <= f64::from(pad.max(*width / 2).max(1))
        }
        Shape::Pen { pts, width, .. } | Shape::Marker { pts, width, .. } => {
            let limit = f64::from(pad.max(*width / 2).max(1));
            pts.windows(2).any(|pair| dist_seg(x, y, pair[0].0, pair[0].1, pair[1].0, pair[1].1) <= limit)
                || pts.iter().any(|pt| (pt.0 - x).abs().max((pt.1 - y).abs()) <= pad)
        }
        Shape::Rect { x: rx, y: ry, w, h, width, .. } | Shape::Ellipse { x: rx, y: ry, w, h, width, .. } => {
            let band = pad.max(*width / 2).max(1);
            if matches!(shape, Shape::Ellipse { .. }) {
                ellipse_ring(x, y, *rx, *ry, *w, *h, band)
            } else {
                stroke_ring(*rx, *ry, rx.saturating_add(*w), ry.saturating_add(*h), band, x, y)
            }
        }
        other => bounds(other).contains(x, y) || inflate(bounds(other), pad).contains(x, y),
    }
}

/// True when the point is within `band` of the rectangle edge, and not deep in the interior.
fn stroke_ring(left: i32, top: i32, right: i32, bottom: i32, band: i32, x: i32, y: i32) -> bool {
    if right < left || bottom < top {
        return false;
    }
    if x < left - band || y < top - band || x > right + band || y > bottom + band {
        return false;
    }
    let inner_l = left + band;
    let inner_t = top + band;
    let inner_r = right - band;
    let inner_b = bottom - band;
    if inner_r <= inner_l || inner_b <= inner_t {
        return true;
    }
    x <= inner_l || x >= inner_r || y <= inner_t || y >= inner_b
}

fn ellipse_ring(px: i32, py: i32, x: i32, y: i32, w: i32, h: i32, band: i32) -> bool {
    if w <= 0 || h <= 0 {
        return false;
    }
    let cx = f64::from(x) + f64::from(w) / 2.0;
    let cy = f64::from(y) + f64::from(h) / 2.0;
    let rx = (f64::from(w) / 2.0).max(1.0);
    let ry = (f64::from(h) / 2.0).max(1.0);
    let dx = f64::from(px) - cx;
    let dy = f64::from(py) - cy;
    let band = f64::from(band.max(1));
    let outer = (dx / (rx + band)).powi(2) + (dy / (ry + band)).powi(2);
    if outer > 1.0 {
        return false;
    }
    if rx <= band || ry <= band {
        return true;
    }
    let inner = (dx / (rx - band)).powi(2) + (dy / (ry - band)).powi(2);
    inner >= 1.0
}

fn dist_seg(px: i32, py: i32, x0: i32, y0: i32, x1: i32, y1: i32) -> f64 {
    let (px, py) = (f64::from(px), f64::from(py));
    let (x0, y0, x1, y1) = (f64::from(x0), f64::from(y0), f64::from(x1), f64::from(y1));
    let dx = x1 - x0;
    let dy = y1 - y0;
    let len2 = dx * dx + dy * dy;
    if len2 < 0.01 {
        return (px - x0).hypot(py - y0);
    }
    let t = ((px - x0) * dx + (py - y0) * dy) / len2;
    let t = t.clamp(0.0, 1.0);
    (px - (x0 + t * dx)).hypot(py - (y0 + t * dy))
}

fn accidental_click(shape: &Shape, scale: f64) -> bool {
    let limit = (8.0 * scale).round().max(8.0) as i32;
    match shape {
        Shape::Rect { w, h, .. } | Shape::Ellipse { w, h, .. } | Shape::Mosaic { w, h, .. } => *w < limit && *h < limit,
        Shape::Line { x0, y0, x1, y1, .. } | Shape::Arrow { x0, y0, x1, y1, .. } => (x1 - x0).abs() + (y1 - y0).abs() < limit,
        Shape::Pen { pts, .. } | Shape::Marker { pts, .. } => {
            let reach = rect_of_points(pts);
            reach.w < limit && reach.h < limit
        }
        Shape::Text { .. } | Shape::Badge { .. } => false,
    }
}

fn shape_is_real(shape: &Shape) -> bool {
    match shape {
        Shape::Rect { w, h, .. } | Shape::Ellipse { w, h, .. } | Shape::Mosaic { w, h, .. } => *w >= 2 && *h >= 2,
        Shape::Line { x0, y0, x1, y1, .. } | Shape::Arrow { x0, y0, x1, y1, .. } => (x1 - x0).abs() + (y1 - y0).abs() >= 2,
        Shape::Pen { pts, .. } | Shape::Marker { pts, .. } => pts.len() >= 2 || pts.len() == 1,
        Shape::Text { text, .. } => !text.trim().is_empty(),
        Shape::Badge { .. } => true,
    }
}

fn draft_shape(
    tool: Tool,
    origin: (i32, i32),
    points: &[(i32, i32)],
    current: (i32, i32),
    color: u32,
    width: i32,
    _font: i32,
    block: i32,
    badge: u32,
    scale: f64,
) -> Option<Shape> {
    let (x, y, w, h) = normalized(origin.0, origin.1, current.0, current.1);
    Some(match tool {
        Tool::Rect => Shape::Rect { x, y, w, h, color, width },
        Tool::Ellipse => Shape::Ellipse { x, y, w, h, color, width },
        Tool::Mosaic => Shape::Mosaic { x, y, w, h, block },
        Tool::Arrow => Shape::Arrow { x0: origin.0, y0: origin.1, x1: current.0, y1: current.1, color, width },
        Tool::Line => Shape::Line { x0: origin.0, y0: origin.1, x1: current.0, y1: current.1, color, width },
        Tool::Pen => Shape::Pen { pts: points.to_vec(), color, width },
        Tool::Marker => Shape::Marker {
            pts: points.to_vec(),
            color,
            width: (width * 4).max(8),
        },
        Tool::Badge => {
            let radius = (14.0 * scale).round().max(10.0) as i32;
            Shape::Badge { x: origin.0, y: origin.1, n: badge, color, radius }
        }
        Tool::Text => return None,
    })
}

fn normalized(x0: i32, y0: i32, x1: i32, y1: i32) -> (i32, i32, i32, i32) {
    let left = x0.min(x1);
    let top = y0.min(y1);
    (left, top, (x0 - x1).abs(), (y0 - y1).abs())
}

pub(crate) fn translate(shape: &Shape, dx: i32, dy: i32) -> Shape {
    let mut shape = shape.clone();
    nudge(&mut shape, dx, dy);
    shape
}

fn nudge(shape: &mut Shape, dx: i32, dy: i32) {
    match shape {
        Shape::Rect { x, y, .. } | Shape::Ellipse { x, y, .. } | Shape::Mosaic { x, y, .. } | Shape::Text { x, y, .. } => {
            *x += dx;
            *y += dy;
        }
        Shape::Arrow { x0, y0, x1, y1, .. } | Shape::Line { x0, y0, x1, y1, .. } => {
            *x0 += dx;
            *y0 += dy;
            *x1 += dx;
            *y1 += dy;
        }
        Shape::Pen { pts, .. } | Shape::Marker { pts, .. } => {
            for pt in pts {
                pt.0 += dx;
                pt.1 += dy;
            }
        }
        Shape::Badge { x, y, .. } => {
            *x += dx;
            *y += dy;
        }
    }
}

fn clamp_pt(x: i32, y: i32, rect: PxRect) -> (i32, i32) {
    (x.clamp(rect.x, rect.right()), y.clamp(rect.y, rect.bottom()))
}

fn clamp_badge(x: i32, y: i32, radius: i32, rect: PxRect) -> (i32, i32) {
    let radius = radius.max(0);
    if rect.w <= radius * 2 || rect.h <= radius * 2 {
        return (rect.x + rect.w / 2, rect.y + rect.h / 2);
    }
    let min_x = rect.x + radius;
    let max_x = rect.right() - radius;
    let min_y = rect.y + radius;
    let max_y = rect.bottom() - radius;
    (x.clamp(min_x, max_x), y.clamp(min_y, max_y))
}

/// Keep a shape's bounds inside `sel` when it fits. An oversized shape can only
/// move in the direction that reduces how far it already sticks out.
fn clamp_delta(bounds: PxRect, sel: PxRect, dx: i32, dy: i32) -> (i32, i32) {
    (
        clamp_axis(bounds.x, bounds.w, sel.x, sel.w, dx),
        clamp_axis(bounds.y, bounds.h, sel.y, sel.h, dy),
    )
}

fn clamp_axis(pos: i32, size: i32, origin: i32, limit: i32, delta: i32) -> i32 {
    if limit <= 0 {
        return 0;
    }
    let end = pos.saturating_add(size);
    let sel_end = origin.saturating_add(limit);
    if size >= limit {
        if delta > 0 {
            if end >= sel_end { 0 } else { delta.min((origin - pos).max(0)) }
        } else if delta < 0 {
            if pos <= origin { 0 } else { delta.max(sel_end - end) }
        } else {
            0
        }
    } else {
        delta.clamp(origin - pos, sel_end - end)
    }
}

fn pull_inside(shape: &mut Shape, sel: PxRect) {
    let (dx, dy) = clamp_delta(bounds(shape), sel, 0, 0);
    if dx != 0 || dy != 0 {
        nudge(shape, dx, dy);
    }
}

fn resize_inside(base: PxRect, handle: Handle, x: i32, y: i32, sel: PxRect) -> PxRect {
    if sel.w < 1 || sel.h < 1 {
        return base;
    }
    let min_w = 8.min(sel.w).max(1);
    let min_h = 8.min(sel.h).max(1);
    let x = x.clamp(sel.x, sel.right());
    let y = y.clamp(sel.y, sel.bottom());
    let mut left = base.x.clamp(sel.x, (sel.right() - min_w).max(sel.x));
    let mut right = base.right().clamp((sel.x + min_w).min(sel.right()), sel.right());
    let mut top = base.y.clamp(sel.y, (sel.bottom() - min_h).max(sel.y));
    let mut bottom = base.bottom().clamp((sel.y + min_h).min(sel.bottom()), sel.bottom());
    if right < left + min_w {
        right = (left + min_w).min(sel.right());
        left = (right - min_w).max(sel.x);
    }
    if bottom < top + min_h {
        bottom = (top + min_h).min(sel.bottom());
        top = (bottom - min_h).max(sel.y);
    }
    match handle {
        Handle::W | Handle::Nw | Handle::Sw => left = x.min(right - min_w).max(sel.x),
        Handle::E | Handle::Ne | Handle::Se => right = x.max(left + min_w).min(sel.right()),
        _ => {}
    }
    match handle {
        Handle::N | Handle::Nw | Handle::Ne => top = y.min(bottom - min_h).max(sel.y),
        Handle::S | Handle::Sw | Handle::Se => bottom = y.max(top + min_h).min(sel.bottom()),
        _ => {}
    }
    PxRect { x: left, y: top, w: (right - left).max(1), h: (bottom - top).max(1) }
}

/// `shape` drawn over `from`, redrawn over `to` as if the whole picture had
/// been scaled: unlike a handle drag, stroke widths and mosaic blocks grow too.
pub fn rescale(shape: &Shape, from: PxRect, to: PxRect) -> Shape {
    if from.w <= 0 || from.h <= 0 {
        return shape.clone();
    }
    let factor = f64::from(to.w) / f64::from(from.w);
    let grow = |v: i32| ((f64::from(v) * factor).round() as i32).max(1);
    let mx = |v: i32| map_axis(v, from.x, from.w, to.x, to.w);
    let my = |v: i32| map_axis(v, from.y, from.h, to.y, to.h);
    let mut out = match shape {
        Shape::Pen { pts, color, width } => Shape::Pen {
            pts: pts.iter().map(|&(x, y)| (mx(x), my(y))).collect(),
            color: *color,
            width: *width,
        },
        Shape::Marker { pts, color, width } => Shape::Marker {
            pts: pts.iter().map(|&(x, y)| (mx(x), my(y))).collect(),
            color: *color,
            width: *width,
        },
        other => scale_shape(other, from, to),
    };
    match &mut out {
        Shape::Rect { width, .. }
        | Shape::Ellipse { width, .. }
        | Shape::Arrow { width, .. }
        | Shape::Line { width, .. }
        | Shape::Pen { width, .. }
        | Shape::Marker { width, .. } => *width = grow(*width),
        Shape::Mosaic { block, .. } => *block = grow(*block),
        Shape::Text { .. } | Shape::Badge { .. } => {}
    }
    out
}

fn scale_shape(shape: &Shape, from: PxRect, to: PxRect) -> Shape {
    if from.w <= 0 || from.h <= 0 {
        return shape.clone();
    }
    let mx = |v: i32| map_axis(v, from.x, from.w, to.x, to.w);
    let my = |v: i32| map_axis(v, from.y, from.h, to.y, to.h);
    match shape {
        Shape::Rect { x, y, w, h, color, width } => {
            let (x2, y2) = (mx(*x), my(*y));
            Shape::Rect {
                x: x2,
                y: y2,
                w: (mx(x + w) - x2).max(1),
                h: (my(y + h) - y2).max(1),
                color: *color,
                width: *width,
            }
        }
        Shape::Ellipse { x, y, w, h, color, width } => {
            let (x2, y2) = (mx(*x), my(*y));
            Shape::Ellipse {
                x: x2,
                y: y2,
                w: (mx(x + w) - x2).max(1),
                h: (my(y + h) - y2).max(1),
                color: *color,
                width: *width,
            }
        }
        Shape::Mosaic { x, y, w, h, block } => {
            let (x2, y2) = (mx(*x), my(*y));
            Shape::Mosaic {
                x: x2,
                y: y2,
                w: (mx(x + w) - x2).max(1),
                h: (my(y + h) - y2).max(1),
                block: *block,
            }
        }
        Shape::Arrow { x0, y0, x1, y1, color, width } => Shape::Arrow {
            x0: mx(*x0),
            y0: my(*y0),
            x1: mx(*x1),
            y1: my(*y1),
            color: *color,
            width: *width,
        },
        Shape::Line { x0, y0, x1, y1, color, width } => Shape::Line {
            x0: mx(*x0),
            y0: my(*y0),
            x1: mx(*x1),
            y1: my(*y1),
            color: *color,
            width: *width,
        },
        Shape::Pen { pts, color, width } => {
            let (pts, width) = scale_stroke(pts, *width, from, to);
            Shape::Pen { pts, color: *color, width }
        }
        Shape::Marker { pts, color, width } => {
            let (pts, width) = scale_stroke(pts, *width, from, to);
            Shape::Marker { pts, color: *color, width }
        }
        Shape::Text { x, y, text, color, size } => {
            let size = ((*size as i64 * i64::from(to.h)) / i64::from(from.h.max(1))).clamp(8, 400) as i32;
            Shape::Text { x: mx(*x), y: my(*y), text: text.clone(), color: *color, size }
        }
        Shape::Badge { x, y, n, color, radius } => {
            let radius = ((*radius as i64 * i64::from(to.w.min(to.h))) / i64::from(from.w.min(from.h).max(1))).clamp(4, 400) as i32;
            Shape::Badge { x: mx(*x), y: my(*y), n: *n, color: *color, radius }
        }
    }
}

/// Fits a freehand stroke drawn in `from` (its [`bounds`]) to `to`. Across a
/// direction the stroke is thin in, like the height of a straight highlight,
/// the box is mostly stroke width, so that is what grows or shrinks.
fn scale_stroke(pts: &[(i32, i32)], width: i32, from: PxRect, to: PxRect) -> (Vec<(i32, i32)>, i32) {
    let inner = rect_of_points(pts);
    let thin_x = inner.w < width * 2;
    let thin_y = inner.h < width * 2;
    let fx = f64::from(to.w) / f64::from(from.w.max(1));
    let fy = f64::from(to.h) / f64::from(from.h.max(1));
    let factor = match (thin_x, thin_y) {
        (true, true) => fx.max(fy),
        (true, false) => fx,
        (false, true) => fy,
        (false, false) => 1.0,
    };
    let pad = width.max(4);
    let width = (f64::from(width) * factor).round().clamp(1.0, 400.0) as i32;
    // A thin direction keeps the points' spread round the middle; the rest
    // map the stroke's centre line onto the box less the old width, so
    // thickening does not shorten it.
    let axis = |v: i32, thin: bool, from0: i32, from_len: i32, to0: i32, to_len: i32| {
        if thin {
            let centre = f64::from(to0) + f64::from(to_len) / 2.0;
            let offset = f64::from(v) - (f64::from(from0) + f64::from(from_len) / 2.0);
            (centre + offset * factor).round() as i32
        } else {
            map_axis(v, from0, from_len, to0 + pad, (to_len - 2 * pad).max(0))
        }
    };
    let pts = pts
        .iter()
        .map(|&(x, y)| (axis(x, thin_x, inner.x, inner.w, to.x, to.w), axis(y, thin_y, inner.y, inner.h, to.y, to.h)))
        .collect();
    (pts, width)
}

fn map_axis(v: i32, from0: i32, from_len: i32, to0: i32, to_len: i32) -> i32 {
    if from_len == 0 {
        return to0;
    }
    to0 + ((i64::from(v - from0) * i64::from(to_len)) / i64::from(from_len)) as i32
}

fn hit_handle(rect: PxRect, x: i32, y: i32, radius: i32) -> Option<Handle> {
    let points = [
        (Handle::Nw, rect.x, rect.y),
        (Handle::N, rect.x + rect.w / 2, rect.y),
        (Handle::Ne, rect.right(), rect.y),
        (Handle::E, rect.right(), rect.y + rect.h / 2),
        (Handle::Se, rect.right(), rect.bottom()),
        (Handle::S, rect.x + rect.w / 2, rect.bottom()),
        (Handle::Sw, rect.x, rect.bottom()),
        (Handle::W, rect.x, rect.y + rect.h / 2),
    ];
    points.into_iter().find(|(_, hx, hy)| (x - hx).abs() <= radius && (y - hy).abs() <= radius).map(|(handle, _, _)| handle)
}

fn edge_handle(rect: PxRect, x: i32, y: i32, pad: i32) -> Option<Handle> {
    if !near_border(rect, x, y, pad) {
        return None;
    }
    let left = (x - rect.x).abs();
    let right = (rect.right() - x).abs();
    let top = (y - rect.y).abs();
    let bottom = (rect.bottom() - y).abs();
    let near_h = left.min(right) <= pad;
    let near_v = top.min(bottom) <= pad;
    let on_left = left <= right;
    let on_top = top <= bottom;
    Some(match (near_h, near_v, on_left, on_top) {
        (true, true, true, true) => Handle::Nw,
        (true, true, false, true) => Handle::Ne,
        (true, true, true, false) => Handle::Sw,
        (true, true, false, false) => Handle::Se,
        (false, true, _, true) => Handle::N,
        (false, true, _, false) => Handle::S,
        (true, false, true, _) => Handle::W,
        (true, false, false, _) => Handle::E,
        _ => return None,
    })
}

fn near_border(rect: PxRect, x: i32, y: i32, pad: i32) -> bool {
    let outer = inflate(rect, pad);
    let inner = PxRect {
        x: rect.x + pad,
        y: rect.y + pad,
        w: (rect.w - pad * 2).max(0),
        h: (rect.h - pad * 2).max(0),
    };
    outer.contains(x, y) && !inner.contains(x, y)
}

fn resized(base: PxRect, handle: Handle, x: i32, y: i32) -> PxRect {
    let mut left = base.x;
    let mut top = base.y;
    let mut right = base.right();
    let mut bottom = base.bottom();
    match handle {
        Handle::W | Handle::Nw | Handle::Sw => left = x,
        Handle::E | Handle::Ne | Handle::Se => right = x,
        _ => {}
    }
    match handle {
        Handle::N | Handle::Nw | Handle::Ne => top = y,
        Handle::S | Handle::Sw | Handle::Se => bottom = y,
        _ => {}
    }
    if right < left {
        std::mem::swap(&mut left, &mut right);
    }
    if bottom < top {
        std::mem::swap(&mut top, &mut bottom);
    }
    PxRect { x: left, y: top, w: (right - left).max(8), h: (bottom - top).max(8) }
}

fn clamp_rect(rect: PxRect, screen_w: i32, screen_h: i32, min: i32) -> PxRect {
    let mut w = rect.w.max(min);
    let mut h = rect.h.max(min);
    if screen_w > min {
        w = w.min(screen_w);
    }
    if screen_h > min {
        h = h.min(screen_h);
    }
    let max_x = (screen_w - w).max(0);
    let max_y = (screen_h - h).max(0);
    PxRect { x: rect.x.clamp(0, max_x), y: rect.y.clamp(0, max_y), w, h }
}

fn dip(css: f64, scale: f64) -> i32 {
    (css * scale).round().max(1.0) as i32
}

struct PlacedBar {
    width: i32,
    height: i32,
    buttons: Vec<ToolButton>,
    dividers: Vec<PxRect>,
}

/// Main row at the designer sizes: 32px buttons, 2px inside a group, an 17px
/// slot (8 + 1 + 8) where the 1px separator sits. Coordinates are relative to
/// the bar's top-left.
fn place_main(btn: i32, scale: f64, fixed: bool) -> PlacedBar {
    let inner = dip(2.0, scale);
    let pad_x = dip(8.0, scale);
    let pad_y = dip(5.0, scale);
    let sep_side = dip(8.0, scale);
    let div_w = dip(1.0, scale).max(1);
    let actions = if fixed {
        vec![Btn::Apply, Btn::Save, Btn::Cancel]
    } else {
        vec![Btn::Copy, Btn::Save, Btn::Pin, Btn::Long, Btn::Ocr, Btn::Translate, Btn::Note, Btn::Cancel]
    };
    let groups: [Vec<Btn>; 3] = [TOOLS.into_iter().map(Btn::Tool).collect(), vec![Btn::Undo, Btn::Redo], actions];
    let mut buttons = Vec::new();
    let mut dividers = Vec::new();
    let mut cursor = pad_x;
    let height = btn + pad_y * 2;
    let div_h = dip(20.0, scale).min(height - 4).max(1);
    for (gi, group) in groups.iter().enumerate() {
        for (bi, id) in group.iter().copied().enumerate() {
            buttons.push(ToolButton {
                id,
                rect: PxRect { x: cursor, y: pad_y, w: btn, h: btn },
                tip: id.tip(),
            });
            cursor += btn;
            if bi + 1 != group.len() {
                cursor += inner;
            }
        }
        if gi + 1 != groups.len() {
            cursor += sep_side;
            dividers.push(PxRect {
                x: cursor,
                y: (height - div_h) / 2,
                w: div_w,
                h: div_h,
            });
            cursor += div_w + sep_side;
        }
    }
    PlacedBar { width: cursor + pad_x, height, buttons, dividers }
}

fn layout_toolbar(sel: PxRect, screen_w: i32, screen_h: i32, scale: f64, tool: Option<Tool>, fixed: bool) -> Toolbar {
    let margin = dip(8.0, scale).max(4);
    let limit = (screen_w - margin * 2).max(18);
    let mut btn = dip(32.0, scale).clamp(18, 96);
    let mut placed = place_main(btn, scale, fixed);
    while placed.width > limit && btn > 18 {
        btn -= 1;
        placed = place_main(btn, scale, fixed);
    }
    let width = placed.width;
    let height = placed.height;
    let row_gap = dip(10.0, scale);
    let gap_sel = dip(10.0, scale).max(6);
    let dot = dip(18.0, scale);
    let dot_gap = dip(7.0, scale);
    let picker = dip(20.0, scale);
    let sub_pad_x = dip(12.0, scale);
    let sub_pad_y = dip(5.0, scale);
    let size_w = dip(26.0, scale);
    let size_h = dip(24.0, scale);
    let size_gap = dip(2.0, scale);
    let well_pad = dip(2.0, scale);
    let well_w = well_pad * 2 + size_w * 3 + size_gap * 2;
    let well_h = well_pad * 2 + size_h;
    let sub_h = sub_pad_y * 2 + well_h.max(dot).max(picker);
    let stack = height + row_gap + sub_h;
    let mut above = sel.bottom() + gap_sel + stack + margin > screen_h && sel.y > stack + margin;
    let mut bar_y = if above { sel.y - gap_sel - height } else { sel.bottom() + gap_sel };
    if !above && bar_y + stack > screen_h - margin && sel.y > stack {
        above = true;
        bar_y = sel.y - gap_sel - height;
    }
    bar_y = bar_y.clamp(margin, (screen_h - height - margin).max(margin));
    let mut bar_x = sel.x + (sel.w - width) / 2;
    bar_x = bar_x.clamp(margin, (screen_w - width - margin).max(margin));
    let bar = PxRect { x: bar_x, y: bar_y, w: width, h: height };
    let mut buttons = placed.buttons;
    let mut dividers = placed.dividers;
    for button in &mut buttons {
        button.rect.x += bar_x;
        button.rect.y += bar_y;
    }
    for line in &mut dividers {
        line.x += bar_x;
        line.y += bar_y;
    }

    // The colour row sits on the far side of the main bar from the selection;
    // when that side has no room (a full-screen selection pins the bar to the
    // screen edge) it goes on the other side so it never falls off-screen.
    let sub_above_y = bar.y - row_gap - sub_h;
    let sub_below_y = bar.bottom() + row_gap;
    let below_fits = sub_below_y + sub_h <= screen_h;
    let above_fits = sub_above_y >= 0;
    let sub_y = if (above && above_fits) || (!above && !below_fits && above_fits) { sub_above_y } else { sub_below_y };
    let color_w = dot * COLORS.len() as i32 + dot_gap * (COLORS.len() as i32 - 1) + dot_gap + picker;
    let div_w = dip(1.0, scale).max(1);
    let between = dip(12.0, scale) + dip(2.0, scale) + div_w + dip(2.0, scale) + dip(12.0, scale);
    let sub_w = sub_pad_x * 2 + color_w + between + well_w;
    let mut sub_x = bar.x + (bar.w - sub_w) / 2;
    sub_x = sub_x.clamp(margin, (screen_w - sub_w - margin).max(margin));
    let sub = if sub_y >= 0 && sub_y + sub_h <= screen_h {
        Some(PxRect { x: sub_x, y: sub_y, w: sub_w.min((screen_w - sub_x).max(1)), h: sub_h })
    } else {
        None
    };
    let mut size_well = None;
    if sub.is_some() {
        let mut sx = sub_x + sub_pad_x;
        let sy = sub_y + (sub_h - dot) / 2;
        for index in 0..COLORS.len() {
            buttons.push(ToolButton {
                id: Btn::Color(index),
                rect: PxRect { x: sx, y: sy, w: dot, h: dot },
                tip: Btn::Color(index).tip(),
            });
            sx += dot + dot_gap;
        }
        let py = sub_y + (sub_h - picker) / 2;
        buttons.push(ToolButton {
            id: Btn::Picker,
            rect: PxRect { x: sx, y: py, w: picker, h: picker },
            tip: Btn::Picker.tip(),
        });
        sx += picker;
        let div_h = dip(14.0, scale).min(sub_h - 4).max(1);
        dividers.push(PxRect {
            x: sx + dip(12.0, scale) + dip(2.0, scale),
            y: sub_y + (sub_h - div_h) / 2,
            w: div_w,
            h: div_h,
        });
        let well_x = sx + between;
        let well_y = sub_y + (sub_h - well_h) / 2;
        size_well = Some(PxRect { x: well_x, y: well_y, w: well_w, h: well_h });
        let font_sizes = tool == Some(Tool::Text);
        let size_tips = if font_sizes { ["小", "中", "大"] } else { ["细", "中", "粗"] };
        let mut size_x = well_x + well_pad;
        let size_y = well_y + well_pad;
        for index in 0..3 {
            buttons.push(ToolButton {
                id: Btn::Size(index),
                rect: PxRect { x: size_x, y: size_y, w: size_w, h: size_h },
                tip: size_tips[index],
            });
            size_x += size_w + size_gap;
        }
    }
    Toolbar { bar, sub, buttons, above, dividers, size_well }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session_at(y: i32, h: i32) -> Session {
        Session::new(PxRect { x: 100, y, w: 420, h }, 1920, 1080, 1.0)
    }

    #[test]
    fn toolbar_sits_below_and_flips_above_the_selection() {
        let low = session_at(80, 200);
        let below = low.toolbar();
        assert!(!below.above);
        assert!(below.bar.y >= low.rect.bottom());
        assert!(below.sub.unwrap().y >= below.bar.bottom());
        assert!(below.buttons.iter().any(|button| button.id == Btn::Tool(Tool::Rect)));
        assert!(below.buttons.iter().any(|button| button.id == Btn::Copy));
        assert!(below.buttons.iter().any(|button| button.id == Btn::Picker));
        assert_eq!(below.dividers.len(), 3);
        assert!(below.size_well.is_some());
        let rect = below.buttons.iter().find(|button| button.id == Btn::Tool(Tool::Rect)).unwrap();
        assert_eq!((rect.rect.w, rect.rect.h), (32, 32));
        assert_eq!(below.buttons.iter().filter(|button| matches!(button.id, Btn::Color(_))).count(), 7);

        let high = session_at(980, 80);
        let above = high.toolbar();
        assert!(above.above);
        assert!(above.bar.bottom() <= high.rect.y);
        assert!(above.bar.x >= 0 && above.bar.right() <= 1920);

        let full = Session::new(PxRect { x: 0, y: 0, w: 1920, h: 1080 }, 1920, 1080, 1.0);
        let pinned = full.toolbar();
        let sub = pinned.sub.expect("colour row stays on screen for a full-screen selection");
        assert!(sub.y >= 0 && sub.bottom() <= 1080);
        assert!(sub.bottom() <= pinned.bar.y);
    }

    #[test]
    fn undo_redo_and_badges_increment() {
        let mut session = session_at(40, 300);
        session.tool = Some(Tool::Badge);
        session.pointer_down(120, 80);
        assert!(matches!(session.pointer_up(120, 80), Release::Idle));
        session.pointer_down(180, 80);
        session.pointer_up(180, 80);
        assert_eq!(session.shapes.len(), 2);
        match &session.shapes[0] {
            Shape::Badge { n: 1, .. } => {}
            other => panic!("first badge {other:?}"),
        }
        match &session.shapes[1] {
            Shape::Badge { n: 2, .. } => {}
            other => panic!("second badge {other:?}"),
        }
        assert!(session.undo());
        assert_eq!(session.shapes.len(), 1);
        assert!(session.redo());
        assert_eq!(session.shapes.len(), 2);
    }

    #[test]
    fn the_capture_bar_ends_with_note_and_a_picture_bar_with_apply() {
        let capture = session_at(80, 200).toolbar();
        let ids: Vec<Btn> = capture.buttons.iter().map(|button| button.id).collect();
        let translate = ids.iter().position(|id| *id == Btn::Translate).unwrap();
        assert_eq!(ids[translate + 1], Btn::Note);
        assert!(!ids.contains(&Btn::Apply));

        let note = Session::for_note(PxRect { x: 100, y: 80, w: 420, h: 200 }, 1920, 1080, 1.0);
        let ids: Vec<Btn> = note.toolbar().buttons.iter().map(|button| button.id).collect();
        for gone in [Btn::Copy, Btn::Pin, Btn::Long, Btn::Ocr, Btn::Translate, Btn::Note] {
            assert!(!ids.contains(&gone), "{gone:?} on the picture bar");
        }
        for kept in [Btn::Apply, Btn::Save, Btn::Cancel, Btn::Tool(Tool::Arrow), Btn::Undo] {
            assert!(ids.contains(&kept), "{kept:?} missing");
        }
        assert_eq!(note.primary(), Btn::Apply);
        assert_eq!(note.primary_act(), Act::Apply);
        assert_eq!(session_at(80, 200).primary_act(), Act::Copy);
    }

    #[test]
    fn a_note_picture_neither_moves_nor_resizes() {
        let rect = PxRect { x: 100, y: 80, w: 420, h: 200 };
        let mut note = Session::for_note(rect, 1920, 1080, 1.0);
        assert_eq!(note.hit(100, 80), Hit::Inside);
        note.pointer_down(300, 150);
        note.pointer_move(400, 250);
        note.pointer_up(400, 250);
        note.pointer_down(rect.right(), rect.bottom());
        note.pointer_move(rect.right() + 80, rect.bottom() + 80);
        note.pointer_up(rect.right() + 80, rect.bottom() + 80);
        assert_eq!(note.rect, rect);
        note.tool = Some(Tool::Rect);
        note.pointer_down(150, 100);
        note.pointer_move(260, 220);
        note.pointer_up(260, 220);
        assert_eq!(note.shapes.len(), 1);
    }

    #[test]
    fn rescale_maps_marks_and_strokes_onto_the_full_picture() {
        let shown = PxRect { x: 100, y: 50, w: 200, h: 100 };
        let full = PxRect { x: 0, y: 0, w: 400, h: 200 };
        let rect = Shape::Rect { x: 150, y: 75, w: 50, h: 25, color: 0, width: 3 };
        assert_eq!(rescale(&rect, shown, full), Shape::Rect { x: 100, y: 50, w: 100, h: 50, color: 0, width: 6 });
        let pen = Shape::Pen { pts: vec![(100, 50), (300, 150)], color: 0, width: 2 };
        assert_eq!(rescale(&pen, shown, full), Shape::Pen { pts: vec![(0, 0), (400, 200)], color: 0, width: 4 });
        let mosaic = Shape::Mosaic { x: 100, y: 50, w: 20, h: 20, block: 8 };
        assert_eq!(rescale(&mosaic, shown, full), Shape::Mosaic { x: 0, y: 0, w: 40, h: 40, block: 16 });
    }

    #[test]
    fn a_drag_draws_a_rect_and_a_click_does_not() {
        let mut session = session_at(40, 400);
        session.tool = Some(Tool::Rect);
        session.pointer_down(150, 100);
        session.pointer_up(150, 100);
        assert!(session.shapes.is_empty());
        session.pointer_down(150, 100);
        session.pointer_move(260, 220);
        session.pointer_up(260, 220);
        match session.shapes.as_slice() {
            [Shape::Rect { w, h, .. }] => {
                assert_eq!((*w, *h), (110, 120));
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn corner_handle_resizes_and_a_shape_can_move() {
        let mut session = session_at(40, 300);
        session.tool = Some(Tool::Rect);
        session.pointer_down(120, 60);
        session.pointer_move(200, 140);
        session.pointer_up(200, 140);
        let hit = session.hit(100, 40);
        assert_eq!(hit, Hit::Handle(Handle::Nw));
        session.pointer_down(100, 40);
        session.pointer_move(80, 30);
        session.pointer_up(80, 30);
        assert!(session.rect.x <= 80);
        assert!(session.rect.y <= 30);
        let before = match &session.shapes[0] {
            Shape::Rect { x, .. } => *x,
            _ => panic!("rect"),
        };
        session.pointer_down(before + 4, 70);
        session.pointer_move(before + 30, 90);
        session.pointer_up(before + 30, 90);
        match &session.shapes[0] {
            Shape::Rect { x, .. } => assert!(*x > before),
            _ => panic!("moved"),
        }
        assert!(session.undo());
    }

    #[test]
    fn text_tool_asks_for_an_editor_inside_the_selection() {
        let mut session = session_at(40, 300);
        session.tool = Some(Tool::Text);
        let anchor = session.text_anchor(180, 120).unwrap();
        match anchor {
            Release::PlaceText { x, y, .. } => assert_eq!((x, y), (180, 120)),
            other => panic!("{other:?}"),
        }
        assert!(session.text_anchor(2, 2).is_none());
    }

    #[test]
    fn a_drawn_shape_is_selected_and_delete_is_undoable() {
        let mut session = session_at(40, 400);
        session.tool = Some(Tool::Rect);
        session.pointer_down(150, 100);
        session.pointer_move(280, 240);
        session.pointer_up(280, 240);
        assert_eq!(session.selected, Some(0));
        assert!(session.delete_selected());
        assert!(session.shapes.is_empty());
        assert!(session.undo());
        assert_eq!(session.shapes.len(), 1);
        // A shaky click on the rectangle selects it and does not stack a second shape.
        session.selected = None;
        session.pointer_down(148, 98);
        session.pointer_move(151, 102);
        session.pointer_up(151, 102);
        assert_eq!(session.shapes.len(), 1);
        assert_eq!(session.selected, Some(0));
    }

    #[test]
    fn shortcuts_use_scan_codes_and_leave_text_editing_alone() {
        use super::{editor_command, editor_key_name, EditorCmd};
        // IME reports VK_PROCESSKEY (0xE5) with the physical scan code.
        assert_eq!(editor_command(0xE5, 0x2C, true, false, false), Some(EditorCmd::Undo));
        assert_eq!(editor_key_name(0xE5, 0x2C, true, false), Some("ctrl+z"));
        assert_eq!(editor_command(0x5A, 0x2C, true, true, false), Some(EditorCmd::Redo));
        assert_eq!(editor_key_name(0x59, 0x15, true, false), Some("ctrl+y"));
        assert_eq!(editor_command(0xE5, 0x53, false, false, false), Some(EditorCmd::Delete));
        assert_eq!(editor_command(0x08, 0x0E, false, false, false), Some(EditorCmd::Delete));
        assert_eq!(editor_key_name(0x08, 0x0E, false, false), Some("backspace"));
        assert_eq!(editor_command(0x2E, 0x53, false, false, true), None);
        assert_eq!(editor_command(0x5A, 0x2C, true, false, true), None);
        assert_eq!(editor_command(0x1B, 0x01, false, false, true), Some(EditorCmd::EndText));
        // VK_S (0x53) must not be read as the Delete scan code.
        assert_eq!(editor_command(0x53, 0x1F, true, false, false), Some(EditorCmd::Save));
        assert_eq!(editor_command(0x43, 0x2E, true, false, false), Some(EditorCmd::CopyMark));
        assert_eq!(editor_command(0xE5, 0x2E, true, false, false), Some(EditorCmd::CopyMark));
        assert_eq!(editor_command(0x56, 0x2F, true, false, false), Some(EditorCmd::Paste));
        assert_eq!(editor_command(0x44, 0x20, true, false, false), Some(EditorCmd::Duplicate));
        assert_eq!(editor_command(0x43, 0x2E, true, false, true), None);
        assert_eq!(editor_command(0x2E, 0x53, true, false, false), Some(EditorCmd::Delete));
        assert_eq!(editor_key_name(0x43, 0x2E, true, false), Some("ctrl+c"));
        assert_eq!(hook_installed_line(true, 0, 1400), "edit hook installed ok=1 err=0 thread=1400");
        assert_eq!(hook_installed_line(false, 5, 9), "edit hook installed ok=0 err=5 thread=9");
        assert_eq!(raw_key_line(0x5A, 0x2C, true), "edit raw vk=90 scan=44 down=1");
        assert_eq!(raw_key_line(0x1B, 0x01, false), "edit raw vk=27 scan=1 down=0");
        assert_eq!(
            focus_probe_line(true, 0x1A2B, "TipCapture", 0, "-", 0x1A2B, "TipCapture"),
            "edit focus fg=1 fore=1a2b class=TipCapture focus=0 class=- ours=1a2b class=TipCapture"
        );
        assert_eq!(web_key_line("z", "KeyZ", true, false, false), "edit web key=z code=KeyZ ctrl=1 shift=0 alt=0");
        assert!(!shortcut_is_repeat(1, 100, 1, 130));
        assert!(shortcut_is_repeat(1, 100, 1, 120));
        assert!(!shortcut_is_repeat(1, 100, 2, 110));
    }

    fn inside_sel(shape: &Shape, sel: PxRect) -> bool {
        let b = bounds(shape);
        b.x >= sel.x && b.y >= sel.y && b.right() <= sel.right() && b.bottom() <= sel.bottom()
    }

    #[test]
    fn strokes_and_moves_stay_inside_the_selection() {
        let mut session = session_at(40, 200);
        session.tool = Some(Tool::Rect);
        let sel = session.rect;
        session.pointer_down(150, 80);
        session.pointer_move(4000, 4000);
        session.pointer_up(4000, 4000);
        assert!(inside_sel(&session.shapes[0], sel), "{:?}", bounds(&session.shapes[0]));
        session.tool = Some(Tool::Pen);
        session.selected = None;
        session.pointer_down(110, 50);
        session.pointer_move(5000, 60);
        session.pointer_move(110, 5000);
        session.pointer_up(120, 70);
        match &session.shapes[1] {
            Shape::Pen { pts, .. } => {
                assert!(pts.iter().all(|(x, y)| sel.contains(*x, *y) || *x == sel.right() || *y == sel.bottom() || *x == sel.x || *y == sel.y));
            }
            other => panic!("{other:?}"),
        }
        session.selected = Some(0);
        session.pointer_down(152, 100);
        session.pointer_move(9000, 9000);
        session.pointer_up(9000, 9000);
        assert!(inside_sel(&session.shapes[0], sel), "moved {:?}", bounds(&session.shapes[0]));
        assert!(session.delete_selected());
        assert_eq!(session.shapes.len(), 1);
        assert!(session.undo());
        assert_eq!(session.shapes.len(), 2);
    }

    #[test]
    fn resizing_a_selected_shape_stays_inside() {
        let mut session = session_at(40, 200);
        session.tool = Some(Tool::Rect);
        let sel = session.rect;
        session.pointer_down(160, 80);
        session.pointer_move(280, 180);
        session.pointer_up(280, 180);
        let b = bounds(&session.shapes[0]);
        assert_eq!(session.hit(b.right(), b.bottom()), Hit::ShapeHandle(Handle::Se));
        session.pointer_down(b.right(), b.bottom());
        session.pointer_move(9000, 9000);
        session.pointer_up(9000, 9000);
        assert!(inside_sel(&session.shapes[0], sel), "{:?}", bounds(&session.shapes[0]));
        let grown = bounds(&session.shapes[0]);
        assert!(grown.w > b.w || grown.h > b.h);
    }

    #[test]
    fn a_marker_click_leaves_nothing_and_a_highlight_thickens_from_its_edge() {
        let mut session = session_at(40, 300);
        session.tool = Some(Tool::Marker);
        session.pointer_down(200, 120);
        session.pointer_up(200, 120);
        assert!(session.shapes.is_empty(), "a click is not a highlight");

        session.pointer_down(150, 120);
        session.pointer_move(250, 121);
        session.pointer_move(350, 120);
        session.pointer_up(350, 120);
        let Shape::Marker { width: before, .. } = session.shapes[0].clone() else { panic!() };
        let b = bounds(&session.shapes[0]);
        let bottom = (b.x + b.w / 2, b.bottom());
        assert_eq!(session.hit(bottom.0, bottom.1), Hit::ShapeHandle(Handle::S));
        session.pointer_down(bottom.0, bottom.1);
        session.pointer_move(bottom.0, bottom.1 + b.h);
        session.pointer_up(bottom.0, bottom.1 + b.h);
        let Shape::Marker { ref pts, width: after, .. } = session.shapes[0] else { panic!() };
        assert!(after >= before * 2 - 1, "{before} -> {after}");
        let spread = rect_of_points(pts);
        assert!(spread.h <= 3, "the stroke stays straight: {spread:?}");
        assert!((spread.w - 200).abs() <= 2, "length is kept: {spread:?}");
        let grown = bounds(&session.shapes[0]);
        assert!((grown.bottom() - (b.bottom() + b.h)).abs() <= 2, "{grown:?} follows the handle");

        let right = (grown.right(), grown.y + grown.h / 2);
        session.pointer_down(right.0, right.1);
        session.pointer_move(right.0 + 60, right.1);
        session.pointer_up(right.0 + 60, right.1);
        let Shape::Marker { ref pts, width, .. } = session.shapes[0] else { panic!() };
        assert_eq!(width, after, "lengthening keeps the thickness");
        assert!(rect_of_points(pts).w > 240);
    }

    #[test]
    fn an_arrow_is_reshaped_by_dragging_either_end() {
        let mut session = session_at(40, 300);
        session.tool = Some(Tool::Arrow);
        session.pointer_down(150, 100);
        session.pointer_move(300, 200);
        session.pointer_up(300, 200);
        assert_eq!(session.selected_ends(), Some([(150, 100), (300, 200)]));
        // No box handles: the corner of the bounds is not grabbable.
        let b = bounds(&session.shapes[0]);
        assert!(!matches!(session.hit(b.right(), b.bottom()), Hit::ShapeHandle(_)));
        assert_eq!(session.hit(303, 198), Hit::ShapeEnd(1));
        assert_eq!(session.hit(148, 102), Hit::ShapeEnd(0));

        session.pointer_down(302, 201);
        assert!(session.gesture_bounds().is_some());
        session.pointer_move(400, 90);
        session.pointer_up(400, 90);
        assert_eq!(session.selected_ends(), Some([(150, 100), (400, 90)]));

        session.pointer_down(150, 100);
        session.pointer_move(-500, 9000);
        session.pointer_up(-500, 9000);
        let [tail, head] = session.selected_ends().unwrap();
        assert_eq!(head, (400, 90));
        assert!(session.rect.contains(tail.0, tail.1) || tail.0 == session.rect.x || tail.1 == session.rect.bottom());

        assert!(session.undo());
        assert_eq!(session.shapes[0], Shape::Arrow { x0: 150, y0: 100, x1: 400, y1: 90, color: 0x00ef_4444, width: 4 });
    }

    #[test]
    fn an_oversized_shape_cannot_slide_further_outside() {
        let mut session = session_at(40, 80);
        session.shapes.push(Shape::Rect { x: 40, y: 20, w: 600, h: 40, color: 0, width: 2 });
        session.selected = Some(0);
        let before = bounds(&session.shapes[0]);
        session.pointer_down(200, 22);
        session.pointer_move(800, 22);
        session.pointer_up(800, 22);
        let after = bounds(&session.shapes[0]);
        assert_eq!(after.x, before.x);
    }

    #[test]
    fn a_draft_repaints_round_itself_including_the_arrowhead() {
        let mut session = session_at(40, 400);
        session.size = 2;
        session.tool = Some(Tool::Arrow);
        assert!(session.idle());
        session.pointer_down(120, 60);
        session.pointer_move(400, 300);
        let dirty = session.gesture_bounds().expect("a draft has bounds");
        let width = session.stroke_px();
        let geom = arrow_geom(120, 60, 400, 300, width);
        let reach = f64::from(width) / 2.0;
        for (x, y) in geom.head.into_iter().chain([geom.tail]) {
            for (ox, oy) in [(-reach, -reach), (reach, reach), (-reach, reach), (reach, -reach)] {
                let (px, py) = ((x + ox).round() as i32, (y + oy).round() as i32);
                assert!(dirty.contains(px, py), "({px}, {py}) outside {dirty:?}");
            }
        }
        session.pointer_up(400, 300);
        assert!(session.idle());
        assert!(session.gesture_bounds().is_none());
    }

    #[test]
    fn the_arrowhead_is_a_notched_dart_round_the_shaft_end() {
        for width in widths(1.75) {
            let geom = arrow_geom(0, 0, 400, 0, width);
            let [tip, wing, notch, other] = geom.head;
            assert_eq!(tip, (400.0, 0.0));
            assert!(wing.0 < notch.0 && other.0 < notch.0, "the notch sits ahead of the wings");
            assert_eq!(wing.1, -other.1, "the wings mirror");
            // The shaft's round end stays inside the head.
            let at_neck = wing.1.abs() * (tip.0 - geom.neck.0) / (tip.0 - wing.0);
            assert!(at_neck > f64::from(width) / 2.0, "width {width}: head {at_neck} at the neck");
        }
    }

    #[test]
    fn no_tool_moves_the_selection_and_a_box_is_grabbed_on_its_border() {
        let mut session = session_at(40, 400);
        assert!(session.tool.is_none());
        let before = session.rect;
        session.pointer_down(200, 120);
        assert!(session.reshaping(), "the toolbar hides while the selection moves");
        session.pointer_move(230, 150);
        session.pointer_up(230, 150);
        assert!(!session.reshaping());
        assert!(session.shapes.is_empty());
        assert_eq!(session.rect.x, before.x + 30);
        assert_eq!(session.rect.y, before.y + 30);

        session.tool = Some(Tool::Rect);
        session.pointer_down(160, 80);
        session.pointer_move(320, 240);
        session.pointer_up(320, 240);
        assert!(matches!(session.hit(240, 160), Hit::Inside));
        assert!(matches!(session.hit(160, 140), Hit::Shape(0)));
        let before = match &session.shapes[0] {
            Shape::Rect { x, .. } => *x,
            other => panic!("{other:?}"),
        };
        session.pointer_down(240, 160);
        session.pointer_move(280, 180);
        session.pointer_up(280, 180);
        assert_eq!(session.shapes.len(), 2, "interior click draws instead of moving the box");
        match &session.shapes[0] {
            Shape::Rect { x, .. } => assert_eq!(*x, before),
            other => panic!("{other:?}"),
        }

        session.tool = Some(Tool::Line);
        session.selected = None;
        session.pointer_down(180, 200);
        session.pointer_move(300, 200);
        session.pointer_up(300, 200);
        let line = session.shapes.len() - 1;
        assert!(matches!(session.hit(220, 200), Hit::Shape(index) if index == line));
        assert!(!matches!(session.hit(220, 230), Hit::Shape(index) if index == line));
    }

    #[test]
    fn copy_and_paste_duplicates_inside_the_selection() {
        let mut session = session_at(40, 400);
        assert!(!session.paste_clipboard());
        session.tool = Some(Tool::Rect);
        session.pointer_down(150, 100);
        session.pointer_move(230, 180);
        session.pointer_up(230, 180);
        assert!(session.copy_selected());
        assert!(session.paste_clipboard());
        assert_eq!(session.shapes.len(), 2);
        assert_eq!(session.selected, Some(1));
        match (&session.shapes[0], &session.shapes[1]) {
            (Shape::Rect { x: x0, y: y0, .. }, Shape::Rect { x: x1, y: y1, .. }) => {
                assert_eq!((*x1, *y1), (*x0 + 16, *y0 + 16));
            }
            other => panic!("{other:?}"),
        }
        assert!(inside_sel(&session.shapes[1], session.rect));
        assert!(session.undo());
        assert_eq!(session.shapes.len(), 1);

        let mut tight = Session::new(PxRect { x: 0, y: 0, w: 80, h: 80 }, 200, 200, 1.0);
        tight.shapes.push(Shape::Rect { x: 40, y: 40, w: 36, h: 36, color: 0, width: 2 });
        tight.selected = Some(0);
        assert!(tight.duplicate_selected());
        assert!(inside_sel(&tight.shapes[1], tight.rect));
        assert_eq!(tight.selected, Some(1));
    }

    #[test]
    fn palette_sizes_and_custom_colour_follow_the_toolbar_spec() {
        assert_eq!(
            COLORS,
            [
                (0xef, 0x44, 0x44),
                (0xf9, 0x73, 0x16),
                (0xea, 0xb3, 0x08),
                (0x22, 0xc5, 0x5e),
                (0x3b, 0x82, 0xf6),
                (0xff, 0xff, 0xff),
                (0x18, 0x18, 0x1b),
            ]
        );
        assert_eq!(widths(1.0), [2, 4, 8]);
        assert_eq!(widths(2.0), [4, 8, 16]);
        assert_eq!(fonts(1.0), [18, 28, 44]);
        let mut session = session_at(40, 400);
        assert_eq!(session.color_rgb(), 0x00ef_4444);
        assert!(session.tool.is_none());
        let picker = session.toolbar().buttons.into_iter().find(|button| button.id == Btn::Picker).unwrap();
        session.pointer_down(picker.rect.x + 1, picker.rect.y + 1);
        assert_eq!(session.pointer_up(picker.rect.x + 1, picker.rect.y + 1), Release::PickColor);
        session.apply_custom(0x00ab_cdee);
        assert!(session.using_custom());
        assert_eq!(session.color_rgb(), 0x00ab_cdee);
        assert_eq!(last_custom(), 0x00ab_cdee);
        remember_custom(DEFAULT_CUSTOM);
        let sizes = session.toolbar().buttons.into_iter().filter(|button| matches!(button.id, Btn::Size(_))).collect::<Vec<_>>();
        assert_eq!(sizes.len(), 3);
        assert_eq!(sizes[0].tip, "细");
        session.tool = Some(Tool::Text);
        let font_sizes = session.toolbar().buttons.into_iter().filter(|button| matches!(button.id, Btn::Size(_))).collect::<Vec<_>>();
        assert_eq!(font_sizes[1].tip, "中");
        assert_eq!(font_sizes[0].tip, "小");
    }
}
