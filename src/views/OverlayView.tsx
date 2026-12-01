import { useCallback, useEffect, useRef, useState, type PointerEvent as ReactPointerEvent } from "react";
import { useNotice } from "../notice";
import {
  cancelScreenshot,
  completeScreenshot,
  currentWindowLabel,
  editBegin,
  editFocus,
  errorMessage,
  isTauri,
  onOverlayArm,
  onOverlayEditing,
  overlayArm,
  overlayBmp,
  overlayNote,
  overlayReady,
  requestEditCancel,
  shotCopyColor,
  type EditView,
  type OverlayArm,
} from "../api";
import { isApplePlatform } from "../defaults";
import { Keys } from "./keys";
import { ShotEditor, type Sample } from "./ShotEditor";

type Rect = { x: number; y: number; width: number; height: number };
type Phase = "aim" | "drag";
/// `annotate` opens the editor on mouse-up instead of confirming (macOS).
/// `record` starts 录屏 on the selection; a click records the whole monitor.
type ShotAction = "translate" | "copy" | "inplace" | "annotate" | "record";
type Point = { x: number; y: number; viewWidth: number; viewHeight: number };

const DRAG_SLOP = 4;
const BMP_HEADER = 54;

type Frame = { bytes: Uint8Array; width: number; height: number };

/// Bottom-up BGRA rows from `encode_bmp_bgra`. Reading the bytes keeps the
/// frame canvas on the GPU; `getImageData` would pin it to the CPU.
function bmpPixel(frame: Frame, x: number, y: number) {
  const offset = BMP_HEADER + ((frame.height - 1 - y) * frame.width + x) * 4;
  return { r: frame.bytes[offset + 2] ?? 0, g: frame.bytes[offset + 1] ?? 0, b: frame.bytes[offset] ?? 0 };
}

/// Screen pixels across the loupe: odd, so the one under the cursor is the middle cell.
const LOUPE_CELLS = 23;
/// Canvas pixels per cell: 6 CSS pixels at 2x, so the cells stay sharp on Retina.
const LOUPE_CELL = 12;
const LOUPE_PX = LOUPE_CELLS * LOUPE_CELL;
/// `.capture-loupe` laid out, for keeping it on screen without measuring it.
const LOUPE_BOX = { width: 152, height: 225 };
/// `--capture`, which is the same in both themes.
let captureColor: string | null = null;

/// The zoomed pixels round (`ix`, `iy`), with the crosshair in the capture
/// orange broken by a box round the middle cell. Cells past the frame edge
/// stay empty, so the middle one is always the pixel under the cursor.
function drawLoupe(ctx: CanvasRenderingContext2D, frame: HTMLCanvasElement, ix: number, iy: number) {
  const half = (LOUPE_CELLS - 1) / 2;
  const x0 = Math.max(0, ix - half);
  const y0 = Math.max(0, iy - half);
  const x1 = Math.min(frame.width, ix + half + 1);
  const y1 = Math.min(frame.height, iy + half + 1);
  ctx.imageSmoothingEnabled = false;
  ctx.clearRect(0, 0, LOUPE_PX, LOUPE_PX);
  if (x1 > x0 && y1 > y0) {
    const dx = (x0 - (ix - half)) * LOUPE_CELL;
    const dy = (y0 - (iy - half)) * LOUPE_CELL;
    ctx.drawImage(frame, x0, y0, x1 - x0, y1 - y0, dx, dy, (x1 - x0) * LOUPE_CELL, (y1 - y0) * LOUPE_CELL);
  }
  const line = 2;
  const mid = half * LOUPE_CELL;
  const at = mid + (LOUPE_CELL - line) / 2;
  const end = mid + LOUPE_CELL;
  captureColor ??= getComputedStyle(document.documentElement).getPropertyValue("--capture").trim() || "#f59e42";
  ctx.fillStyle = captureColor;
  ctx.fillRect(0, at, mid - line, line);
  ctx.fillRect(end + line, at, LOUPE_PX - end - line, line);
  ctx.fillRect(at, 0, line, mid - line);
  ctx.fillRect(at, end + line, line, LOUPE_PX - end - line);
  ctx.fillRect(mid - line, mid - line, LOUPE_CELL + line * 2, line);
  ctx.fillRect(mid - line, end, LOUPE_CELL + line * 2, line);
  ctx.fillRect(mid - line, mid, line, LOUPE_CELL);
  ctx.fillRect(end, mid, line, LOUPE_CELL);
}

