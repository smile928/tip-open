import { listen } from "@tauri-apps/api/event";
import { useEffect, useRef, useState } from "react";
import {
  isTauri,
  loadConfig,
  onConfigChanged,
  showWindow,
  trayMenuChoose,
  trayMenuDismiss,
  trayMenuReady,
  trayMenuSnapshot,
  type TrayMenuEntry,
  type TrayMenuSnapshot,
} from "../api";
import { defaultConfig, type AppConfig } from "../defaults";
import { useNotice } from "../notice";

function entriesFrom(config: AppConfig): TrayMenuEntry[] {
  return [
    { id: "selection", label: "划词翻译", hotkey: config.hotkey, separator: false },
    { id: "annotate", label: "截图", hotkey: config.annotateHotkey, separator: false },
    { id: "screenshot", label: "截图翻译", hotkey: config.screenshotHotkey, separator: false },
    { id: "inplace", label: "截图原位翻译", hotkey: config.inplaceHotkey, separator: false },
    { id: "ocr-copy", label: "截图 OCR", hotkey: config.ocrCopyHotkey, separator: false },
    { id: "type", label: "输入翻译", hotkey: config.typeHotkey, separator: false },
    { id: "", label: "", hotkey: "", separator: true },
    { id: "record", label: "录屏", hotkey: config.recordHotkey, separator: false },
    { id: "board", label: "屏幕画板", hotkey: config.boardHotkey, separator: false },
    { id: "note", label: "新建便签", hotkey: config.noteHotkey, separator: false },
    { id: "todo", label: "待办", hotkey: config.todoHotkey, separator: false },
    { id: "relay", label: "隔空互联（订阅版）", hotkey: "", separator: false },
    { id: "", label: "", hotkey: "", separator: true },
    {
      id: "settings",
      label: "设置",
      hotkey: config.settingsHotkey,
      separator: false,
      badge: new URLSearchParams(location.search).has("update"),
    },
    { id: "", label: "", hotkey: "", separator: true },
    { id: "quit", label: "退出", hotkey: "", separator: false },
  ];
}

function firstSelectable(entries: TrayMenuEntry[]): number {
  const index = entries.findIndex((entry) => !entry.separator);
  return index < 0 ? 0 : index;
}

function stepIndex(entries: TrayMenuEntry[], from: number, direction: 1 | -1): number {
  const count = entries.length;
  if (count === 0) return 0;
  let index = from;
  for (let hop = 0; hop < count; hop += 1) {
    index = (index + direction + count) % count;
    if (!entries[index]?.separator) return index;
  }
  return from;
}

export function TrayMenuView() {
  const notify = useNotice();
  const [entries, setEntries] = useState<TrayMenuEntry[]>(() => entriesFrom(defaultConfig));
  const [active, setActive] = useState(0);
  const [note, setNote] = useState("");
  useEffect(() => {
    if (note) notify(note, "info");
  }, [note, notify]);
  const menuRef = useRef<HTMLDivElement>(null);
  const generation = useRef(0);
  const entriesRef = useRef(entries);
  const activeRef = useRef(active);
  entriesRef.current = entries;
  activeRef.current = active;

  useEffect(() => {
    let unlisten = () => {};
    let cancelled = false;
    const apply = (next: TrayMenuEntry[], nextGeneration: number) => {
      if (cancelled) return;
      setEntries(next);
      if (nextGeneration !== generation.current) {
        generation.current = nextGeneration;
        setActive(firstSelectable(next));
        menuRef.current?.focus();
      }
    };
    if (isTauri()) {
      void (async () => {
        const stop = await listen<TrayMenuSnapshot>("tip:tray-menu", (event) =>
          apply(event.payload.entries, event.payload.generation),
        );
        if (cancelled) {
          stop();
          return;
        }
        unlisten = stop;
        const snap = await trayMenuSnapshot();
        apply(snap.entries, snap.generation);
        await trayMenuReady();
      })();
    } else {
      void loadConfig().then((config) => apply(entriesFrom(config), 0));
      void onConfigChanged((config) => apply(entriesFrom(config), generation.current)).then((stop) => {
        if (cancelled) stop();
        else unlisten = stop;
      });
    }
    return () => {
      cancelled = true;
      unlisten();
    };
  }, []);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      const rows = entriesRef.current;
      if (event.key === "ArrowDown" || event.key === "ArrowUp") {
        event.preventDefault();
        const direction = event.key === "ArrowDown" ? 1 : -1;
        setActive(stepIndex(rows, activeRef.current, direction));
        return;
      }
      if (event.key === "Enter") {
        event.preventDefault();
        const row = rows[activeRef.current];
        if (row && !row.separator) void choose(row.id);
        return;
      }
      if (event.key === "Escape") {
        event.preventDefault();
        void dismiss();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  async function choose(id: string) {
    if (!id) return;
    if (isTauri()) {
      await trayMenuChoose(id);
      return;
    }
    if (id === "settings") await showWindow("settings");
    else if (id === "annotate") setNote("截图编辑在桌面端");
    else if (id === "screenshot" || id === "inplace" || id === "ocr-copy") await showWindow("overlay");
    else if (id === "selection" || id === "type") await showWindow("translate");
    else if (id === "todo") await showWindow("todo");
    else if (id === "quit") setNote("预览不会退出");
  }

  async function dismiss() {
    if (isTauri()) {
      await trayMenuDismiss();
      return;
    }
    setNote("已关闭");
    menuRef.current?.classList.add("is-dismissed");
  }

  return (
    <div className="tray-menu-host">
      <div
        ref={menuRef}
        className="tray-menu"
        role="menu"
        aria-label="Tip"
        tabIndex={0}
        data-menu="tray"
        onContextMenu={(event) => event.preventDefault()}
      >
        {entries.map((entry, index) =>
          entry.separator ? (
            <div key={`sep-${index}`} className="tray-sep" role="separator" />
          ) : (
            <button
              key={entry.id}
              type="button"
              role="menuitem"
              className={index === active ? "tray-item is-active" : "tray-item"}
              data-id={entry.id}
              data-active={index === active ? "true" : "false"}
              onMouseEnter={() => setActive(index)}
              onClick={() => void choose(entry.id)}
            >
              <MenuIcon id={entry.id} />
              <span className="tray-label">{entry.label}</span>
              {entry.badge && <span className="tray-new">new</span>}
              <Keycaps hotkey={entry.hotkey} />
            </button>
          ),
        )}
      </div>
      {null}
    </div>
  );
}

function Keycaps({ hotkey }: { hotkey: string }) {
  const parts = hotkey
    .split("+")
    .map((part) => part.trim())
    .filter(Boolean);
  if (parts.length === 0) return null;
  return (
    <span className="tray-keys">
      {parts.map((part) => (
        <kbd key={part}>{part}</kbd>
      ))}
    </span>
  );
}

/** One 24×24 line glyph per feature; colour comes from the row or tile. */
function Glyph({ children }: { children: React.ReactNode }) {
  return (
    <svg
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.5}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      {children}
    </svg>
  );
}

