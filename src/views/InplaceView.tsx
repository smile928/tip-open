import { useEffect, useRef, useState } from "react";
import {
  copyInplace,
  dismissInplace,
  errorMessage,
  inplaceBmp,
  inplacePainted,
  inplaceState,
  isTauri,
  onInplaceOpen,
  onInplaceReady,
  type InplaceBlock,
} from "../api";
import { useNotice } from "../notice";

const SAMPLE: InplaceBlock[] = [
  {
    x: 36,
    y: 48,
    width: 280,
    height: 36,
    source: "Meeting notes",
    translation: "会议纪要",
    bg: [255, 252, 245],
    fg: [28, 32, 40],
  },
  {
    x: 36,
    y: 96,
    width: 420,
    height: 32,
    source: "Ship the overlay before Thursday.",
    translation: "周四前交上原位翻译。",
    bg: [255, 252, 245],
    fg: [28, 32, 40],
  },
];

export function InplaceView() {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const imageRef = useRef<ImageBitmap | null>(null);
  const blocksRef = useRef<InplaceBlock[]>([]);
  const nonceRef = useRef(0);
  const holdRef = useRef(false);
  const toggledRef = useRef(false);
  const [blocks, setBlocks] = useState<InplaceBlock[]>([]);
  const [loading, setLoading] = useState(isTauri());
  const [showSource, setShowSource] = useState(false);
  const notify = useNotice();
  const [error, setError] = useState("");
  useEffect(() => {
    if (error) notify(error, "err");
  }, [error, notify]);
  blocksRef.current = blocks;

  useEffect(() => {
    if (!isTauri()) {
      let cancelled = false;
      const canvas = document.createElement("canvas");
      canvas.width = 520;
      canvas.height = 180;
      const ctx = canvas.getContext("2d");
      if (ctx) {
        ctx.fillStyle = "#faf8f5";
        ctx.fillRect(0, 0, canvas.width, canvas.height);
        ctx.fillStyle = "#1c1917";
        ctx.font = "28px sans-serif";
        ctx.fillText("Meeting notes", 36, 74);
        ctx.font = "18px sans-serif";
        ctx.fillText("Ship the overlay before Thursday.", 36, 118);
      }
      void createImageBitmap(canvas).then((bitmap) => {
        if (cancelled) {
          bitmap.close();
          return;
        }
        imageRef.current = bitmap;
        setLoading(true);
        window.setTimeout(() => {
          if (cancelled) return;
          setBlocks(SAMPLE);
          setLoading(false);
        }, 500);
      });
      return () => {
        cancelled = true;
      };
    }
    let unlistenOpen = () => {};
    let unlistenReady = () => {};
    let cancelled = false;
    const applyOpen = (payload: { nonce: number }, reset: boolean) => {
        nonceRef.current = payload.nonce;
        setError("");
        if (reset) {
          // Drop the previous capture now, so nothing of it can be revealed.
          const canvas = canvasRef.current;
          if (canvas) {
            canvas.width = 1;
            canvas.height = 1;
          }
          blocksRef.current = [];
          setBlocks([]);
          setLoading(true);
          setShowSource(false);
          toggledRef.current = false;
        }
        void inplaceBmp(payload.nonce)
          .then((buffer) => createImageBitmap(new Blob([buffer], { type: "image/bmp" })))
          .then((bitmap) => {
            if (cancelled || nonceRef.current !== payload.nonce) {
              bitmap.close();
              return;
            }
            imageRef.current?.close();
            imageRef.current = bitmap;
            paint(canvasRef.current, bitmap, blocksRef.current, toggledRef.current);
            // Two frames: the new picture is on screen before the window is.
            window.requestAnimationFrame(() =>
              window.requestAnimationFrame(() => void inplacePainted(payload.nonce)),
            );
          })
          .catch((err) => setError(errorMessage(err)));
    };
    void (async () => {
      const pending = await inplaceState();
      if (!cancelled && pending) {
        if (pending.blocks.length > 0) blocksRef.current = pending.blocks;
        applyOpen(pending, pending.blocks.length === 0);
        if (pending.blocks.length > 0) {
          setBlocks(pending.blocks);
          setLoading(false);
        }
      }
      unlistenOpen = await onInplaceOpen((payload) => {
        applyOpen(payload, true);
      });
      unlistenReady = await onInplaceReady((payload) => {
        if (payload.nonce !== nonceRef.current) return;
        setBlocks(payload.blocks);
        setLoading(false);
      });
    })();
    return () => {
      cancelled = true;
      unlistenOpen();
      unlistenReady();
      imageRef.current?.close();
    };
  }, []);

  useEffect(() => {
    const image = imageRef.current;
    if (!image) return;
    paint(canvasRef.current, image, blocks, showSource);
  }, [blocks, showSource]);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        void dismissInplace();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  function holdSource(down: boolean) {
    holdRef.current = down;
    if (down) {
      setShowSource(true);
      return;
    }
    const elapsed = Date.now() - pressedAt.current;
    if (elapsed < 250) {
      toggledRef.current = !toggledRef.current;
    }
    setShowSource(toggledRef.current);
  }

  const pressedAt = useRef(0);

  return (
    <div className="inplace">
      <canvas ref={canvasRef} className="inplace-canvas" data-tauri-drag-region />
      {loading && !error && <p className="inplace-loading">正在翻译…</p>}
      <div className="inplace-tools">
        <button
          type="button"
          onClick={() => {
            if (!isTauri()) {
              setError("预览里没有剪贴板");
              return;
            }
            void copyInplace().catch((err) => setError(errorMessage(err)));
          }}
        >
          复制译文
        </button>
        <button
          type="button"
          className={showSource ? "primary" : undefined}
          onPointerDown={(event) => {
            pressedAt.current = Date.now();
            event.currentTarget.setPointerCapture(event.pointerId);
            holdSource(true);
          }}
          onPointerUp={() => holdSource(false)}
          onPointerCancel={() => holdSource(false)}
        >
          显示原文
        </button>
        <button type="button" onClick={() => void dismissInplace()}>
          关闭
        </button>
      </div>
    </div>
  );
}