function hexColor(r: number, g: number, b: number): string {
  return `#${[r, g, b].map((v) => v.toString(16).padStart(2, "0")).join("").toUpperCase()}`;
}

/// Two frames so the blank page is on screen before the window is hidden.
/// WebKit keeps a hidden window's last picture and shows it on the next reveal.
function afterPaint(): Promise<void> {
  return new Promise((resolve) => {
    window.requestAnimationFrame(() => window.requestAnimationFrame(() => resolve()));
    window.setTimeout(resolve, 80);
  });
}

/// Frame pacing and input delay while aiming, logged once per capture so a
/// laggy crosshair shows up as numbers in the dev log.
class AimStats {
  private frames = 0;
  private first = 0;
  private last = 0;
  private maxGap = 0;
  private moves = 0;
  private lagSum = 0;
  private lagMax = 0;
  private raf = 0;

  start() {
    const tick = (now: number) => {
      if (this.frames === 0) this.first = now;
      else this.maxGap = Math.max(this.maxGap, now - this.last);
      this.last = now;
      this.frames += 1;
      this.raf = window.requestAnimationFrame(tick);
    };
    this.raf = window.requestAnimationFrame(tick);
  }

  /// `stamp` is the event's `timeStamp`: when the OS delivered the move.
  move(stamp: number) {
    const lag = Math.max(0, performance.now() - stamp);
    this.moves += 1;
    this.lagSum += lag;
    this.lagMax = Math.max(this.lagMax, lag);
  }

  stop(): string | null {
    window.cancelAnimationFrame(this.raf);
    const span = this.last - this.first;
    if (this.moves === 0 || this.frames < 2 || span <= 0) return null;
    return [
      `aim fps=${(((this.frames - 1) * 1000) / span).toFixed(0)}`,
      `max_frame_gap_ms=${this.maxGap.toFixed(1)}`,
      `moves_per_s=${((this.moves * 1000) / span).toFixed(0)}`,
      `move_lag_ms avg=${(this.lagSum / this.moves).toFixed(1)} max=${this.lagMax.toFixed(1)}`,
      `dpr=${window.devicePixelRatio}`,
    ].join(" ");
  }
}

type Gesture =
  | { kind: "press"; x: number; y: number; pointerId: number }
  | { kind: "drag"; originX: number; originY: number; pointerId: number };

function screenIndex(): number {
  const label = currentWindowLabel() ?? "";
  const slot = /^overlay-(\d+)$/.exec(label);
  if (slot) return Number(slot[1]) || 0;
  const nested = /^overlay-(\d+)-(\d+)$/.exec(label);
  if (nested) return Number(nested[2]) || 0;
  const screen = new URLSearchParams(window.location.search).get("screen");
  return screen ? Number(screen) || 0 : 0;
}

function previewMode(): ShotAction {
  const mode = new URLSearchParams(window.location.search).get("mode");
  if (mode === "copy" || mode === "inplace") return mode;
  return "translate";
}

function normalize(x0: number, y0: number, x1: number, y1: number): Rect {
  return {
    x: Math.min(x0, x1),
    y: Math.min(y0, y1),
    width: Math.abs(x1 - x0),
    height: Math.abs(y1 - y0),
  };
}

function clampRect(rect: Rect, viewWidth: number, viewHeight: number): Rect {
  let { x, y, width, height } = rect;
  if (width < 0) {
    x += width;
    width = -width;
  }
  if (height < 0) {
    y += height;
    height = -height;
  }
  if (x < 0) {
    width += x;
    x = 0;
  }
  if (y < 0) {
    height += y;
    y = 0;
  }
  if (x + width > viewWidth) width = viewWidth - x;
  if (y + height > viewHeight) height = viewHeight - y;
  return { x, y, width: Math.max(0, width), height: Math.max(0, height) };
}

function fillRound(
  ctx: CanvasRenderingContext2D,
  x: number,
  y: number,
  width: number,
  height: number,
  radius: number,
) {
  const r = Math.min(radius, width / 2, height / 2);
  ctx.beginPath();
  ctx.moveTo(x + r, y);
  ctx.arcTo(x + width, y, x + width, y + height, r);
  ctx.arcTo(x + width, y + height, x, y + height, r);
  ctx.arcTo(x, y + height, x, y, r);
  ctx.arcTo(x, y, x + width, y, r);
  ctx.closePath();
}

