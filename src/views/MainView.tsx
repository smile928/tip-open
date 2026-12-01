import { beginScreenshot, showWindow } from "../api";
import { liveHotkey, liveInplaceHotkey, liveScreenshotHotkey } from "../defaults";
import { Keys } from "./keys";

export function MainView() {
  const menuBar = liveHotkey().startsWith("Cmd");
  const host = menuBar ? "菜单栏" : "托盘";
  return (
    <main className="sheet main-view">
      <header className="sheet-head" data-tauri-drag-region="deep">
        <p className="eyebrow">Tip</p>
        <h1>在{host}运行</h1>
      </header>
      <p>
        翻译面板会一直隐藏，直到按下 <Keys combo={liveHotkey()} /> 划词，或 <Keys combo={liveScreenshotHotkey()} />{" "}
        截图翻译。<Keys combo={liveInplaceHotkey()} /> 在选区上原位显示译文。右键{host}图标打开菜单，左键没有动作。关闭窗口不会退出应用。
      </p>
      <div className="stack">
        <button type="button" className="primary" onClick={() => void showWindow("settings")}>
          打开设置
        </button>
        <button type="button" onClick={() => void showWindow("translate")}>
          显示翻译
        </button>
        <button type="button" onClick={() => void beginScreenshot("translate")}>
          截图翻译
        </button>
      </div>
    </main>
  );
}