/** Corner brackets shared by the screenshot features: the capture frame. */
function Corners() {
  return <path d="M3 8V5a2 2 0 0 1 2-2h3M16 3h3a2 2 0 0 1 2 2v3M21 16v3a2 2 0 0 1-2 2h-3M8 21H5a2 2 0 0 1-2-2v-3" />;
}

export function MenuIcon({ id }: { id: string }) {
  switch (id) {
    case "selection":
      return (
        <Glyph>
          <path d="m5 8 6 6M4 14l6-6 2-3M2 5h12M7 2h1M22 22l-5-10-5 10M14 18h6" />
        </Glyph>
      );
    case "annotate":
      return (
        <Glyph>
          <Corners />
          <path d="m9 15 6-6M13.5 7.5l3 3" />
        </Glyph>
      );
    case "screenshot":
      return (
        <Glyph>
          <Corners />
          <path d="m8.5 16 3.5-8 3.5 8M9.8 13.2h4.4" />
        </Glyph>
      );
    case "inplace":
      return (
        <Glyph>
          <Corners />
          <path d="M8 12h8M13 9l3 3-3 3" />
        </Glyph>
      );
    case "ocr-copy":
      return (
        <Glyph>
          <Corners />
          <path d="M8 9h8M8 12h6M8 15h4" />
        </Glyph>
      );
    case "type":
      return (
        <Glyph>
          <rect x="2" y="6" width="20" height="12" rx="2" />
          <path d="M6 10v4M10 12h7M14 9l3 3-3 3" />
        </Glyph>
      );
    case "record":
      return (
        <Glyph>
          <circle cx="12" cy="12" r="9" />
          <circle cx="12" cy="12" r="3.5" fill="currentColor" stroke="none" />
        </Glyph>
      );
    case "board":
      return (
        <Glyph>
          <path d="M12 20h9" />
          <path d="M16.4 3.6a2.1 2.1 0 0 1 3 3L7.4 18.6a2 2 0 0 1-.9.5l-2.9.9.9-2.9a2 2 0 0 1 .5-.9Z" />
        </Glyph>
      );
    case "note":
      return (
        <Glyph>
          <path d="M16 3H5a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h14a2 2 0 0 0 2-2V8Z" />
          <path d="M15 3v4a2 2 0 0 0 2 2h4M7 13h7M7 17h4" />
        </Glyph>
      );
    case "todo":
      return (
        <Glyph>
          <path d="m3 6 2 2 4-4M3 16l2 2 4-4M13 6h8M13 12h8M13 18h8" />
        </Glyph>
      );
    case "relay":
      return (
        <Glyph>
          <path d="M8 3 4 7l4 4M4 7h16M16 21l4-4-4-4M20 17H4" />
        </Glyph>
      );
    case "settings":
      return (
        <Glyph>
          <path d="M12.22 2h-.44a2 2 0 0 0-2 2v.18a2 2 0 0 1-1 1.73l-.43.25a2 2 0 0 1-2 0l-.15-.08a2 2 0 0 0-2.73.73l-.22.38a2 2 0 0 0 .73 2.73l.15.1a2 2 0 0 1 1 1.72v.51a2 2 0 0 1-1 1.74l-.15.09a2 2 0 0 0-.73 2.73l.22.38a2 2 0 0 0 2.73.73l.15-.08a2 2 0 0 1 2 0l.43.25a2 2 0 0 1 1 1.73V20a2 2 0 0 0 2 2h.44a2 2 0 0 0 2-2v-.18a2 2 0 0 1 1-1.73l.43-.25a2 2 0 0 1 2 0l.15.08a2 2 0 0 0 2.73-.73l.22-.39a2 2 0 0 0-.73-2.73l-.15-.08a2 2 0 0 1-1-1.74v-.5a2 2 0 0 1 1-1.74l.15-.09a2 2 0 0 0 .73-2.73l-.22-.38a2 2 0 0 0-2.73-.73l-.15.08a2 2 0 0 1-2 0l-.43-.25a2 2 0 0 1-1-1.73V4a2 2 0 0 0-2-2z" />
          <circle cx="12" cy="12" r="3" />
        </Glyph>
      );
    default:
      return (
        <Glyph>
          <path d="M12 2v10M18.4 6.6a9 9 0 1 1-12.77.04" />
        </Glyph>
      );
  }
}