function drawPreview(ctx: CanvasRenderingContext2D, width: number, height: number, dpr: number) {
  ctx.fillStyle = "#d6d3d1";
  ctx.fillRect(0, 0, width, height);
  const card = {
    x: Math.round(width * 0.1),
    y: Math.round(height * 0.12),
    width: Math.round(Math.min(460 * dpr, width * 0.7)),
    height: Math.round(150 * dpr),
  };
  ctx.save();
  ctx.shadowColor = "rgba(0, 0, 0, 0.12)";
  ctx.shadowBlur = 24 * dpr;
  ctx.shadowOffsetY = 4 * dpr;
  ctx.fillStyle = "#faf8f5";
  fillRound(ctx, card.x, card.y, card.width, card.height, 12 * dpr);
  ctx.fill();
  ctx.restore();
  const line = {
    x: card.x + Math.round(22 * dpr),
    y: card.y + Math.round(56 * dpr),
    width: Math.max(8, card.width - Math.round(44 * dpr)),
    height: Math.round(28 * dpr),
  };
  ctx.fillStyle = "rgba(28, 25, 23, 0.05)";
  fillRound(ctx, line.x, line.y, line.width, line.height, 6 * dpr);
  ctx.fill();
  ctx.fillStyle = "#1c1917";
  ctx.font = `600 ${Math.round(22 * dpr)}px "PingFang SC", "Microsoft YaHei UI", sans-serif`;
  ctx.fillText("会议纪要", card.x + 22 * dpr, card.y + 40 * dpr);
  ctx.font = `${Math.round(15 * dpr)}px "PingFang SC", "Microsoft YaHei UI", sans-serif`;
  ctx.fillText("下周三之前把多语言界面文案合进主分支", line.x, line.y + 19 * dpr);
  ctx.fillStyle = "#78716c";
  ctx.fillText("拖出一个矩形，松开即确认", card.x + 22 * dpr, card.y + 118 * dpr);
}

