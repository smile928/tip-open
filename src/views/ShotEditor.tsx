import {
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type KeyboardEvent as ReactKeyboardEvent,
  type PointerEvent as ReactPointerEvent,
} from "react";
import {
  editChooseSave,
  editColor,
  editExport,
  editGlyphs,
  editKey,
  editPointer,
  editText,
  errorMessage,
  onEditCancel,
  type EditAction,
  type EditOp,
  type EditRect,
  type EditReply,
  type EditShape,
  type EditView,
} from "../api";

/// The frozen frame's colour at a physical pixel, clamped to the frame.
export type Sample = (x: number, y: number) => { r: number; g: number; b: number };

type TextBox = { x: number; y: number; size: number; color: number };

const FONT = '"PingFang SC", "Helvetica Neue", sans-serif';
/// The capture frame and handles, as `palette::CAPTURE`: the same in both themes.
const CAPTURE = "rgb(245, 158, 66)";
/// Keys the shared shortcut table knows (`annotate::editor_command`).
const EDIT_CODES = new Set([
  "Escape",
  "Backspace",
  "Delete",
  "Enter",
  "NumpadEnter",
  "KeyZ",
  "KeyY",
  "KeyS",
  "KeyC",
  "KeyV",
  "KeyD",
]);
const REPEATS = new Set(["KeyZ", "KeyY"]);

function rgba(rgb: number, alpha = 1): string {
  return `rgba(${(rgb >> 16) & 255}, ${(rgb >> 8) & 255}, ${rgb & 255}, ${alpha})`;
}

function hex(rgb: number): string {
  return `#${(rgb & 0xffffff).toString(16).padStart(6, "0")}`;
}

function contains(rect: EditRect, x: number, y: number): boolean {
  return x >= rect.x && y >= rect.y && x < rect.x + rect.w && y < rect.y + rect.h;
}

function roundPath(ctx: CanvasRenderingContext2D, x: number, y: number, w: number, h: number, radius: number) {
  const r = Math.max(0, Math.min(radius, w / 2, h / 2));
  ctx.beginPath();
  ctx.moveTo(x + r, y);
  ctx.arcTo(x + w, y, x + w, y + h, r);
  ctx.arcTo(x + w, y + h, x, y + h, r);
  ctx.arcTo(x, y + h, x, y, r);
  ctx.arcTo(x, y, x + w, y, r);
  ctx.closePath();
}

function strokeSegment(ctx: CanvasRenderingContext2D, x0: number, y0: number, x1: number, y1: number) {
  ctx.beginPath();
  ctx.moveTo(x0, y0);
  ctx.lineTo(x1, y1);
  ctx.stroke();
}

/// `annotate::arrow_geom`: a dart head (tip, wing, notch, wing) and where the
/// round-ended shaft stops inside it.
function arrowGeom(x0: number, y0: number, x1: number, y1: number, w: number) {
  const dx = x1 - x0;
  const dy = y1 - y0;
  const len = Math.hypot(dx, dy);
  const [ux, uy] = len < 0.5 ? [1, 0] : [dx / len, dy / len];
  const size = Math.min(w * 4 + 10, Math.max(len * 0.7, w * 2));
  const half = size * 0.38;
  const back = (d: number): [number, number] => [x1 - ux * d, y1 - uy * d];
  const [bx, by] = back(size);
  const head: [number, number][] = [
    [x1, y1],
    [bx - uy * half, by + ux * half],
    back(size * 0.7),
    [bx + uy * half, by - ux * half],
  ];
  return { neck: back(size * 0.5), head };
}

