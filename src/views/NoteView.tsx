import { useEffect, useRef, useState } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  currentWindowLabel,
  errorMessage,
  isTauri,
  noteCreate,
  noteDelete,
  noteGet,
  notePicture,
  noteSetPinned,
  noteUpdate,
  noteViewPicture,
  onNotePicture,
  onNoteReload,
  type Note,
} from "../api";
import { useNotice } from "../notice";
import { CheckIcon, CloseIcon, EditIcon, PinIcon, PlusIcon } from "./icons";

/**
 * A flat `tint` of the note's colour over the frosted card (`--note-base` in
 * styles.css). `swatch` is the solid picker dot. Keep the ids in sync with
 * `COLORS` in `src-tauri/src/notes.rs`.
 */
const PALETTE: Record<string, { tint: string; swatch: string; label: string }> = {
  yellow: { tint: "rgba(214, 226, 92, 0.5)", swatch: "#d4e25c", label: "黄" },
  green: { tint: "rgba(94, 214, 186, 0.48)", swatch: "#5ed6ba", label: "绿" },
  blue: { tint: "rgba(120, 196, 240, 0.5)", swatch: "#78c4f0", label: "蓝" },
  pink: { tint: "rgba(232, 168, 204, 0.46)", swatch: "#e8a8cc", label: "粉" },
  purple: { tint: "rgba(176, 190, 245, 0.52)", swatch: "#b0bef5", label: "紫" },
  gray: { tint: "rgba(148, 168, 188, 0.32)", swatch: "#94a8bc", label: "灰" },
};

const BASE = "var(--note-base)";
/** Slightly denser glass for the floating header and colour row. */
const SOLID = "var(--note-solid)";

const fill = (color: string) => `linear-gradient(${color}, ${color})`;

function noteBackground(tint: string): string {
  return `linear-gradient(165deg, color-mix(in srgb, #fff 42%, transparent), transparent 42%), ${fill(tint)}, ${fill(BASE)}`;
}

function cover(tint: string): string {
  return `${fill(tint)}, ${fill(SOLID)}`;
}

/** Travel, in CSS px, after which a press drags the note instead of clicking it. */
const DRAG_SLOP = 4;

/**
 * A press drags the note. With `onClick`, a press that stays put is a click
 * (opening a picture) and only a moved press drags. The scrollbar is left
 * alone so a long note can still be scrolled.
 */
function useNoteDrag(onClick?: () => void) {
  const press = useRef<{ x: number; y: number } | null>(null);

  function onPointerDown(event: React.PointerEvent) {
    if (event.button !== 0) return;
    const el = event.currentTarget as HTMLElement;
    if (event.nativeEvent.offsetX > el.clientWidth || event.nativeEvent.offsetY > el.clientHeight) return;
    // A second click of a double-click edits; it must not start a drag.
    if (!onClick && event.detail >= 2) return;
    event.preventDefault();
    if (onClick) {
      press.current = { x: event.clientX, y: event.clientY };
      return;
    }
    void getCurrentWindow().startDragging();
  }

  function onPointerMove(event: React.PointerEvent) {
    const start = press.current;
    if (!start || Math.hypot(event.clientX - start.x, event.clientY - start.y) < DRAG_SLOP) return;
    press.current = null;
    void getCurrentWindow().startDragging();
  }

  function onPointerUp() {
    if (!press.current) return;
    press.current = null;
    onClick?.();
  }

  return {
    onPointerDown,
    onPointerMove,
    onPointerUp,
    onPointerCancel: () => {
      press.current = null;
    },
  };
}

/**
 * A 便利贴's picture. A click opens it full size in the screenshot editor; a
 * press that moves drags the note. Reloads when the editor saves it back.
 */
function NotePicture({ id, onError }: { id: string; onError: (message: string) => void }) {
  const [url, setUrl] = useState("");
  const [version, setVersion] = useState(0);
  const drag = useNoteDrag(() => {
    noteViewPicture(id).catch((err) => onError(errorMessage(err)));
  });

  useEffect(() => {
    let live = true;
    let stop: (() => void) | undefined;
    void onNotePicture((changed) => {
      if (changed === id) setVersion((value) => value + 1);
    }).then((unlisten) => {
      if (live) stop = unlisten;
      else unlisten();
    });
    return () => {
      live = false;
      stop?.();
    };
  }, [id]);

  useEffect(() => {
    if (!isTauri()) return;
    let live = true;
    let made = "";
    notePicture(id)
      .then((bytes) => {
        if (!live) return;
        made = URL.createObjectURL(new Blob([bytes], { type: "image/png" }));
        setUrl(made);
      })
      .catch((err) => onError(errorMessage(err)));
    return () => {
      live = false;
      if (made) URL.revokeObjectURL(made);
    };
  }, [id, version, onError]);

  return (
    <div className="note-picture" title="点击放大查看和标注，拖动可移动" {...drag}>
      {url && <img src={url} alt="便利贴图片" draggable={false} />}
    </div>
  );
}