export function OverlayView() {
  const index = screenIndex();
  const rootRef = useRef<HTMLDivElement>(null);
  const frameRef = useRef<HTMLCanvasElement>(null);
  const loupeRef = useRef<HTMLCanvasElement>(null);
  const loupeBoxRef = useRef<HTMLDivElement>(null);
  const loupeXYRef = useRef<HTMLElement>(null);
  const loupeHexRef = useRef<HTMLSpanElement>(null);
  const loupeSwatchRef = useRef<HTMLElement>(null);
  /// The colour under the crosshair, for Ctrl/⌘+C.
  const pickRef = useRef<string | null>(null);
  const crossXRef = useRef<HTMLDivElement>(null);
  const crossYRef = useRef<HTMLDivElement>(null);
  /// Whether the crosshair and loupe may show; set every render.
  const aimRef = useRef(false);
  const statsRef = useRef<AimStats | null>(null);
  const nonceRef = useRef<number | null>(null);
  const loadingRef = useRef(false);
  const gestureRef = useRef<Gesture | null>(null);
  const modeRef = useRef<ShotAction>(previewMode());
  const geomRef = useRef({ originX: 0, originY: 0, width: 1, height: 1 });
  const finishing = useRef(false);
  const shotRef = useRef<Frame | null>(null);
  /// 截图 only: windows over this screen, front to back, in bitmap pixels.
  const windowsRef = useRef<number[][]>([]);

  const [phase, setPhase] = useState<Phase>("aim");
  const [dragRect, setDragRect] = useState<Rect | null>(null);
  /// 截图: the window under the cursor, highlighted until a drag starts.
  const [hover, setHover] = useState<Rect | null>(null);
  const [mode, setMode] = useState<ShotAction>(previewMode());
  const [bitmap, setBitmap] = useState({ width: 1920, height: 1080, scale: 1 });
  const [origin, setOrigin] = useState({ x: 0, y: 0 });
  const [view, setView] = useState({ width: 1, height: 1 });
  const [painted, setPainted] = useState(false);
  const [closed, setClosed] = useState(false);
  const notify = useNotice();
  const [error, setError] = useState("");
  const [note, setNote] = useState("");
  useEffect(() => {
    if (error) notify(error, "err");
  }, [error, notify]);
  useEffect(() => {
    if (note) notify(note, "info");
  }, [note, notify]);
  /// This monitor's editor, once a selection was made in 截图.
  const [edit, setEdit] = useState<EditView | null>(null);
  /// The monitor editing, when it is another one. This overlay stops aiming.
  const [elsewhere, setElsewhere] = useState<number | null>(null);
  const editingRef = useRef<"here" | number | null>(null);
  editingRef.current = edit ? "here" : elsewhere;

  const samplePixel = useCallback<Sample>((x, y) => {
    const shot = shotRef.current;
    if (!shot) return { r: 0, g: 0, b: 0 };
    const ix = Math.max(0, Math.min(shot.width - 1, Math.round(x)));
    const iy = Math.max(0, Math.min(shot.height - 1, Math.round(y)));
    return bmpPixel(shot, ix, iy);
  }, []);
  const editorBlank = useCallback(() => {
    setClosed(true);
    return afterPaint();
  }, []);
  const editorRestore = useCallback((message: string) => {
    setClosed(false);
    setError(message);
  }, []);

  useEffect(() => {
    modeRef.current = mode;
  }, [mode]);
  useEffect(() => {
    geomRef.current = { originX: origin.x, originY: origin.y, width: bitmap.width, height: bitmap.height };
  }, [origin, bitmap]);

  function localPoint(event: { clientX: number; clientY: number }): Point {
    const bounds = rootRef.current?.getBoundingClientRect();
    const left = bounds?.left ?? 0;
    const top = bounds?.top ?? 0;
    const viewWidth = bounds?.width || 1;
    const viewHeight = bounds?.height || 1;
    return { x: event.clientX - left, y: event.clientY - top, viewWidth, viewHeight };
  }

  function reportAim() {
    const line = statsRef.current?.stop();
    statsRef.current = null;
    if (line) void overlayNote(index, line);
  }

  function blank() {
    reportAim();
    setClosed(true);
    shotRef.current = null;
    const canvas = frameRef.current;
    if (canvas) {
      canvas.width = 1;
      canvas.height = 1;
    }
  }

  function dismiss() {
    gestureRef.current = null;
    blank();
    void afterPaint().then(() => cancelScreenshot());
  }

  function startEdit(area: Rect) {
    const nonce = nonceRef.current;
    if (nonce == null || finishing.current) return;
    finishing.current = true;
    reportAim();
    const point = rootRef.current?.getBoundingClientRect();
    void editBegin({
      index,
      nonce,
      x: area.x,
      y: area.y,
      width: area.width,
      height: area.height,
      viewWidth: point?.width ?? 1,
      viewHeight: point?.height ?? 1,
    })
      .then((view) => {
        if (nonceRef.current !== nonce) return;
        hideCursor();
        setEdit(view);
      })
      .catch((err) => {
        finishing.current = false;
        setError(errorMessage(err));
      });
  }

  function finish(action: ShotAction, area: Rect | null) {
    if (!area || area.width < 2 || area.height < 2 || closed || finishing.current) return;
    if (action === "annotate") {
      if (isTauri()) startEdit(area);
      return;
    }
    finishing.current = true;
    const point = rootRef.current?.getBoundingClientRect();
    if (!isTauri()) {
      finishing.current = false;
      setNote(
        action === "copy"
          ? "预览不会识别文字。松开后会复制。"
          : action === "inplace"
            ? "预览不会识别文字。松开后会在原位显示译文。"
            : "预览不会识别文字。松开后会打开翻译。",
      );
      return;
    }
    blank();
    void afterPaint().then(() => completeScreenshot({
      index,
      x: area.x,
      y: area.y,
      width: area.width,
      height: area.height,
      viewWidth: point?.width ?? 1,
      viewHeight: point?.height ?? 1,
      action,
    })).catch((err) => {
      finishing.current = false;
      setClosed(false);
      setError(errorMessage(err));
    });
  }

  useEffect(() => {
    const root = rootRef.current;
    if (!root) return;
    const watch = () => {
      const bounds = root.getBoundingClientRect();
      if (bounds.width > 0 && bounds.height > 0) {
        setView({ width: bounds.width, height: bounds.height });
      }
    };
    watch();
    const observer = new ResizeObserver(watch);
    observer.observe(root);
    return () => observer.disconnect();
  }, []);

  useEffect(() => {
    if (isTauri()) return;
    let cancelled = false;
    const draw = () => {
      const canvas = frameRef.current;
      const root = rootRef.current;
      if (!canvas || !root || cancelled) return;
      const bounds = root.getBoundingClientRect();
      const cssW = Math.max(1, bounds.width);
      const cssH = Math.max(1, bounds.height);
      const dpr = window.devicePixelRatio || 1;
      const bw = Math.max(1, Math.round(cssW * dpr));
      const bh = Math.max(1, Math.round(cssH * dpr));
      if (canvas.width !== bw || canvas.height !== bh) {
        canvas.width = bw;
        canvas.height = bh;
      }
      const ctx = canvas.getContext("2d");
      if (!ctx) return;
      drawPreview(ctx, bw, bh, dpr);
      setOrigin({ x: 0, y: 0 });
      setBitmap({ width: bw, height: bh, scale: dpr });
      setPainted(true);
    };
    draw();
    const observer = new ResizeObserver(draw);
    if (rootRef.current) observer.observe(rootRef.current);
    return () => {
      cancelled = true;
      observer.disconnect();
    };
  }, []);

  useEffect(() => {
    if (!isTauri()) return;
    let cancelled = false;

    const paint = async (arm: OverlayArm) => {
      if (cancelled || arm.index !== index) return;
      if (arm.nonce === nonceRef.current) return;
      if (loadingRef.current) return;
      loadingRef.current = true;
      nonceRef.current = arm.nonce;
      // The window is reused, so a new capture starts unfinished.
      finishing.current = false;
      shotRef.current = null;
      if (frameRef.current) {
        frameRef.current.width = 1;
        frameRef.current.height = 1;
      }
      setPainted(false);
      setClosed(false);
      setPhase("aim");
      setDragRect(null);
      setHover(null);
      windowsRef.current = [];
      setEdit(null);
      setElsewhere(null);
      gestureRef.current = null;
      try {
        const bytes = await overlayBmp(index, arm.nonce);
        if (cancelled || nonceRef.current !== arm.nonce) return;
        const blob = new Blob([bytes], { type: "image/bmp" });
        const image = await createImageBitmap(blob);
        if (cancelled || nonceRef.current !== arm.nonce) {
          image.close();
          return;
        }
        const canvas = frameRef.current;
        const ctx = canvas?.getContext("2d");
        if (!canvas || !ctx) {
          image.close();
          throw new Error("无法绘制冻结画面");
        }
        canvas.width = image.width;
        canvas.height = image.height;
        ctx.drawImage(image, 0, 0);
        shotRef.current = { bytes: new Uint8Array(bytes), width: image.width, height: image.height };
        image.close();
        setOrigin({ x: arm.originX, y: arm.originY });
        setBitmap({ width: arm.width, height: arm.height, scale: arm.scale });
        const nextMode: ShotAction =
          arm.mode === "copy"
            ? "copy"
            : arm.mode === "inplace"
              ? "inplace"
              : arm.mode === "annotate"
                ? "annotate"
                : arm.mode === "record"
                  ? "record"
                  : "translate";
        modeRef.current = nextMode;
        windowsRef.current = nextMode === "annotate" ? (arm.windows ?? []) : [];
        setMode(nextMode);
        setError("");
        setPainted(true);
        statsRef.current?.stop();
        statsRef.current = new AimStats();
        statsRef.current.start();
      } catch (err) {
        if (!cancelled && nonceRef.current === arm.nonce) {
          setError(errorMessage(err));
          setPainted(true);
        }
      } finally {
        loadingRef.current = false;
      }
    };

    const pull = () => {
      void overlayArm(index)
        .then((arm) => {
          if (arm) void paint(arm);
        })
        .catch((err) => {
          if (!cancelled) setError(errorMessage(err));
        });
    };
    pull();
    let timer = 0;
    const tick = () => {
      pull();
      timer = window.setTimeout(tick, nonceRef.current == null ? 40 : 250);
    };
    timer = window.setTimeout(tick, 40);
    let unlistenArm: (() => void) | undefined;
    void onOverlayArm((arm) => {
      void paint(arm);
    }).then((stop) => {
      if (cancelled) stop();
      else unlistenArm = stop;
    });
    let unlistenEditing: (() => void) | undefined;
    void onOverlayEditing((notice) => {
      if (notice.nonce !== nonceRef.current || notice.index === index) return;
      gestureRef.current = null;
      setDragRect(null);
      setPhase("aim");
      hideCursor();
      setElsewhere(notice.index);
    }).then((stop) => {
      if (cancelled) stop();
      else unlistenEditing = stop;
    });
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
      unlistenArm?.();
      unlistenEditing?.();
    };
  }, [index]);

  useEffect(() => {
    if (!isTauri() || !painted) return;
    const nonce = nonceRef.current;
    if (nonce == null) return;
    const frame = window.requestAnimationFrame(() => {
      void overlayReady(index, nonce);
    });
    const backup = window.setTimeout(() => {
      void overlayReady(index, nonce);
    }, 0);
    return () => {
      window.cancelAnimationFrame(frame);
      window.clearTimeout(backup);
    };
  }, [painted, index]);

  // When the cursor moves to another monitor, focus follows it there and this
  // window gets no pointerleave, so its crosshair would stay where it was.
  useEffect(() => {
    const leave = () => hideCursor();
    window.addEventListener("blur", leave);
    document.documentElement.addEventListener("mouseleave", leave);
    return () => {
      window.removeEventListener("blur", leave);
      document.documentElement.removeEventListener("mouseleave", leave);
    };
  }, []);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      // The editor has its own keys.
      const editing = editingRef.current;
      const command = isApplePlatform() ? event.metaKey : event.ctrlKey;
      if (command && event.code === "KeyC" && editing == null && aimRef.current && pickRef.current) {
        event.preventDefault();
        const hex = pickRef.current;
        gestureRef.current = null;
        blank();
        void afterPaint()
          .then(() => shotCopyColor(hex))
          .catch(() => cancelScreenshot());
        return;
      }
      if (event.key !== "Escape") return;
      if (editing === "here") return;
      event.preventDefault();
      if (editing != null) void requestEditCancel(editing);
      else dismiss();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [closed, index]);

  /// The crosshair and loupe follow the pointer by direct style writes in the
  /// event itself. Going through React state cost a frame for the rAF hop and
  /// a second render for the colour sample, so they trailed the system cursor.
  function hideCursor() {
    for (const node of [crossXRef.current, crossYRef.current, loupeBoxRef.current]) {
      if (node) node.style.visibility = "hidden";
    }
  }

  function trackCursor(point: Point) {
    const crossX = crossXRef.current;
    const crossY = crossYRef.current;
    const box = loupeBoxRef.current;
    const frame = frameRef.current;
    if (!aimRef.current || !crossX || !crossY || !box || !frame || frame.width < 2) {
      hideCursor();
      return;
    }
    crossX.style.transform = `translate3d(0, ${point.y}px, 0)`;
    crossY.style.transform = `translate3d(${point.x}px, 0, 0)`;
    // Lower-left of the cursor; flips right or up near a screen edge.
    let loupeX = point.x - LOUPE_BOX.width - 20;
    let loupeY = point.y + 28;
    if (loupeX < 8) loupeX = point.x + 28;
    if (loupeY + LOUPE_BOX.height > point.viewHeight - 8) loupeY = point.y - LOUPE_BOX.height - 20;
    if (loupeX < 8) loupeX = 8;
    if (loupeY < 8) loupeY = 8;
    box.style.transform = `translate3d(${loupeX}px, ${loupeY}px, 0)`;
    for (const node of [crossX, crossY, box]) node.style.visibility = "visible";

    const loupe = loupeRef.current;
    const ctx = loupe?.getContext("2d");
    if (!loupe || !ctx) return;
    const px = (point.x / point.viewWidth) * frame.width;
    const py = (point.y / point.viewHeight) * frame.height;
    const ix = Math.max(0, Math.min(frame.width - 1, Math.floor(px)));
    const iy = Math.max(0, Math.min(frame.height - 1, Math.floor(py)));
    drawLoupe(ctx, frame, ix, iy);
    const shot = shotRef.current;
    let pixel = { r: 0, g: 0, b: 0 };
    if (shot && ix < shot.width && iy < shot.height) {
      pixel = bmpPixel(shot, ix, iy);
    } else if (!isTauri()) {
      const data = frame.getContext("2d")?.getImageData(ix, iy, 1, 1).data;
      if (data) pixel = { r: data[0] ?? 0, g: data[1] ?? 0, b: data[2] ?? 0 };
    }
    const geom = geomRef.current;
    const sx = Math.round(geom.originX + (point.x / point.viewWidth) * geom.width);
    const sy = Math.round(geom.originY + (point.y / point.viewHeight) * geom.height);
    const hex = hexColor(pixel.r, pixel.g, pixel.b);
    pickRef.current = hex;
    if (loupeXYRef.current) loupeXYRef.current.textContent = `${sx}, ${sy}`;
    if (loupeHexRef.current) loupeHexRef.current.textContent = hex;
    if (loupeSwatchRef.current) loupeSwatchRef.current.style.background = hex;
  }

  /// The frontmost window under a point, or the whole screen over the desktop.
  function windowAt(point: Point): Rect {
    const geom = geomRef.current;
    const kx = geom.width / point.viewWidth;
    const ky = geom.height / point.viewHeight;
    const bx = point.x * kx;
    const by = point.y * ky;
    const hit = windowsRef.current.find(([x, y, w, h]) => bx >= x && by >= y && bx < x + w && by < y + h);
    if (!hit) return { x: 0, y: 0, width: point.viewWidth, height: point.viewHeight };
    const [x, y, w, h] = hit;
    return { x: x / kx, y: y / ky, width: w / kx, height: h / ky };
  }

  function trackHover(point: Point) {
    const gesture = gestureRef.current;
    const next = modeRef.current === "annotate" && gesture?.kind !== "drag" ? windowAt(point) : null;
    setHover((current) =>
      current && next && current.x === next.x && current.y === next.y && current.width === next.width && current.height === next.height
        ? current
        : next,
    );
  }

  function onPointerDown(event: ReactPointerEvent<HTMLDivElement>) {
    if (elsewhere != null) {
      // Keys belong to the editor on the other monitor.
      void editFocus();
      return;
    }
    if (edit) return;
    if (closed || event.button === 2) {
      if (event.button === 2) event.preventDefault();
      return;
    }
    if (event.button !== 0) return;
    const point = localPoint(event);
    setDragRect(null);
    setPhase("aim");
    gestureRef.current = { kind: "press", x: point.x, y: point.y, pointerId: event.pointerId };
    event.currentTarget.setPointerCapture(event.pointerId);
  }

  function onPointerMove(event: ReactPointerEvent<HTMLDivElement>) {
    if (closed || edit || elsewhere != null) return;
    statsRef.current?.move(event.nativeEvent.timeStamp);
    const point = localPoint(event);
    trackCursor(point);
    applyDrag(point, event.pointerId);
    trackHover(point);
  }

  function applyDrag(point: Point, pointerId: number) {
    setView((current) =>
      current.width === point.viewWidth && current.height === point.viewHeight
        ? current
        : { width: point.viewWidth, height: point.viewHeight },
    );
    const gesture = gestureRef.current;
    if (!gesture || gesture.pointerId !== pointerId) return;
    if (gesture.kind === "press") {
      if (Math.hypot(point.x - gesture.x, point.y - gesture.y) >= DRAG_SLOP) {
        gestureRef.current = {
          kind: "drag",
          originX: gesture.x,
          originY: gesture.y,
          pointerId: gesture.pointerId,
        };
        setPhase("drag");
        setDragRect(
          clampRect(normalize(gesture.x, gesture.y, point.x, point.y), point.viewWidth, point.viewHeight),
        );
      }
      return;
    }
    if (gesture.kind === "drag") {
      setDragRect(
        clampRect(
          normalize(gesture.originX, gesture.originY, point.x, point.y),
          point.viewWidth,
          point.viewHeight,
        ),
      );
    }
  }

  function onPointerUp(event: ReactPointerEvent<HTMLDivElement>) {
    const gesture = gestureRef.current;
    gestureRef.current = null;
    if (!gesture || event.button !== 0 || closed) return;
    const point = localPoint(event);
    if (gesture.kind === "press" && modeRef.current === "record") {
      // A click records the whole monitor.
      finish("record", { x: 0, y: 0, width: point.viewWidth, height: point.viewHeight });
      return;
    }
    if (gesture.kind === "press" && modeRef.current === "annotate") {
      // A click takes the highlighted window.
      setHover(null);
      finish("annotate", windowAt({ ...point, x: gesture.x, y: gesture.y }));
      return;
    }
    if (gesture.kind !== "drag") return;
    const rect = clampRect(
      normalize(gesture.originX, gesture.originY, point.x, point.y),
      point.viewWidth,
      point.viewHeight,
    );
    setDragRect(null);
    setPhase("aim");
    if (rect.width >= DRAG_SLOP && rect.height >= DRAG_SLOP) {
      finish(modeRef.current, rect);
    }
  }

  const showShot = !isTauri() || painted;
  const dragging = phase === "drag" ? dragRect : null;
  const live = dragging ?? (mode === "annotate" && !edit && elsewhere == null ? hover : null);
  const showLoupe = showShot && !closed && !error && !edit && elsewhere == null;
  aimRef.current = showLoupe;

  const scaleX = view.width > 0 ? bitmap.width / view.width : bitmap.scale;
  const scaleY = view.height > 0 ? bitmap.height / view.height : bitmap.scale;
  const physicalW = live ? Math.max(0, Math.round(live.width * scaleX)) : 0;
  const physicalH = live ? Math.max(0, Math.round(live.height * scaleY)) : 0;
  const flipLabel = live ? live.y < 28 : false;

  return (
    <div
      ref={rootRef}
      className={
        closed
          ? "capture closed"
          : edit || elsewhere != null
            ? "capture"
            : showShot
              ? "capture aiming"
              : "capture aiming standby"
      }
      onPointerDown={onPointerDown}
      onPointerMove={onPointerMove}
      onPointerUp={onPointerUp}
      onPointerLeave={() => {
        hideCursor();
        setHover(null);
      }}
      onContextMenu={(event) => {
        event.preventDefault();
        if (elsewhere != null) void requestEditCancel(elsewhere);
        else if (!edit) dismiss();
      }}
    >
      <canvas ref={frameRef} className="capture-frame" />
      {!closed && !live && !edit && <div className="capture-dim" />}
      {edit && (
        <ShotEditor
          initial={edit}
          bitmap={bitmap}
          sample={samplePixel}
          blank={editorBlank}
          restore={editorRestore}
          done={() => {
            blank();
            setEdit(null);
          }}
          cancel={() => dismiss()}
        />
      )}
      {!closed && live && live.width > 1 && live.height > 1 && (
        <>
          <div className="capture-shade" style={{ left: 0, top: 0, right: 0, height: live.y }} />
          <div
            className="capture-shade"
            style={{ left: 0, top: live.y + live.height, right: 0, bottom: 0 }}
          />
          <div className="capture-shade" style={{ left: 0, top: live.y, width: live.x, height: live.height }} />
          <div
            className="capture-shade"
            style={{ left: live.x + live.width, top: live.y, right: 0, height: live.height }}
          />
        </>
      )}
      {!closed && live && live.width > 1 && live.height > 1 && (
        <div
          className={flipLabel ? "capture-rect flip-label" : "capture-rect"}
          style={{ left: live.x, top: live.y, width: live.width, height: live.height }}
        >
          <span className="capture-size">
            {physicalW} × {physicalH}
          </span>
        </div>
      )}
      {showLoupe && (
        <>
          <div ref={crossXRef} className="capture-cross x" />
          <div ref={crossYRef} className="capture-cross y" />
          <div ref={loupeBoxRef} className="capture-loupe">
            <canvas ref={loupeRef} width={LOUPE_PX} height={LOUPE_PX} />
            <dl>
              <div>
                <dt>坐标</dt>
                <dd ref={loupeXYRef}>—</dd>
              </div>
              <div>
                <dt>色值</dt>
                <dd>
                  <i ref={loupeSwatchRef} className="capture-loupe-swatch" />
                  <span ref={loupeHexRef}>—</span>
                </dd>
              </div>
            </dl>
            <p className="capture-loupe-key">
              <Keys combo={isApplePlatform() ? "Command+C" : "Ctrl+C"} />
              复制颜色值
            </p>
          </div>
        </>
      )}
      {showShot && !error && !note && !closed && !edit && elsewhere == null && (
        <p className="capture-hint">
          {mode === "annotate"
            ? "单击选中窗口，或拖出区域，松开后编辑。"
            : mode === "record"
              ? "拖出录制区域，或单击录制整个屏幕。"
              : "拖出区域，松开即确认。"}
          <Keys combo="Esc" /> 或右键退出
        </p>
      )}
    </div>
  );
}