/// The annotations, drawn the way `annotate_win::paint_shapes` draws them.
/// Used for the live view and for the exported layer.
export function paintShapes(ctx: CanvasRenderingContext2D, shapes: EditShape[], sample: Sample | null) {
  for (const shape of shapes) {
    ctx.save();
    ctx.lineCap = "round";
    ctx.lineJoin = "round";
    switch (shape.kind) {
      case "rect":
        ctx.strokeStyle = rgba(shape.color);
        ctx.lineWidth = shape.width;
        ctx.lineJoin = "miter";
        ctx.strokeRect(shape.x, shape.y, shape.w, shape.h);
        break;
      case "ellipse":
        ctx.strokeStyle = rgba(shape.color);
        ctx.lineWidth = shape.width;
        ctx.beginPath();
        ctx.ellipse(
          shape.x + shape.w / 2,
          shape.y + shape.h / 2,
          Math.max(shape.w / 2, 0.5),
          Math.max(shape.h / 2, 0.5),
          0,
          0,
          Math.PI * 2,
        );
        ctx.stroke();
        break;
      case "line":
        ctx.strokeStyle = rgba(shape.color);
        ctx.lineWidth = Math.max(shape.width, 1);
        strokeSegment(ctx, shape.x0, shape.y0, shape.x1, shape.y1);
        break;
      case "arrow": {
        const w = Math.max(shape.width, 2);
        const { neck, head } = arrowGeom(shape.x0, shape.y0, shape.x1, shape.y1, w);
        ctx.strokeStyle = rgba(shape.color);
        ctx.fillStyle = rgba(shape.color);
        ctx.lineWidth = w;
        strokeSegment(ctx, shape.x0, shape.y0, neck[0], neck[1]);
        ctx.beginPath();
        ctx.moveTo(head[0][0], head[0][1]);
        for (const [x, y] of head.slice(1)) ctx.lineTo(x, y);
        ctx.closePath();
        ctx.fill();
        // A thin round-joined outline softens the tip and wing points.
        ctx.lineWidth = Math.max(w * 0.35, 1);
        ctx.stroke();
        break;
      }
      case "pen":
      case "marker": {
        const pts = shape.pts;
        if (pts.length === 0) break;
        const marker = shape.kind === "marker";
        // The marker is a band `width` either side of the path, at 110/255.
        const stroke = marker ? shape.width * 2 : shape.width;
        ctx.globalAlpha = marker ? 110 / 255 : 1;
        ctx.strokeStyle = rgba(shape.color);
        ctx.fillStyle = rgba(shape.color);
        if (pts.length === 1) {
          const [x, y] = pts[0];
          if (marker) {
            ctx.fillRect(x - shape.width, y - shape.width, stroke, stroke);
          } else {
            ctx.beginPath();
            ctx.arc(x, y, Math.max(shape.width, 2), 0, Math.PI * 2);
            ctx.fill();
          }
          break;
        }
        ctx.lineWidth = stroke;
        ctx.beginPath();
        ctx.moveTo(pts[0][0], pts[0][1]);
        for (const [x, y] of pts.slice(1)) ctx.lineTo(x, y);
        ctx.stroke();
        break;
      }
      case "mosaic": {
        if (!sample) break;
        const block = Math.max(shape.block, 2);
        for (let by = shape.y; by < shape.y + shape.h; by += block) {
          for (let bx = shape.x; bx < shape.x + shape.w; bx += block) {
            const { r, g, b } = sample(bx, by);
            ctx.fillStyle = `rgb(${r}, ${g}, ${b})`;
            ctx.fillRect(
              bx,
              by,
              Math.max(1, Math.min(block, shape.x + shape.w - bx)),
              Math.max(1, Math.min(block, shape.y + shape.h - by)),
            );
          }
        }
        break;
      }
      case "text": {
        ctx.fillStyle = rgba(shape.color);
        ctx.font = `600 ${Math.max(shape.size, 10)}px ${FONT}`;
        ctx.textBaseline = "top";
        const lineHeight = Math.round(shape.size * 1.3);
        shape.text.split("\n").forEach((line, row) => ctx.fillText(line, shape.x, shape.y + row * lineHeight));
        break;
      }
      case "badge":
        ctx.fillStyle = rgba(shape.color);
        ctx.beginPath();
        ctx.arc(shape.x, shape.y, shape.radius, 0, Math.PI * 2);
        ctx.fill();
        ctx.fillStyle = "#ffffff";
        ctx.font = `700 ${Math.max(shape.radius, 8)}px ${FONT}`;
        ctx.textAlign = "center";
        ctx.textBaseline = "middle";
        ctx.fillText(String(shape.n), shape.x, shape.y);
        break;
    }
    ctx.restore();
  }
}

