import { emit, listen } from "@tauri-apps/api/event";
import { useEffect, useRef, useState } from "react";
import { boardClose, boardPassthrough, isTauri } from "../api";
import {
  BOARD_CMD_EVENT,
  BOARD_HELLO_EVENT,
  BOARD_KEY_EVENT,
  BOARD_RESET_EVENT,
  BOARD_TOOL_EVENT,
  type BoardCmd,
  type BoardSettings,
  type BoardTool,
} from "./BoardView";
import {
  ArrowIcon,
  CloseIcon,
  EllipseIcon,
  EraserIcon,
  GripIcon,
  LineIcon,
  MarkerIcon,
  MouseIcon,
  PenIcon,
  RectIcon,
  RedoIcon,
  TrashIcon,
  UndoIcon,
} from "./icons";

const TOOLS: Array<{ id: BoardTool; label: string; icon: React.ReactNode }> = [
  { id: "mouse", label: "鼠标（操作桌面，保留笔迹）", icon: <MouseIcon /> },
  { id: "pen", label: "画笔", icon: <PenIcon /> },
  { id: "marker", label: "荧光笔", icon: <MarkerIcon /> },
  { id: "line", label: "直线", icon: <LineIcon /> },
  { id: "arrow", label: "箭头", icon: <ArrowIcon /> },
  { id: "rect", label: "矩形（Shift 正方形）", icon: <RectIcon /> },
  { id: "ellipse", label: "椭圆（Shift 正圆）", icon: <EllipseIcon /> },
  { id: "eraser", label: "橡皮擦", icon: <EraserIcon /> },
];

/** Number keys, in the order of the numbered buttons: the tools, then 撤销 and 重做. */
const DIGITS = ["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"];
const UNDO_KEY = DIGITS[TOOLS.length];
const REDO_KEY = DIGITS[TOOLS.length + 1];

const COLORS = ["#ef4444", "#f97316", "#eab308", "#22c55e", "#3b82f6", "#ffffff", "#18181b"];
const SIZES = [2, 4, 8];

/** Tool strip for 屏幕画板. Also opened from 录屏's 画笔 button. */
export function BoardBar() {
  const [state, setState] = useState<BoardSettings>({ tool: "pen", color: COLORS[0], size: SIZES[1] });
  const latest = useRef(state);
  latest.current = state;

  useEffect(() => {
    if (!isTauri()) return;
    void emit(BOARD_TOOL_EVENT, state);
    void boardPassthrough(state.tool === "mouse");
  }, [state]);

  useEffect(() => {
    if (!isTauri()) return;
    const stop = listen(BOARD_HELLO_EVENT, () => void emit(BOARD_TOOL_EVENT, latest.current));
    // Reopening starts in a drawing tool, not in 鼠标 mode.
    const reset = listen(BOARD_RESET_EVENT, () => {
      if (latest.current.tool === "mouse") setState({ ...latest.current, tool: "pen" });
    });
    const digits = listen<{ key: string }>(BOARD_KEY_EVENT, (event) => press(event.payload.key));
    const key = (event: KeyboardEvent) => {
      const ctrl = event.ctrlKey || event.metaKey;
      if (event.key === "Escape") void boardClose();
      else if (ctrl && event.key.toLowerCase() === "z" && !event.shiftKey) send("undo");
      else if (ctrl && event.key.toLowerCase() === "y") send("redo");
      else if (event.key === "Delete") send("clear");
      else if (!ctrl && !event.altKey && press(event.key)) {
        // handled
      } else return;
      event.preventDefault();
    };
    window.addEventListener("keydown", key);
    return () => {
      window.removeEventListener("keydown", key);
      void stop.then((fn) => fn());
      void reset.then((fn) => fn());
      void digits.then((fn) => fn());
    };
  }, []);

  function send(cmd: BoardCmd) {
    void emit(BOARD_CMD_EVENT, { cmd });
  }

  /** Run the button numbered `key`. Works whether the bar or the board has focus. */
  function press(key: string): boolean {
    const index = DIGITS.indexOf(key);
    if (index < 0) return false;
    if (index < TOOLS.length) {
      setState({ ...latest.current, tool: TOOLS[index].id });
    } else if (key === UNDO_KEY) {
      send("undo");
    } else if (key === REDO_KEY) {
      send("redo");
    } else {
      return false;
    }
    return true;
  }

  // 鼠标 mode passes clicks to the desktop, so key presses usually go there
  // too. The numbers would mislead, so they are hidden until a drawing tool
  // is picked again.
  const passthrough = state.tool === "mouse";
  const keyed = (label: string, key: string) => (passthrough ? label : `${label}（${key}）`);

  return (
    <div className={passthrough ? "board-bar is-passthrough" : "board-bar"}>
      <div className="board-grip" data-tauri-drag-region title="拖动">
        <GripIcon size={16} />
      </div>
      <div className="board-group">
        {TOOLS.map((tool, index) => (
          <button
            key={tool.id}
            type="button"
            title={keyed(tool.label, DIGITS[index])}
            className={state.tool === tool.id ? "board-btn is-on" : "board-btn"}
            onClick={() => setState({ ...state, tool: tool.id })}
          >
            {tool.icon}
            <kbd className="board-key">{DIGITS[index]}</kbd>
          </button>
        ))}
      </div>
      <span className="board-sep" />
      <div className="board-group">
        {COLORS.map((color) => (
          <button
            key={color}
            type="button"
            title={color}
            className={state.color === color ? "board-color is-on" : "board-color"}
            style={{ background: color }}
            onClick={() => setState({ ...state, color, tool: state.tool === "mouse" || state.tool === "eraser" ? "pen" : state.tool })}
          />
        ))}
      </div>
      <span className="board-sep" />
      <div className="board-group">
        {SIZES.map((size) => (
          <button
            key={size}
            type="button"
            title={`粗细 ${size}`}
            className={state.size === size ? "board-btn is-on" : "board-btn"}
            onClick={() => setState({ ...state, size })}
          >
            <span className="board-dot" style={{ width: size + 4, height: size + 4 }} />
          </button>
        ))}
      </div>
      <span className="board-sep" />
      <div className="board-group">
        <button type="button" className="board-btn" title={keyed("撤销", `${UNDO_KEY} 或 Ctrl+Z`)} onClick={() => send("undo")}>
          <UndoIcon />
          <kbd className="board-key">{UNDO_KEY}</kbd>
        </button>
        <button type="button" className="board-btn" title={keyed("重做", `${REDO_KEY} 或 Ctrl+Y`)} onClick={() => send("redo")}>
          <RedoIcon />
          <kbd className="board-key">{REDO_KEY}</kbd>
        </button>
        <button type="button" className="board-btn" title={keyed("清空", "Delete")} onClick={() => send("clear")}>
          <TrashIcon />
          <kbd className="board-key">Del</kbd>
        </button>
        <button type="button" className="board-btn board-exit" title={keyed("退出画板", "Esc")} onClick={() => void boardClose()}>
          <CloseIcon />
          <kbd className="board-key">Esc</kbd>
        </button>
      </div>
    </div>
  );
}
