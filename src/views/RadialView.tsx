import { listen } from "@tauri-apps/api/event";
import { useEffect, useRef, useState, type CSSProperties } from "react";
import {
  isTauri,
  loadConfig,
  radialChoose,
  radialDismiss,
  radialReady,
  radialSnapshot,
  showWindow,
  type RadialEntry,
  type RadialSnapshot,
} from "../api";
import { PelicanMark } from "../brand";
import { defaultConfig, type AppConfig } from "../defaults";
import { Keys } from "./keys";
import { MenuIcon } from "./TrayMenuView";

/** Keep in sync with `LOGICAL_SIZE` and `REACH` in `src-tauri/src/radial.rs`. */
const RING_RADIUS = 124;
const TILE = 50;

function entriesFrom(config: AppConfig): RadialEntry[] {
  return [
    { id: "selection", label: "划词翻译", hotkey: config.hotkey },
    { id: "annotate", label: "截图", hotkey: config.annotateHotkey },
    { id: "screenshot", label: "截图翻译", hotkey: config.screenshotHotkey },
    { id: "inplace", label: "截图原位翻译", hotkey: config.inplaceHotkey },
    { id: "ocr-copy", label: "截图 OCR", hotkey: config.ocrCopyHotkey },
    { id: "type", label: "输入翻译", hotkey: config.typeHotkey },
    { id: "record", label: "录屏", hotkey: config.recordHotkey },
    { id: "board", label: "屏幕画板", hotkey: config.boardHotkey },
    { id: "note", label: "新建便签", hotkey: config.noteHotkey },
    { id: "todo", label: "待办", hotkey: config.todoHotkey },
    { id: "settings", label: "设置", hotkey: config.settingsHotkey },
  ];
}

const PREVIEW: RadialSnapshot = {
  generation: 0,
  cx: 250,
  cy: 250,
  entries: entriesFrom(defaultConfig),
};

/**
 * Twelve o'clock first, then clockwise. Screen y points down, so a growing
 * angle already runs clockwise.
 */
export function ringAngle(index: number, count: number): number {
  return -90 + (360 / Math.max(count, 1)) * index;
}

/** Which side of its tile the name goes, so it points away from the hub. */
export function labelSide(angle: number): "top" | "bottom" | "left" | "right" {
  const rad = (angle * Math.PI) / 180;
  const across = Math.cos(rad);
  if (Math.abs(across) < 0.35) return Math.sin(rad) < 0 ? "top" : "bottom";
  return across > 0 ? "right" : "left";
}

export function RadialView() {
  // Empty until an open arrives: a ring left on the page would flash when the window shows.
  const [snap, setSnap] = useState<RadialSnapshot | null>(isTauri() ? null : PREVIEW);
  const [active, setActive] = useState<RadialEntry | null>(null);
  const [note, setNote] = useState("");
  const generation = useRef(-1);

  useEffect(() => {
    let unlisten = () => {};
    let cancelled = false;
    const apply = (next: RadialSnapshot) => {
      if (cancelled || next.generation === generation.current) return;
      generation.current = next.generation;
      setSnap(next);
      setActive(null);
      setNote("");
    };
    if (isTauri()) {
      void (async () => {
        const stop = await listen<RadialSnapshot>("tip:radial", (event) => apply(event.payload));
        if (cancelled) {
          stop();
          return;
        }
        const stopHide = await listen("tip:radial-hide", () => {
          generation.current = -1;
          setSnap(null);
          setActive(null);
        });
        if (cancelled) {
          stop();
          stopHide();
          return;
        }
        unlisten = () => {
          stop();
          stopHide();
        };
        const last = await radialSnapshot();
        if (last) apply(last);
        await radialReady();
      })();
    } else {
      void loadConfig().then((config) => apply({ ...PREVIEW, entries: entriesFrom(config) }));
    }
    return () => {
      cancelled = true;
      unlisten();
    };
  }, []);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      event.preventDefault();
      void dismiss();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  async function choose(id: string) {
    if (isTauri()) {
      await radialChoose(id);
      return;
    }
    if (id === "settings") await showWindow("settings");
    else if (id === "todo") await showWindow("todo");
    else setNote("预览里只演示展开，功能在桌面端");
  }

  async function dismiss() {
    if (isTauri()) {
      await radialDismiss();
      return;
    }
    setNote("已关闭");
  }

  const count = snap?.entries.length ?? 0;
  return (
    <div
      className="radial"
      data-menu="radial"
      onContextMenu={(event) => {
        event.preventDefault();
        void dismiss();
      }}
      onMouseDown={(event) => {
        if (event.target === event.currentTarget) void dismiss();
      }}
    >
      {/* Keyed by generation so every open replays the entrance. */}
      {snap ? (
      <div
        key={snap.generation}
        className="radial-ring"
        style={{ left: snap.cx, top: snap.cy, "--r": `${RING_RADIUS}px`, "--tile": `${TILE}px` } as CSSProperties}
      >
        <div className="radial-track" />
        <button
          type="button"
          className="radial-hub"
          aria-label="关闭"
          title={note || undefined}
          onClick={() => void dismiss()}
          onMouseEnter={() => setActive(null)}
        >
          <PelicanMark className="radial-logo" size={96} />
          {/* The line is always there, so the icon never shifts when a hotkey appears. */}
          <span className="radial-key">{active?.hotkey ? <Keys combo={active.hotkey} /> : null}</span>
        </button>
        {snap.entries.map((entry, index) => (
          <button
            key={entry.id}
            type="button"
            className={active?.id === entry.id ? "radial-tile is-active" : "radial-tile"}
            aria-label={entry.label}
            data-id={entry.id}
            style={
              {
                "--a": `${ringAngle(index, count)}deg`,
                "--i": index,
              } as CSSProperties
            }
            onMouseEnter={() => setActive(entry)}
            onFocus={() => setActive(entry)}
            onClick={() => void choose(entry.id)}
          >
            <span className="radial-icon">
              <MenuIcon id={entry.id} />
            </span>
            <span className={`radial-label radial-label-${labelSide(ringAngle(index, count))}`}>
              {entry.label}
            </span>
          </button>
        ))}
      </div>
      ) : null}
    </div>
  );
}
