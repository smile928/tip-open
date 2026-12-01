import { emit, listen } from "@tauri-apps/api/event";
import { useEffect, useRef } from "react";
import { boardClose, isTauri } from "../api";

/** Shared with `BoardBar`: the bar owns the tool state and sends it here. */
export type BoardTool = "pen" | "marker" | "line" | "arrow" | "rect" | "ellipse" | "eraser" | "mouse";
export type BoardSettings = { tool: BoardTool; color: string; size: number };
export type BoardCmd = "undo" | "redo" | "clear";
export const BOARD_TOOL_EVENT = "tip:board-tool";
export const BOARD_CMD_EVENT = "tip:board-cmd";
export const BOARD_HELLO_EVENT = "tip:board-hello";
/** Keep in sync with `RESET_EVENT` in `src-tauri/src/board.rs`. */
export const BOARD_RESET_EVENT = "tip:board-reset";
/** Digit keys pressed on the board, handled by the bar's numbered buttons. */
export const BOARD_KEY_EVENT = "tip:board-key";

type Shape = { tool: BoardTool; color: string; size: number; points: number[] };

function distToSegment(px: number, py: number, x0: number, y0: number, x1: number, y1: number): number {
  const dx = x1 - x0;
  const dy = y1 - y0;
  const len = dx * dx + dy * dy;
  const t = len === 0 ? 0 : Math.max(0, Math.min(1, ((px - x0) * dx + (py - y0) * dy) / len));
  return Math.hypot(px - (x0 + t * dx), py - (y0 + t * dy));
}

/** Outline of a shape as segments, for the eraser hit test. */
function segments(shape: Shape): number[][] {
  const p = shape.points;
  if (shape.tool === "pen" || shape.tool === "marker" || shape.tool === "line" || shape.tool === "arrow") {
    const out: number[][] = [];
    for (let i = 0; i + 3 < p.length; i += 2) out.push([p[i], p[i + 1], p[i + 2], p[i + 3]]);
    if (p.length === 2) out.push([p[0], p[1], p[0], p[1]]);
    return out;
  }
  const [x0, y0, x1, y1] = p;
  if (shape.tool === "rect") {
    return [
      [x0, y0, x1, y0],
      [x1, y0, x1, y1],
      [x1, y1, x0, y1],
      [x0, y1, x0, y0],
    ];
  }
  const cx = (x0 + x1) / 2;
  const cy = (y0 + y1) / 2;
  const rx = Math.abs(x1 - x0) / 2;
  const ry = Math.abs(y1 - y0) / 2;
  const out: number[][] = [];
  for (let i = 0; i < 32; i += 1) {
    const a = (i / 32) * Math.PI * 2;
    const b = ((i + 1) / 32) * Math.PI * 2;
    out.push([cx + rx * Math.cos(a), cy + ry * Math.sin(a), cx + rx * Math.cos(b), cy + ry * Math.sin(b)]);
  }
  return out;
}

function drawShape(ctx: CanvasRenderingContext2D, shape: Shape) {
  const p = shape.points;
  ctx.save();
  ctx.strokeStyle = shape.color;
  ctx.fillStyle = shape.color;
  ctx.lineCap = "round";
  ctx.lineJoin = "round";
  ctx.lineWidth = shape.tool === "marker" ? shape.size * 4 : shape.size;
  if (shape.tool === "marker") ctx.globalAlpha = 0.35;
  ctx.beginPath();
  if (shape.tool === "pen" || shape.tool === "marker") {
    ctx.moveTo(p[0], p[1]);
    if (p.length === 2) ctx.lineTo(p[0] + 0.01, p[1]);
    for (let i = 2; i + 1 < p.length; i += 2) {
      const mx = (p[i - 2] + p[i]) / 2;
      const my = (p[i - 1] + p[i + 1]) / 2;
      ctx.quadraticCurveTo(p[i - 2], p[i - 1], mx, my);
    }
    if (p.length > 2) ctx.lineTo(p[p.length - 2], p[p.length - 1]);
    ctx.stroke();
  } else if (shape.tool === "line" || shape.tool === "arrow") {
    const [x0, y0, x1, y1] = p;
    ctx.moveTo(x0, y0);
    ctx.lineTo(x1, y1);
    ctx.stroke();
    if (shape.tool === "arrow") {
      const angle = Math.atan2(y1 - y0, x1 - x0);
      const head = Math.max(12, shape.size * 4);
      ctx.beginPath();
      ctx.moveTo(x1, y1);
      ctx.lineTo(x1 - head * Math.cos(angle - 0.45), y1 - head * Math.sin(angle - 0.45));
      ctx.lineTo(x1 - head * Math.cos(angle + 0.45), y1 - head * Math.sin(angle + 0.45));
      ctx.closePath();
      ctx.fill();
    }
  } else if (shape.tool === "rect") {
    const [x0, y0, x1, y1] = p;
    ctx.strokeRect(Math.min(x0, x1), Math.min(y0, y1), Math.abs(x1 - x0), Math.abs(y1 - y0));
  } else if (shape.tool === "ellipse") {
    const [x0, y0, x1, y1] = p;
    ctx.ellipse((x0 + x1) / 2, (y0 + y1) / 2, Math.abs(x1 - x0) / 2, Math.abs(y1 - y0) / 2, 0, 0, Math.PI * 2);
    ctx.stroke();
  }
  ctx.restore();
}