function handles(ctx: CanvasRenderingContext2D, rect: EditRect, size: number) {
  const points = [
    [rect.x, rect.y],
    [rect.x + rect.w / 2, rect.y],
    [rect.x + rect.w, rect.y],
    [rect.x + rect.w, rect.y + rect.h / 2],
    [rect.x + rect.w, rect.y + rect.h],
    [rect.x + rect.w / 2, rect.y + rect.h],
    [rect.x, rect.y + rect.h],
    [rect.x, rect.y + rect.h / 2],
  ];
  ctx.lineWidth = 1;
  ctx.strokeStyle = CAPTURE;
  ctx.fillStyle = "#ffffff";
  for (const [x, y] of points) {
    const left = Math.round(x - size / 2);
    const top = Math.round(y - size / 2);
    ctx.fillRect(left, top, size, size);
    ctx.strokeRect(left + 0.5, top + 0.5, size - 1, size - 1);
  }
}

/// What the bars and labels are painted with: the theme's tokens from
/// styles.css, and the plates `palette.rs` blends for the Windows painter.
function chrome() {
  const root = document.documentElement;
  const style = getComputedStyle(root);
  const token = (name: string) => style.getPropertyValue(name).trim();
  const light = root.dataset.theme === "light";
  return {
    card: token("--card"),
    ink: token("--ink"),
    stroke: token("--stroke"),
    faint: token("--faint"),
    shadow: light ? "rgba(0, 0, 0, 0.11)" : "rgba(0, 0, 0, 0.25)",
    well: light ? "rgba(28, 25, 23, 0.05)" : "rgba(0, 0, 0, 0.25)",
    rule: light ? "rgba(28, 25, 23, 0.12)" : "rgba(255, 255, 255, 0.18)",
  };
}

type Chrome = ReturnType<typeof chrome>;

/// A rounded label on a panel, as `draw_chip` / `draw_tip` on Windows.
function chip(
  ctx: CanvasRenderingContext2D,
  c: Chrome,
  x: number,
  y: number,
  text: string,
  scale: number,
  limit: number,
) {
  ctx.font = `${Math.round(12 * scale)}px ${FONT}`;
  const w = Math.ceil(ctx.measureText(text).width + 16 * scale);
  const h = Math.round(22 * scale);
  const left = Math.max(0, Math.min(x, limit - w));
  ctx.fillStyle = c.card;
  roundPath(ctx, left, y, w, h, 6 * scale);
  ctx.fill();
  ctx.strokeStyle = c.stroke;
  ctx.lineWidth = 1;
  roundPath(ctx, left + 0.5, y + 0.5, w - 1, h - 1, 6 * scale);
  ctx.stroke();
  ctx.fillStyle = c.ink;
  ctx.textAlign = "center";
  ctx.textBaseline = "middle";
  ctx.fillText(text, left + w / 2, y + h / 2);
  ctx.textAlign = "start";
}

/// A bar in the theme's panel colour with a hairline edge, as `floating` in
/// `annotate_win.rs`.
function panel(ctx: CanvasRenderingContext2D, c: Chrome, rect: EditRect, radius: number) {
  const r = Math.max(4, Math.min(radius, rect.h / 2, rect.w / 2));
  ctx.fillStyle = c.shadow;
  roundPath(ctx, rect.x, rect.y + 2, rect.w, rect.h, r);
  ctx.fill();
  ctx.fillStyle = c.card;
  roundPath(ctx, rect.x, rect.y, rect.w, rect.h, r);
  ctx.fill();
  ctx.strokeStyle = c.stroke;
  ctx.lineWidth = 1;
  roundPath(ctx, rect.x + 0.5, rect.y + 0.5, rect.w - 1, rect.h - 1, r);
  ctx.stroke();
}

type GlyphImage = (glyph: number, tint: number, px: number) => HTMLImageElement | null;

