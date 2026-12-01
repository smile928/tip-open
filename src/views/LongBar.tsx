import { useEffect, useRef, useState, type ReactNode } from "react";
import { longFinish, longPreview, longState, type LongState } from "../api";
import { Keys } from "./keys";

const STATUS: Record<LongState["status"], { text: ReactNode; warn: boolean }> = {
  ready: { text: "准备中…", warn: false },
  lost: { text: "没对上，请往回滚一点", warn: true },
  full: { text: "已到最大高度", warn: true },
  scrolling: {
    text: (
      <>
        向下滚动鼠标滚轮，<Keys combo="Esc" /> 取消
      </>
    ),
    warn: false,
  },
};

/**
 * 长截图 panel (macOS), beside the region while the user scrolls the window
 * underneath. Left out of the capture, so it never shows in the image.
 */
export function LongBar() {
  const [state, setState] = useState<LongState>({ active: true, width: 0, rows: 0, status: "ready", version: 0 });
  const boxRef = useRef<HTMLDivElement>(null);
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const shown = useRef(-1);
  const finishing = useRef(false);

  useEffect(() => {
    let alive = true;
    let busy = false;
    const tick = async () => {
      if (busy) return;
      busy = true;
      try {
        const next = await longState();
        if (!alive) return;
        setState(next);
        const box = boxRef.current;
        const canvas = canvasRef.current;
        if (!next.rows || next.version === shown.current || !box || !canvas) return;
        const ratio = window.devicePixelRatio || 1;
        const image = await longPreview(Math.round(box.clientWidth * ratio), Math.round(box.clientHeight * ratio));
        if (!alive || !image) return;
        shown.current = next.version;
        canvas.width = image.width;
        canvas.height = image.height;
        canvas.style.width = `${image.width / ratio}px`;
        canvas.style.height = `${image.height / ratio}px`;
        canvas.getContext("2d")?.putImageData(image, 0, 0);
      } catch (err) {
        console.error("[longbar] state", err);
      } finally {
        busy = false;
      }
    };
    void tick();
    const timer = window.setInterval(() => void tick(), 120);
    return () => {
      alive = false;
      window.clearInterval(timer);
    };
  }, []);

  function finish(action: "copy" | "save" | "pin" | "cancel") {
    if (finishing.current) return;
    finishing.current = true;
    void longFinish(action).catch((err) => console.error("[longbar] finish", err));
  }

  const status = STATUS[state.status];
  const empty = state.rows === 0;
  return (
    <div className="long-bar">
      <div className="long-head" data-tauri-drag-region>
        <div className="long-title" data-tauri-drag-region>
          长截图{state.rows > 0 && <span>{`${state.width}×${state.rows}`}</span>}
        </div>
        <div className={status.warn ? "long-status is-warn" : "long-status"} data-tauri-drag-region>
          {status.text}
        </div>
      </div>
      <div className="long-preview" ref={boxRef}>
        <canvas ref={canvasRef} />
      </div>
      <div className="long-actions">
        <button type="button" className="long-btn is-primary" disabled={empty} onClick={() => finish("copy")}>
          复制
        </button>
        <button type="button" className="long-btn" disabled={empty} onClick={() => finish("save")}>
          保存
        </button>
        <button type="button" className="long-btn" disabled={empty} onClick={() => finish("pin")}>
          置顶
        </button>
        <button type="button" className="long-btn is-cancel" onClick={() => finish("cancel")}>
          取消
        </button>
      </div>
    </div>
  );
}