export function BoardView() {
  const canvas = useRef<HTMLCanvasElement>(null);
  const settings = useRef<BoardSettings>({ tool: "pen", color: "#ef4444", size: 4 });
  const shapes = useRef<Shape[]>([]);
  const history = useRef<Shape[][]>([]);
  const future = useRef<Shape[][]>([]);
  const current = useRef<Shape | null>(null);
  const erasing = useRef(false);

  useEffect(() => {
    const el = canvas.current;
    if (!el) return;
    const ctx = el.getContext("2d");
    if (!ctx) return;

    const redraw = () => {
      const dpr = window.devicePixelRatio || 1;
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      ctx.clearRect(0, 0, el.width, el.height);
      for (const shape of shapes.current) drawShape(ctx, shape);
      if (current.current) drawShape(ctx, current.current);
    };
    const resize = () => {
      const dpr = window.devicePixelRatio || 1;
      el.width = Math.round(window.innerWidth * dpr);
      el.height = Math.round(window.innerHeight * dpr);
      redraw();
    };
    const commit = (next: Shape[]) => {
      history.current.push(shapes.current);
      if (history.current.length > 200) history.current.shift();
      future.current = [];
      shapes.current = next;
      redraw();
    };
    const run = (cmd: BoardCmd) => {
      if (cmd === "undo" && history.current.length) {
        future.current.push(shapes.current);
        shapes.current = history.current.pop()!;
      } else if (cmd === "redo" && future.current.length) {
        history.current.push(shapes.current);
        shapes.current = future.current.pop()!;
      } else if (cmd === "clear" && shapes.current.length) {
        commit([]);
        return;
      }
      redraw();
    };
    const eraseAt = (x: number, y: number) => {
      const reach = Math.max(10, settings.current.size * 3);
      const keep = shapes.current.filter(
        (shape) => !segments(shape).some(([x0, y0, x1, y1]) => distToSegment(x, y, x0, y0, x1, y1) <= reach + shape.size / 2),
      );
      if (keep.length !== shapes.current.length) commit(keep);
    };

    const down = (event: PointerEvent) => {
      if (event.button !== 0) return;
      el.setPointerCapture(event.pointerId);
      const { tool, color, size } = settings.current;
      if (tool === "mouse") return;
      if (tool === "eraser") {
        erasing.current = true;
        eraseAt(event.clientX, event.clientY);
        return;
      }
      const freehand = tool === "pen" || tool === "marker";
      current.current = {
        tool,
        color,
        size,
        points: freehand
          ? [event.clientX, event.clientY]
          : [event.clientX, event.clientY, event.clientX, event.clientY],
      };
      redraw();
    };
    const move = (event: PointerEvent) => {
      if (erasing.current) {
        eraseAt(event.clientX, event.clientY);
        return;
      }
      const shape = current.current;
      if (!shape) return;
      if (shape.tool === "pen" || shape.tool === "marker") {
        shape.points.push(event.clientX, event.clientY);
      } else {
        let x = event.clientX;
        let y = event.clientY;
        if (event.shiftKey && (shape.tool === "rect" || shape.tool === "ellipse")) {
          const side = Math.max(Math.abs(x - shape.points[0]), Math.abs(y - shape.points[1]));
          x = shape.points[0] + Math.sign(x - shape.points[0] || 1) * side;
          y = shape.points[1] + Math.sign(y - shape.points[1] || 1) * side;
        }
        shape.points[2] = x;
        shape.points[3] = y;
      }
      redraw();
    };
    const up = () => {
      erasing.current = false;
      const shape = current.current;
      current.current = null;
      if (shape) commit([...shapes.current, shape]);
    };
    const key = (event: KeyboardEvent) => {
      const ctrl = event.ctrlKey || event.metaKey;
      if (event.key === "Escape") void boardClose();
      else if (ctrl && event.key.toLowerCase() === "z" && !event.shiftKey) run("undo");
      else if (ctrl && (event.key.toLowerCase() === "y" || (event.key.toLowerCase() === "z" && event.shiftKey))) run("redo");
      else if (event.key === "Delete") run("clear");
      else if (!ctrl && !event.altKey && /^[0-9]$/.test(event.key)) void emit(BOARD_KEY_EVENT, { key: event.key });
      else return;
      event.preventDefault();
    };

    resize();
    window.addEventListener("resize", resize);
    el.addEventListener("pointerdown", down);
    el.addEventListener("pointermove", move);
    el.addEventListener("pointerup", up);
    el.addEventListener("pointercancel", up);
    window.addEventListener("keydown", key);
    const stops: Array<Promise<() => void>> = [];
    if (isTauri()) {
      stops.push(
        listen<BoardSettings>(BOARD_TOOL_EVENT, (event) => {
          settings.current = event.payload;
          el.style.cursor = event.payload.tool === "eraser" ? "cell" : "crosshair";
        }),
      );
      stops.push(listen<{ cmd: BoardCmd }>(BOARD_CMD_EVENT, (event) => run(event.payload.cmd)));
      // The window is reused; closing the board starts the next one empty.
      stops.push(
        listen(BOARD_RESET_EVENT, () => {
          shapes.current = [];
          history.current = [];
          future.current = [];
          current.current = null;
          erasing.current = false;
          redraw();
        }),
      );
      void Promise.all(stops).then(() => emit(BOARD_HELLO_EVENT));
    }
    return () => {
      window.removeEventListener("resize", resize);
      el.removeEventListener("pointerdown", down);
      el.removeEventListener("pointermove", move);
      el.removeEventListener("pointerup", up);
      el.removeEventListener("pointercancel", up);
      window.removeEventListener("keydown", key);
      for (const stop of stops) void stop.then((fn) => fn());
    };
  }, []);

  return <canvas ref={canvas} className="board-canvas" />;
}