function paintEditor(
  ctx: CanvasRenderingContext2D,
  view: EditView,
  width: number,
  height: number,
  sample: Sample | null,
  glyph: GlyphImage,
) {
  const { rect, scale } = view;
  ctx.clearRect(0, 0, width, height);
  ctx.fillStyle = "rgba(0, 0, 0, 0.38)";
  ctx.fillRect(0, 0, width, rect.y);
  ctx.fillRect(0, rect.y + rect.h, width, height - rect.y - rect.h);
  ctx.fillRect(0, rect.y, rect.x, rect.h);
  ctx.fillRect(rect.x + rect.w, rect.y, width - rect.x - rect.w, rect.h);

  ctx.save();
  ctx.beginPath();
  ctx.rect(rect.x, rect.y, rect.w, rect.h);
  ctx.clip();
  paintShapes(ctx, view.draft ? [...view.shapes, view.draft] : view.shapes, sample);
  if (view.selected) {
    const b = view.selected;
    ctx.strokeStyle = CAPTURE;
    ctx.lineWidth = 1;
    ctx.strokeRect(b.x + 0.5, b.y + 0.5, b.w, b.h);
    handles(ctx, b, Math.min(14, Math.max(5, Math.round(7 * scale))));
  }
  if (view.ends) {
    // annotate::end_handle_px
    const r = Math.min(10, Math.max(4, Math.round(5 * scale)));
    const ring = Math.max(1.5, r * 0.4);
    for (const [x, y] of view.ends) {
      ctx.beginPath();
      ctx.arc(x + 0.5, y + 1, r + ring / 2 + 1, 0, Math.PI * 2);
      ctx.fillStyle = "rgba(0,0,0,0.24)";
      ctx.fill();
      ctx.beginPath();
      ctx.arc(x + 0.5, y + 0.5, r, 0, Math.PI * 2);
      ctx.fillStyle = "#fff";
      ctx.fill();
      ctx.lineWidth = ring;
      ctx.strokeStyle = CAPTURE;
      ctx.stroke();
    }
  }
  ctx.restore();

  const c = chrome();
  const border = Math.max(2, Math.round(2 * scale));
  ctx.strokeStyle = CAPTURE;
  ctx.lineWidth = border;
  ctx.strokeRect(rect.x, rect.y, rect.w, rect.h);
  handles(ctx, rect, Math.min(18, Math.max(6, Math.round(8 * scale))));
  const chipY = Math.max(4, rect.y - Math.max(18, Math.round(26 * scale)));
  chip(ctx, c, rect.x, chipY, `${rect.w} × ${rect.h}`, scale, width);
  if (view.reshaping) return;

  panel(ctx, c, view.bar, Math.max(6, Math.round(8 * scale)));
  if (view.sub) panel(ctx, c, view.sub, Math.max(6, Math.round(8 * scale)));
  if (view.sizeWell) {
    const well = view.sizeWell;
    ctx.fillStyle = c.well;
    roundPath(ctx, well.x, well.y, well.w, well.h, Math.max(4, Math.round(6 * scale)));
    ctx.fill();
  }
  ctx.fillStyle = c.rule;
  for (const line of view.dividers) ctx.fillRect(line.x, line.y, Math.max(1, line.w), Math.max(1, line.h));
  for (const button of view.buttons) {
    const r = button.rect;
    if (button.plate) {
      const [color, alpha, radius] = button.plate;
      ctx.fillStyle = rgba(color, alpha / 255);
      roundPath(ctx, r.x, r.y, r.w, r.h, radius);
      ctx.fill();
    }
    if (button.swatch != null) {
      const color = button.swatch;
      const [red, green, blue] = [(color >> 16) & 255, (color >> 8) & 255, color & 255];
      ctx.fillStyle = rgba(color);
      ctx.beginPath();
      ctx.ellipse(r.x + r.w / 2, r.y + r.h / 2, r.w / 2, r.h / 2, 0, 0, Math.PI * 2);
      ctx.fill();
      const dark = red < 40 && green < 40 && blue < 40;
      const light = red > 230 && green > 230 && blue > 230;
      if (dark || light) {
        ctx.strokeStyle = dark ? c.faint : c.stroke;
        ctx.lineWidth = 1;
        ctx.stroke();
      }
      if (button.active) {
        const grow = Math.max(3, Math.round(3.5 * scale));
        ctx.strokeStyle = c.ink;
        ctx.lineWidth = Math.max(2, Math.round(2 * scale));
        ctx.beginPath();
        ctx.ellipse(r.x + r.w / 2, r.y + r.h / 2, r.w / 2 + grow, r.h / 2 + grow, 0, 0, Math.PI * 2);
        ctx.stroke();
      }
      continue;
    }
    if (button.glyph == null) continue;
    const image = glyph(button.glyph, button.tint, button.iconPx);
    if (!image) continue;
    const px = button.iconPx;
    ctx.drawImage(image, Math.round(r.x + (r.w - px) / 2), Math.round(r.y + (r.h - px) / 2), px, px);
  }
  if (view.tip) {
    const h = Math.round(22 * scale);
    chip(ctx, c, view.tip.x, Math.max(2, view.tip.y - h - Math.round(6 * scale)), view.tip.text, scale, width);
  }
}