/** Smallest translation size, in CSS pixels. Below this it cannot be read. */
const MIN_CSS_PX = 12;
const MAX_CSS_PX = 40;
const LINE_HEIGHT = 1.2;
const FAMILY = '"PingFang SC", "Microsoft YaHei", "Noto Sans CJK SC", sans-serif';

type Layout = { block: InplaceBlock; text: string; size: number; lines: string[]; height: number };

function paint(
  canvas: HTMLCanvasElement | null,
  image: ImageBitmap,
  blocks: InplaceBlock[],
  showSource: boolean,
) {
  if (!canvas) return;
  canvas.width = image.width;
  canvas.height = image.height;
  const ctx = canvas.getContext("2d");
  if (!ctx) return;
  ctx.drawImage(image, 0, 0);
  // Block boxes are in screenshot pixels, so sizes scale with the display.
  const dpr = window.devicePixelRatio || 1;
  const sizes = targetSizes(blocks, dpr);
  const layouts = blocks.map((block, index) =>
    layout(ctx, showSource ? block.source : block.translation, block, sizes[index] ?? MIN_CSS_PX * dpr, dpr),
  );
  // Patches first, then text: a translation taller than its line may run
  // into the next one, and the next patch must not paint over it.
  for (const { block, height } of layouts) {
    ctx.fillStyle = rgb(block.bg);
    const bottom = Math.min(image.height, block.y + Math.max(block.height, height) + 1);
    ctx.fillRect(block.x - 1, block.y - 1, block.width + 2, bottom - block.y + 1);
  }
  ctx.textBaseline = "top";
  for (const { block, size, lines, height } of layouts) {
    ctx.fillStyle = rgb(block.fg);
    ctx.font = `${size}px ${FAMILY}`;
    const lineH = size * LINE_HEIGHT;
    let y = block.y + Math.max(0, (block.height - height) / 2);
    for (const line of lines) {
      ctx.fillText(line, block.x + 2, y, Math.max(8, block.width - 4));
      y += lineH;
    }
  }
}

/// One size per block. Lines of about the same height (one paragraph, one
/// style) share the median size so a paragraph does not come out ragged.
function targetSizes(blocks: InplaceBlock[], dpr: number): number[] {
  const min = MIN_CSS_PX * dpr;
  const max = MAX_CSS_PX * dpr;
  const natural = blocks.map((block) => block.height * 0.78);
  const sorted = [...natural].sort((a, b) => a - b);
  const median = sorted[Math.floor(sorted.length / 2)] ?? min;
  return natural.map((size) => {
    const shared = Math.abs(size - median) <= median * 0.3 ? median : size;
    return Math.min(max, Math.max(min, shared));
  });
}

/// Shrink to fit the line's box, but never below the readable floor. Text
/// that still does not fit grows the patch downward instead.
function layout(ctx: CanvasRenderingContext2D, text: string, block: InplaceBlock, start: number, dpr: number): Layout {
  const floor = MIN_CSS_PX * dpr;
  const boxW = Math.max(8, block.width - 4);
  const boxH = Math.max(8, block.height - 2);
  let size = start;
  let lines = wrap(ctx, text, boxW, size, FAMILY);
  while (size > floor && lines.length * size * LINE_HEIGHT > boxH) {
    size = Math.max(floor, size * 0.92);
    lines = wrap(ctx, text, boxW, size, FAMILY);
  }
  return { block, text, size, lines, height: lines.length * size * LINE_HEIGHT };
}

function wrap(ctx: CanvasRenderingContext2D, text: string, width: number, size: number, family: string): string[] {
  ctx.font = `${size}px ${family}`;
  const lines: string[] = [];
  for (const paragraph of text.split("\n")) {
    let current = "";
    for (const ch of paragraph) {
      const next = current + ch;
      if (current && ctx.measureText(next).width > width) {
        lines.push(current);
        current = ch;
      } else {
        current = next;
      }
    }
    lines.push(current);
  }
  return lines.length > 0 ? lines : [""];
}

function rgb(color: [number, number, number]): string {
  return `rgb(${color[0]}, ${color[1]}, ${color[2]})`;
}