export function NoteView() {
  const [note, setNote] = useState<Note | null>(null);
  const [text, setText] = useState("");
  const [editing, setEditing] = useState(
    () => new URLSearchParams(window.location.search).get("edit") === "1",
  );
  const dragText = useNoteDrag();
  const notify = useNotice();
  const [error, setError] = useState("");
  useEffect(() => {
    if (error) notify(error, "err");
  }, [error, notify]);
  const loaded = useRef(false);
  const area = useRef<HTMLTextAreaElement>(null);

  useEffect(() => {
    const label = currentWindowLabel() ?? "";
    const load = () =>
      void noteGet(label).then((value) => {
        setNote(value);
        setText(value?.text ?? "");
        loaded.current = true;
      });
    load();
    let stop = () => {};
    void onNoteReload((id) => {
      if (label === `note-${id}`) load();
    }).then((unlisten) => (stop = unlisten));
    return () => stop();
  }, []);

  // Save typing after a short pause.
  useEffect(() => {
    if (!loaded.current || !note) return;
    const timer = window.setTimeout(() => {
      noteUpdate(note.id, { text }).catch((err) => setError(errorMessage(err)));
    }, 300);
    return () => window.clearTimeout(timer);
  }, [text, note]);

  useEffect(() => {
    if (editing) {
      const el = area.current;
      el?.focus();
      el?.setSelectionRange(el.value.length, el.value.length);
    }
  }, [editing]);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape" || (event.key === "Enter" && event.ctrlKey)) {
        if (editing) {
          event.preventDefault();
          setEditing(false);
        }
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [editing]);

  if (!note) return <div className="note" />;
  const palette = PALETTE[note.color] ?? PALETTE.yellow;
  const picture = Boolean(note.image);

  async function togglePin() {
    if (!note) return;
    const pinned = !note.pinned;
    setNote({ ...note, pinned });
    await noteSetPinned(note.id, pinned).catch((err) => setError(errorMessage(err)));
  }

  async function pickColor(color: string) {
    if (!note) return;
    setNote({ ...note, color });
    await noteUpdate(note.id, { color }).catch((err) => setError(errorMessage(err)));
  }

  async function remove() {
    if (!note) return;
    await noteDelete(note.id);
  }

  return (
    <div className="note" style={{ background: noteBackground(palette.tint) }}>
      {/* The pushpin shows the 置顶 state. */}
      <span className={note.pinned ? "note-pin is-on" : "note-pin"} aria-hidden="true" />
      {/* Header and colour row float over the text and appear on hover only. */}
      <div
        className="note-bar"
        style={{ background: cover(palette.tint) }}
        data-tauri-drag-region
      >
        <button
          type="button"
          className={note.pinned ? "note-btn note-btn-pin is-on" : "note-btn note-btn-pin"}
          title={note.pinned ? "取消置顶（便签仍留在桌面）" : "置顶"}
          aria-pressed={note.pinned}
          onClick={() => void togglePin()}
        >
          <PinIcon size={15} filled={note.pinned} />
        </button>
        {!picture && (
          <button
            type="button"
            className={editing ? "note-btn note-btn-edit is-on" : "note-btn note-btn-edit"}
            title={editing ? "完成编辑（Esc）" : "编辑"}
            aria-pressed={editing}
            onClick={() => setEditing(!editing)}
          >
            {editing ? <CheckIcon size={16} /> : <EditIcon size={15} />}
          </button>
        )}
        <button type="button" className="note-btn note-btn-new" title="新建便签" onClick={() => void noteCreate()}>
          <PlusIcon size={16} />
        </button>
        <div className="note-drag" data-tauri-drag-region />
        <button type="button" className="note-btn note-btn-delete" title="删除便签" onClick={() => void remove()}>
          <CloseIcon size={16} />
        </button>
      </div>
      {picture ? (
        <NotePicture id={note.id} onError={setError} />
      ) : editing ? (
        <div className="note-edit">
          <textarea
            ref={area}
            className="note-area"
            value={text}
            placeholder="写点什么…"
            spellCheck={false}
            onChange={(event) => setText(event.target.value)}
          />
          <div
            className="note-colors"
            role="radiogroup"
            aria-label="颜色"
            style={{ background: cover(palette.tint) }}
          >
            {Object.entries(PALETTE).map(([id, item]) => (
              <button
                key={id}
                type="button"
                role="radio"
                aria-checked={note.color === id}
                title={item.label}
                className={note.color === id ? "note-swatch is-on" : "note-swatch"}
                style={{ background: item.swatch }}
                onClick={() => void pickColor(id)}
              />
            ))}
          </div>
        </div>
      ) : (
        <div className="note-text" title="拖动可移动，双击编辑" onDoubleClick={() => setEditing(true)} {...dragText}>
          {text.trim() ? text : <span className="note-empty">双击开始编辑</span>}
        </div>
      )}
      {null}
    </div>
  );
}
