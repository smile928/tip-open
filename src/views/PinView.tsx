import { useEffect, useRef, useState } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  errorMessage,
  onPinEvents,
  pinBitmap,
  pinClose,
  pinCopy,
  pinInfo,
  pinMenu,
  pinSave,
  pinTransparency,
  pinZoom,
  type PinInfo,
} from "../api";
import { CloseIcon } from "./icons";

function css(rgb: number): string {
  return `#${rgb.toString(16).padStart(6, "0")}`;
}

/** Room the close button and the bar keep from the image edge, in CSS px. */
const INSET = 6;
const CLOSE = 22;
/** Slider knob diameter; the track ends keep half of it clear. */
const KNOB = 14;
/** Longest the transparency track gets, however tall the pin is. */
const TRACK_MAX = 120;

/**
 * 置顶 (macOS): the pinned screenshot. Drag to move, the wheel or a pinch
 * zooms, ⌘+wheel or the bar on the right sets the transparency (up is more
 * transparent), double-click, Esc or the close button closes, ⌘C / ⌘S copy
 * and save, right click for the border and transparency menu. Only the image
 * and its border fade; the bar and the close button stay solid.
 */
export function PinView() {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const [info, setInfo] = useState<PinInfo | null>(null);
  const [hint, setHint] = useState<string | null>(null);
  const [hover, setHover] = useState(false);
  const hintTimer = useRef<number | undefined>(undefined);
  const clearRef = useRef(0);
  const barRef = useRef<HTMLDivElement>(null);
  const [sliding, setSliding] = useState(false);
  // Wheel steps arrive far faster than the window can resize; the factor
  // is gathered while one zoom is in flight.
  const zoom = useRef({ factor: 1, busy: false });

  function flash(text: string) {
    setHint(text);
    window.clearTimeout(hintTimer.current);
    hintTimer.current = window.setTimeout(() => setHint(null), 900);
  }

  useEffect(() => {
    let live = true;
    let stop: (() => void) | undefined;
    void onPinEvents({
      style: (next) => {
        clearRef.current = next.transparency;
        setInfo(next);
      },
      hint: flash,
    }).then((unlisten) => {
      if (live) stop = unlisten;
      else unlisten();
    });
    void (async () => {
      const first = await pinInfo();
      const pixels = await pinBitmap();
      const canvas = canvasRef.current;
      if (!live || !canvas) return;
      canvas.width = first.width;
      canvas.height = first.height;
      const ctx = canvas.getContext("2d");
      const data = new Uint8ClampedArray(pixels.buffer, pixels.byteOffset, first.width * first.height * 4);
      ctx?.putImageData(new ImageData(data, first.width, first.height), 0, 0);
      clearRef.current = first.transparency;
      setInfo(first);
      const win = getCurrentWindow();
      await win.show();
      await win.setFocus();
    })().catch((err) => console.error("[pin] open", err));
    return () => {
      live = false;
      stop?.();
      window.clearTimeout(hintTimer.current);
    };
  }, []);

  async function setTransparency(value: number) {
    const next = Math.min(100, Math.max(0, Math.round(value)));
    clearRef.current = next;
    setInfo((current) => (current ? { ...current, transparency: next } : current));
    flash(`透明度 ${next}%`);
    clearRef.current = await pinTransparency(next);
  }

  /** Transparency at a pointer height on the bar: bottom 0, top 100. */
  function valueAt(clientY: number): number {
    const bar = barRef.current?.getBoundingClientRect();
    if (!bar || bar.height <= 0) return clearRef.current;
    return ((bar.bottom - clientY) / bar.height) * 100;
  }

  function onBarDown(event: React.PointerEvent<HTMLDivElement>) {
    event.stopPropagation();
    if (event.button !== 0) return;
    event.currentTarget.setPointerCapture(event.pointerId);
    setSliding(true);
    void setTransparency(valueAt(event.clientY));
  }

  function onBarMove(event: React.PointerEvent<HTMLDivElement>) {
    if (sliding) void setTransparency(valueAt(event.clientY));
  }

  function onBarUp(event: React.PointerEvent<HTMLDivElement>) {
    event.currentTarget.releasePointerCapture(event.pointerId);
    setSliding(false);
  }

  async function runZoom() {
    const state = zoom.current;
    if (state.busy || state.factor === 1) return;
    const factor = state.factor;
    state.factor = 1;
    state.busy = true;
    try {
      flash(`${await pinZoom(factor)}%`);
    } catch (err) {
      console.error("[pin] zoom", err);
    } finally {
      state.busy = false;
      void runZoom();
    }
  }

  useEffect(() => {
    const onWheel = (event: WheelEvent) => {
      event.preventDefault();
      if (event.metaKey) {
        // Up is more transparent, the same way the bar goes.
        void setTransparency(clearRef.current + (event.deltaY < 0 ? 10 : -10));
        return;
      }
      // A mouse wheel notch is ~100 px of delta, a trackpad sends many small
      // ones, and a pinch arrives as ctrl+wheel with small deltas.
      const scale = event.ctrlKey ? 0.01 : 0.0015;
      const step = Math.min(1.25, Math.max(0.8, Math.exp(-event.deltaY * scale)));
      zoom.current.factor *= step;
      void runZoom();
    };
    const onKey = (event: KeyboardEvent) => {
      const cmd = event.metaKey || event.ctrlKey;
      if (event.key === "Escape") {
        event.preventDefault();
        void pinClose();
      } else if (cmd && event.code === "KeyC") {
        event.preventDefault();
        pinCopy()
          .then(() => flash("已复制"))
          .catch((err) => flash(errorMessage(err)));
      } else if (cmd && event.code === "KeyS") {
        event.preventDefault();
        pinSave()
          .then((saved) => saved && flash("已保存"))
          .catch((err) => flash(errorMessage(err)));
      }
    };
    window.addEventListener("wheel", onWheel, { passive: false });
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("wheel", onWheel);
      window.removeEventListener("keydown", onKey);
    };
  }, []);

  function onMouseDown(event: React.MouseEvent) {
    if (event.button !== 0) return;
    // The drag swallows the mouse-up, so a double click is read here.
    if (event.detail >= 2) {
      void pinClose();
      return;
    }
    void getCurrentWindow().startDragging();
  }

  function onContextMenu(event: React.MouseEvent) {
    event.preventDefault();
    void pinMenu().catch((err) => console.error("[pin] menu", err));
  }

  const border = info?.border ?? 0;
  const clear = info?.transparency ?? 0;
  const show = (hover || sliding) && info !== null;
  const roomy = window.innerWidth - border * 2 >= 60 && window.innerHeight - border * 2 >= 90;
  const barTop = border + INSET + CLOSE + 6 + KNOB / 2;
  return (
    <div
      className="pin"
      onMouseDown={onMouseDown}
      onContextMenu={onContextMenu}
      onMouseEnter={() => setHover(true)}
      onMouseLeave={() => setHover(false)}
    >
      <div
        className="pin-image"
        style={{ padding: border, background: info ? css(info.color) : "transparent", opacity: 1 - clear / 100 }}
      >
        <canvas ref={canvasRef} className="pin-canvas" />
      </div>
      {show && (
        <button
          type="button"
          className="pin-close close-button"
          title="关闭（Esc）"
          style={{ top: border + INSET, right: border + INSET, width: CLOSE, height: CLOSE }}
          onMouseDown={(event) => event.stopPropagation()}
          onClick={() => void pinClose()}
        >
          <CloseIcon size={13} />
        </button>
      )}
      {show && roomy && (
        <div
          className="pin-bar"
          role="slider"
          aria-label="透明度"
          aria-orientation="vertical"
          aria-valuemin={0}
          aria-valuemax={100}
          aria-valuenow={clear}
          style={{
            top: barTop - KNOB / 2,
            bottom: border + INSET,
            maxHeight: TRACK_MAX + KNOB,
            right: border + INSET + CLOSE / 2 - 8,
            padding: `${KNOB / 2}px 0`,
          }}
          onPointerDown={onBarDown}
          onPointerMove={onBarMove}
          onPointerUp={onBarUp}
          onMouseDown={(event) => event.stopPropagation()}
        >
          <div className="pin-bar-rail">
            <div className="pin-bar-track" ref={barRef}>
              <div className="pin-bar-fill" style={{ height: `${clear}%` }} />
            </div>
            <div className="pin-bar-knob" style={{ bottom: `calc(${clear}% - ${KNOB / 2}px)`, width: KNOB, height: KNOB }} />
          </div>
        </div>
      )}
      {hint && <div className="pin-hint">{hint}</div>}
    </div>
  );
}