let glyphSources: Promise<string[]> | null = null;

function loadGlyphs(): Promise<string[]> {
  glyphSources ??= editGlyphs().catch(() => {
    glyphSources = null;
    return [];
  });
  return glyphSources;
}

type Props = {
  initial: EditView;
  /// Physical size of the frozen frame.
  bitmap: { width: number; height: number };
  sample: Sample | null;
  /// Hide the page and wait until that is painted.
  blank: () => Promise<void>;
  /// Show the page again after a failed export.
  restore: (message: string) => void;
  /// The editor closed: free the frame.
  done: () => void;
  cancel: () => void;
};

/// The macOS screenshot editor. The model lives in Rust (`annotate_mac`); this
/// page forwards input in physical pixels and paints what comes back.
export function ShotEditor({ initial, bitmap, sample, blank, restore, done, cancel }: Props) {
  const layerRef = useRef<HTMLDivElement>(null);
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const textRef = useRef<HTMLTextAreaElement>(null);
  const colorRef = useRef<HTMLInputElement>(null);
  const viewRef = useRef(initial);
  const chainRef = useRef<Promise<void>>(Promise.resolve());
  const moveRef = useRef<{ x: number; y: number; sent: boolean } | null>(null);
  const imagesRef = useRef(new Map<string, HTMLImageElement>());
  const pickedRef = useRef(false);
  const closingRef = useRef(false);
  const [view, setView] = useState(initial);
  const [sources, setSources] = useState<string[]>([]);
  const [loaded, setLoaded] = useState(0);
  const [text, setText] = useState<TextBox | null>(null);
  const [rows, setRows] = useState(1);
  const [layout, setLayout] = useState({ width: 1, height: 1 });

  useEffect(() => {
    let live = true;
    void loadGlyphs().then((list) => {
      if (live) setSources(list);
    });
    return () => {
      live = false;
    };
  }, []);

  useLayoutEffect(() => {
    const layer = layerRef.current;
    if (!layer) return;
    const watch = () => {
      const bounds = layer.getBoundingClientRect();
      if (bounds.width > 0 && bounds.height > 0) setLayout({ width: bounds.width, height: bounds.height });
    };
    watch();
    const observer = new ResizeObserver(watch);
    observer.observe(layer);
    return () => observer.disconnect();
  }, []);

  function glyph(index: number, tint: number, px: number): HTMLImageElement | null {
    const source = sources[index];
    if (!source) return null;
    const key = `${index}:${tint}:${px}`;
    const cached = imagesRef.current.get(key);
    if (cached) return cached.complete && cached.naturalWidth > 0 ? cached : null;
    const svg = source
      .split("currentColor")
      .join(hex(tint))
      .replace("<svg ", `<svg xmlns="http://www.w3.org/2000/svg" width="${px}" height="${px}" `);
    const image = new Image();
    image.onload = () => setLoaded((count) => count + 1);
    image.src = `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`;
    imagesRef.current.set(key, image);
    return null;
  }

  useLayoutEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    if (canvas.width !== bitmap.width) canvas.width = bitmap.width;
    if (canvas.height !== bitmap.height) canvas.height = bitmap.height;
    const ctx = canvas.getContext("2d");
    if (!ctx) return;
    paintEditor(ctx, view, bitmap.width, bitmap.height, sample, glyph);
    // `glyph` reads `sources`; `loaded` repaints once an icon has decoded.
  }, [view, bitmap.width, bitmap.height, sources, loaded, sample]);

  useEffect(() => {
    if (text) textRef.current?.focus();
  }, [text]);

  function enqueue(task: () => Promise<void>) {
    chainRef.current = chainRef.current.then(task).catch((err) => {
      console.error("[tip] 截图编辑", err);
    });
  }

  function apply(next: EditView) {
    viewRef.current = next;
    setView(next);
  }

  async function handle(reply: EditReply) {
    apply(reply.view);
    if (reply.op) await run(reply.op);
  }

  async function run(op: EditOp) {
    if (op.kind === "text") {
      setRows(1);
      setText({ x: op.x, y: op.y, size: op.size, color: op.color });
      return;
    }
    if (op.kind === "pick") {
      const input = colorRef.current;
      if (input && !pickedRef.current) {
        input.value = hex(op.rgb);
        input.click();
      }
      pickedRef.current = false;
      return;
    }
    await act(op.action);
  }

  /// The selection's annotations alone, straight RGBA. Rust blends them over
  /// the captured pixels.
  function renderLayer(current: EditView): Uint8Array {
    const { rect } = current;
    const canvas = document.createElement("canvas");
    canvas.width = Math.max(1, rect.w);
    canvas.height = Math.max(1, rect.h);
    const ctx = canvas.getContext("2d");
    if (!ctx) throw new Error("无法绘制标注");
    ctx.translate(-rect.x, -rect.y);
    paintShapes(ctx, current.shapes, sample);
    const data = ctx.getImageData(0, 0, canvas.width, canvas.height).data;
    return new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
  }

  async function act(action: EditAction) {
    if (closingRef.current) return;
    if (action === "cancel") {
      closingRef.current = true;
      cancel();
      return;
    }
    if (action === "save" && !(await editChooseSave())) return;
    const current = viewRef.current;
    // 原位翻译 reads the original text and 长截图 captures the screen again.
    const layer = action === "translate" || action === "long" ? null : renderLayer(current);
    closingRef.current = true;
    await blank();
    try {
      await editExport(action, current.nonce, layer);
      done();
    } catch (err) {
      closingRef.current = false;
      restore(errorMessage(err));
    }
  }

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      const target = event.target;
      if (target instanceof HTMLTextAreaElement || target instanceof HTMLInputElement) return;
      if (!EDIT_CODES.has(event.code)) return;
      event.preventDefault();
      event.stopPropagation();
      if (event.repeat && !REPEATS.has(event.code)) return;
      const ctrl = event.metaKey || event.ctrlKey;
      const shift = event.shiftKey;
      enqueue(async () => handle(await editKey(event.code, ctrl, shift)));
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, []);

  useEffect(() => {
    let stop: (() => void) | undefined;
    let live = true;
    void onEditCancel(() => enqueue(() => act("cancel"))).then((unlisten) => {
      if (live) stop = unlisten;
      else unlisten();
    });
    return () => {
      live = false;
      stop?.();
    };
  }, []);

  function toPx(event: { clientX: number; clientY: number }) {
    const bounds = layerRef.current?.getBoundingClientRect();
    const w = bounds?.width || 1;
    const h = bounds?.height || 1;
    return {
      x: ((event.clientX - (bounds?.left ?? 0)) * bitmap.width) / w,
      y: ((event.clientY - (bounds?.top ?? 0)) * bitmap.height) / h,
    };
  }

  function send(kind: "down" | "up" | "right", x: number, y: number) {
    // Later moves start a new request behind this one.
    moveRef.current = null;
    enqueue(async () => handle(await editPointer(kind, x, y)));
  }

  function commitText() {
    const value = textRef.current?.value ?? "";
    setText(null);
    enqueue(async () => apply(await editText(value)));
  }

  function discardText() {
    setText(null);
    enqueue(async () => apply(await editText(null)));
  }

  function onPointerDown(event: ReactPointerEvent<HTMLDivElement>) {
    event.stopPropagation();
    if (event.target === textRef.current) return;
    if (event.button !== 0) {
      event.preventDefault();
      return;
    }
    if (text) {
      // The first press after typing only places the text, as on Windows.
      commitText();
      return;
    }
    event.currentTarget.setPointerCapture(event.pointerId);
    const { x, y } = toPx(event);
    send("down", x, y);
  }

  // Moves arrive faster than the round trip; only the newest unsent one goes.
  function onPointerMove(event: ReactPointerEvent<HTMLDivElement>) {
    event.stopPropagation();
    const { x, y } = toPx(event);
    const pending = moveRef.current;
    if (pending && !pending.sent) {
      pending.x = x;
      pending.y = y;
      return;
    }
    const slot = { x, y, sent: false };
    moveRef.current = slot;
    enqueue(async () => {
      slot.sent = true;
      await handle(await editPointer("move", slot.x, slot.y));
    });
  }

  function onPointerUp(event: ReactPointerEvent<HTMLDivElement>) {
    event.stopPropagation();
    const { x, y } = toPx(event);
    // A right click anywhere, the text box included, closes the capture.
    if (event.button === 2) {
      send("right", x, y);
      return;
    }
    if (event.target === textRef.current) return;
    if (event.button !== 0) return;
    // The colour panel has to open inside the click, not after the round trip.
    const picker = viewRef.current.buttons.find((button) => button.id === "picker");
    if (picker && contains(picker.rect, x, y) && colorRef.current) {
      colorRef.current.value = hex(viewRef.current.custom);
      pickedRef.current = true;
      colorRef.current.click();
    }
    send("up", x, y);
  }

  function onTextKey(event: ReactKeyboardEvent<HTMLTextAreaElement>) {
    event.stopPropagation();
    if (event.nativeEvent.isComposing || event.keyCode === 229) return;
    if (event.key === "Enter" && !event.shiftKey) {
      event.preventDefault();
      commitText();
    } else if (event.key === "Escape") {
      event.preventDefault();
      discardText();
    }
  }

  const sx = layout.width / Math.max(1, bitmap.width);
  const sy = layout.height / Math.max(1, bitmap.height);
  const picker = view.buttons.find((button) => button.id === "picker");

  return (
    <div
      ref={layerRef}
      className="capture-editor"
      style={{ cursor: view.cursor }}
      onPointerDown={onPointerDown}
      onPointerMove={onPointerMove}
      onPointerUp={onPointerUp}
      onContextMenu={(event) => {
        event.preventDefault();
        event.stopPropagation();
      }}
    >
      <canvas ref={canvasRef} className="capture-frame" />
      {text && (
        <textarea
          ref={textRef}
          className="capture-text"
          rows={rows}
          spellCheck={false}
          style={{
            left: text.x * sx,
            top: text.y * sy,
            width: Math.max(160, Math.min(text.size * 8, view.rect.x + view.rect.w - text.x)) * sx,
            color: hex(text.color),
            font: `600 ${text.size * sy}px ${FONT}`,
          }}
          onInput={(event) => setRows(Math.max(1, event.currentTarget.value.split("\n").length))}
          onKeyDown={onTextKey}
        />
      )}
      <input
        ref={colorRef}
        type="color"
        className="capture-color"
        tabIndex={-1}
        style={picker ? { left: picker.rect.x * sx, top: (picker.rect.y + picker.rect.h) * sy } : undefined}
        onInput={(event) => {
          const rgb = Number.parseInt(event.currentTarget.value.slice(1), 16);
          if (Number.isFinite(rgb)) enqueue(async () => apply(await editColor(rgb)));
        }}
      />
    </div>
  );
}
