import { useEffect } from "react";
import { editorKeyDebug, isTauri } from "./api";
import { useWindowKind } from "./hooks";
import { BoardBar } from "./views/BoardBar";
import { BoardView } from "./views/BoardView";
import { InplaceView } from "./views/InplaceView";
import { LongBar } from "./views/LongBar";
import { MainView } from "./views/MainView";
import { NoteView } from "./views/NoteView";
import { OcrView } from "./views/OcrView";
import { OverlayView } from "./views/OverlayView";
import { RadialView } from "./views/RadialView";
import { PinView } from "./views/PinView";
import { PreviewNav } from "./views/PreviewNav";
import { RecBar } from "./views/RecBar";
import { NoticeProvider } from "./notice";
import { SettingsView } from "./views/SettingsView";
import { TodoView } from "./views/TodoView";
import { ToastView } from "./views/ToastView";
import { TranslatePanel } from "./views/TranslatePanel";
import { TrayMenuView } from "./views/TrayMenuView";

const TITLES = {
  main: "Tip",
  translate: "Tip",
  ocr: "识别结果",
  settings: "设置",
  overlay: "截图",
  toast: "Tip",
  inplace: "Tip",
  traymenu: "traymenu",
  note: "便签",
  board: "屏幕画板",
  boardbar: "画板工具",
  recbar: "录屏",
  pin: "置顶",
  longbar: "长截图",
  todo: "待办",
  radial: "超级快捷键",
} as const;

export default function App() {
  const kind = useWindowKind();

  useEffect(() => {
    if (!kind) return;
    document.body.dataset.window = kind;
    document.title = TITLES[kind];
  }, [kind]);

  useEffect(() => {
    if (!isTauri()) return;
    const onKey = (event: KeyboardEvent) => {
      const shortcut = event.ctrlKey || event.metaKey || event.altKey;
      const named = event.key === "Escape" || event.key === "Delete" || event.key === "Backspace" || event.key === "Enter";
      if (!shortcut && !named) return;
      void editorKeyDebug({
        key: event.key,
        code: event.code,
        ctrl: event.ctrlKey || event.metaKey,
        shift: event.shiftKey,
        alt: event.altKey,
        repeat: event.repeat,
      });
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, []);

  if (!kind) {
    return <div className="boot">Tip</div>;
  }

  const stage = {
    main: <MainView />,
    translate: <TranslatePanel />,
    ocr: <OcrView />,
    settings: <SettingsView />,
    overlay: <OverlayView />,
    toast: <ToastView />,
    inplace: <InplaceView />,
    traymenu: <TrayMenuView />,
    note: <NoteView />,
    board: <BoardView />,
    boardbar: <BoardBar />,
    recbar: <RecBar />,
    pin: <PinView />,
    longbar: <LongBar />,
    todo: <TodoView />,
    radial: <RadialView />,
  }[kind];

  return (
    <NoticeProvider>
      <div className={isTauri() ? "shell" : "shell shell-preview"}>
        <div className={`stage stage-${kind}`}>{stage}</div>
        {!isTauri() && <PreviewNav current={kind} />}
      </div>
    </NoticeProvider>
  );
}
