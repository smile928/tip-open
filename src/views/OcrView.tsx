import { useEffect, useRef, useState, type KeyboardEvent } from "react";
import {
  errorMessage,
  hideCurrentWindow,
  isTauri,
  ocrCopy,
  ocrPending,
  ocrPin,
  ocrReread,
  ocrSide,
  loadConfig,
  onConfigChanged,
  translateText,
  onOcrShow,
  type OcrShow,
} from "../api";
import { transformOcrText } from "../ocrText";
import { languageLabel, primaryLabel, type AppConfig } from "../defaults";
import { useNotice } from "../notice";
import { AppIcon } from "../brand";
import { CloseIcon, PinIcon } from "./icons";

type Side =
  | { phase: "loading"; partial?: string }
  | { phase: "done"; text: string; backup: string }
  | { phase: "error"; message: string };

/// How long the 翻译 pane takes to slide out; the window narrows after it.
const SIDE_LEAVE_MS = 180;

type Options = {
  /// A new result is appended instead of replacing the text.
  continuous: boolean;
  joinLines: boolean;
  ascii: boolean;
  /// 窗口置顶, the pin beside the close button.
  pinned: boolean;
};

const OPTIONS_KEY = "tip.ocr.options";
const DEFAULT_OPTIONS: Options = {
  continuous: false,
  joinLines: false,
  ascii: false,
  pinned: false,
};
const OPTION_LABELS: [keyof Options, string][] = [
  ["continuous", "连续识别模式"],
  ["joinLines", "取消换行"],
  ["ascii", "强制英文符号"],
];
const PREVIEW_TEXT = "The quick brown fox jumps\nover the lazy dog.\n\n截图识别的文字会出现在这里，可以先改再复制。";

function readOptions(): Options {
  try {
    const raw = localStorage.getItem(OPTIONS_KEY);
    if (!raw) return DEFAULT_OPTIONS;
    const saved = JSON.parse(raw) as Partial<Options>;
    return {
      continuous: saved.continuous === true,
      joinLines: saved.joinLines === true,
      ascii: saved.ascii === true,
      pinned: saved.pinned === true,
    };
  } catch {
    return DEFAULT_OPTIONS;
  }
}

function writeOptions(options: Options) {
  try {
    localStorage.setItem(OPTIONS_KEY, JSON.stringify(options));
  } catch {
    /* The options still apply for this run. */
  }
}

/// Two frames so the cleared window is what it holds when hidden.
/// WebKit shows a hidden window's last picture first on the next show.
function afterPaint(): Promise<void> {
  return new Promise((resolve) => {
    window.requestAnimationFrame(() => window.requestAnimationFrame(() => resolve()));
    window.setTimeout(resolve, 80);
  });
}

/// 识别结果: what 截图 OCR read, to check and edit before copying.
export function OcrView() {
  const notify = useNotice();
  const [options, setOptions] = useState<Options>(readOptions);
  const [text, setText] = useState("");
  const [note, setNote] = useState("");
  const [error, setError] = useState("");
  useEffect(() => {
    if (note) notify(note, "info");
  }, [note, notify]);
  useEffect(() => {
    if (error) notify(error, "err");
  }, [error, notify]);
  const [rereading, setRereading] = useState(false);
  /// A region has been read in this run, so 重新识别 has something to read.
  const [hasRegion, setHasRegion] = useState(false);
  /// The 翻译 pane on the right: closed, open, or sliding away.
  const [sideState, setSideState] = useState<"closed" | "open" | "leaving">("closed");
  const [side, setSide] = useState<Side>({ phase: "loading" });
  const [mainWidth, setMainWidth] = useState<number | null>(null);
  const [pair, setPair] = useState("");
  const [engine, setEngine] = useState("");
  const mainRef = useRef<HTMLDivElement>(null);
  const sideRef = useRef<"closed" | "open" | "leaving">("closed");
  const translateGen = useRef(0);
  const runTranslate = useRef<(value: string) => void>(() => {});
  sideRef.current = sideState;
  const optionsRef = useRef(options);
  const rawRef = useRef("");
  const lastNonce = useRef(0);
  const closing = useRef(false);
  const noteTimer = useRef(0);
  optionsRef.current = options;

  function applyRaw(next: string, current: Options = optionsRef.current): string {
    rawRef.current = next;
    const shown = transformOcrText(next, current);
    setText(shown);
    return shown;
  }

  useEffect(() => {
    let cancelled = false;
    let unlisten: (() => void) | undefined;
    const accept = (show: OcrShow) => {
      if (show.nonce <= lastNonce.current) return;
      lastNonce.current = show.nonce;
      closing.current = false;
      const incoming = show.text.trim();
      const previous = rawRef.current.trim();
      const shown = applyRaw(optionsRef.current.continuous && previous ? `${previous}\n${incoming}` : incoming);
      // An open 翻译 pane follows the new text.
      if (sideRef.current === "open" && shown.trim()) runTranslate.current(shown.trim());
      setHasRegion(true);
      setRereading(false);
      setNote("");
      setError("");
    };
    void ocrPin(optionsRef.current.pinned).catch((err) => setError(errorMessage(err)));
    let unlistenConfig: (() => void) | undefined;
    const applyConfig = (config: AppConfig) => {
      setPair(`${languageLabel(config.sourceLanguage)} → ${languageLabel(config.targetLanguage)}`);
      setEngine(primaryLabel(config));
    };
    void loadConfig()
      .then((config) => {
        if (!cancelled) applyConfig(config);
      })
      .catch(() => {});
    void onConfigChanged((config) => applyConfig(config)).then((stop) => {
      if (cancelled) stop();
      else unlistenConfig = stop;
    });
    if (!isTauri()) applyRaw(PREVIEW_TEXT);
    void (async () => {
      try {
        const pending = await ocrPending();
        if (pending && !cancelled) accept(pending);
      } catch (err) {
        console.error(errorMessage(err));
      }
      const stop = await onOcrShow(accept);
      if (cancelled) stop();
      else unlisten = stop;
    })();
    return () => {
      cancelled = true;
      unlisten?.();
      unlistenConfig?.();
      window.clearTimeout(noteTimer.current);
    };
  }, []);

  function toggle(key: keyof Options, value: boolean) {
    const next = { ...options, [key]: value };
    setOptions(next);
    writeOptions(next);
    if (key === "joinLines" || key === "ascii") setText(transformOcrText(rawRef.current, next));
    if (key === "pinned") void ocrPin(next.pinned).catch((err) => setError(errorMessage(err)));
  }

  function flash(message: string) {
    setNote(message);
    window.clearTimeout(noteTimer.current);
    noteTimer.current = window.setTimeout(() => setNote(""), 1600);
  }

  /** Hide, leaving the window empty so the next show cannot flash this text. */
  function close() {
    if (closing.current) return;
    closing.current = true;
    applyRaw("");
    setNote("");
    setError("");
    const hadSide = sideRef.current !== "closed";
    translateGen.current += 1;
    setSideState("closed");
    setMainWidth(null);
    void afterPaint()
      .then(() => (hadSide ? ocrSide(false) : undefined))
      .catch((err) => console.error(errorMessage(err)))
      .then(() => (closing.current ? hideCurrentWindow() : undefined));
  }

  async function copy(thenClose: boolean) {
    const value = text.trim();
    if (!value) {
      setError("没有可复制的文字");
      return;
    }
    try {
      await ocrCopy(value);
      setError("");
      if (thenClose) close();
      else flash("已复制");
    } catch (err) {
      setError(errorMessage(err));
    }
  }

  /// The new text arrives through `tip:ocr-show`, like any capture.
  async function reread() {
    if (rereading) return;
    setRereading(true);
    setError("");
    try {
      await ocrReread();
      if (!isTauri()) setRereading(false);
    } catch (err) {
      setRereading(false);
      setError(errorMessage(err));
    }
  }

  runTranslate.current = (value: string) => {
    const id = ++translateGen.current;
    setSide({ phase: "loading" });
    void translateText(value, (partial) => {
      if (translateGen.current === id) setSide({ phase: "loading", partial });
    })
      .then((result) => {
        if (translateGen.current !== id) return;
        setSide({
          phase: "done",
          text: result.text,
          backup: result.usedBackup ? `由备用引擎「${result.profileName}」译出。` : "",
        });
      })
      .catch((err: unknown) => {
        if (translateGen.current === id) setSide({ phase: "error", message: errorMessage(err) });
      });
  };

  /// 翻译 widens the window to the right and slides the pane into the new
  /// space; the text column keeps its width meanwhile.
  async function translate() {
    const value = text.trim();
    if (!value) return;
    if (sideRef.current !== "open") {
      // The browser preview has no window to grow; the pane shares the width.
      if (isTauri()) setMainWidth(mainRef.current?.getBoundingClientRect().width ?? null);
      try {
        await ocrSide(true);
      } catch (err) {
        setMainWidth(null);
        setError(errorMessage(err));
        return;
      }
      setSideState("open");
    }
    setError("");
    runTranslate.current(value);
  }

  function closeSide() {
    if (sideRef.current !== "open") return;
    translateGen.current += 1;
    setSideState("leaving");
    window.setTimeout(() => {
      void ocrSide(false)
        .catch((err) => setError(errorMessage(err)))
        .finally(() => {
          setSideState("closed");
          setMainWidth(null);
        });
    }, SIDE_LEAVE_MS);
  }

  async function copyTranslation() {
    if (side.phase !== "done" || !side.text.trim()) return;
    try {
      await ocrCopy(side.text);
      flash("已复制译文");
    } catch (err) {
      setError(errorMessage(err));
    }
  }

  useEffect(() => {
    const onKey = (event: globalThis.KeyboardEvent) => {
      if (event.key === "Escape") close();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  });

  function onTextKey(event: KeyboardEvent<HTMLTextAreaElement>) {
    if (event.key !== "Enter" || !(event.metaKey || event.ctrlKey)) return;
    event.preventDefault();
    void copy(true);
  }

  const count = [...text.replace(/\s/g, "")].length;

  return (
    <section className={sideState === "closed" ? "translate ocr-panel" : "translate ocr-panel with-side"}>
      <div
        ref={mainRef}
        className="ocr-main"
        style={mainWidth != null && sideState !== "closed" ? { flex: "none", width: mainWidth } : undefined}
      >
        <header className="hud-bar" data-tauri-drag-region="deep">
          <div className="titlebar-drag">
            <AppIcon className="mark-icon" size={18} />
            <span className="mark">识别结果</span>
            <span className="chips">
              <span className="chip">{count} 字</span>
              {options.continuous && <span className="chip">连续</span>}
            </span>
          </div>
          <button
            type="button"
            className={options.pinned ? "icon-button ocr-pin on" : "icon-button ocr-pin"}
            aria-label="窗口置顶"
            aria-pressed={options.pinned}
            title={options.pinned ? "取消置顶" : "窗口置顶"}
            onClick={() => toggle("pinned", !options.pinned)}
          >
            <PinIcon size={14} filled={options.pinned} />
          </button>
          <button type="button" className="icon-button close-button" aria-label="关闭识别结果" onClick={close}>
            <CloseIcon size={14} />
          </button>
        </header>

        <div className="ocr-body">
          <textarea
            aria-label="识别结果"
            value={text}
            spellCheck={false}
            placeholder="截图识别到的文字会出现在这里"
            onChange={(event) => {
              // Edits become the text the options work from.
              rawRef.current = event.target.value;
              setText(event.target.value);
            }}
            onKeyDown={onTextKey}
          />
        </div>

        <div className="ocr-options">
          {OPTION_LABELS.map(([key, label]) => (
            <label key={key} className="ocr-check">
              <input
                type="checkbox"
                checked={options[key]}
                onChange={(event) => toggle(key, event.target.checked)}
              />
              <span>{label}</span>
            </label>
          ))}
        </div>

        <footer className="ocr-actions">
          <p className="ocr-note" aria-live="polite">
            {rereading ? "正在重新识别…" : ""}
          </p>
          <button
            type="button"
            disabled={(!hasRegion && isTauri()) || rereading}
            title="按上次的选区位置重新截图并识别"
            onClick={() => void reread()}
          >
            重新识别当前区域
          </button>
          <button
            type="button"
            className={sideState === "open" ? "on" : undefined}
            disabled={!text.trim() || (sideState === "open" && side.phase === "loading")}
            onClick={() => void translate()}
          >
            {sideState === "open" ? "重新翻译" : "翻译"}
          </button>
          <button type="button" disabled={!text.trim()} onClick={() => void copy(false)}>
            拷贝
          </button>
          <button type="button" className="primary" disabled={!text.trim()} onClick={() => void copy(true)}>
            拷贝后退出
          </button>
        </footer>
      </div>

      {sideState !== "closed" && (
        <aside className={sideState === "leaving" ? "ocr-side leaving" : "ocr-side"} aria-live="polite">
          <header className="ocr-side-head" data-tauri-drag-region="deep">
            <h2>译文</h2>
            <span className="chips">
              {pair && <span className="chip">{pair}</span>}
              {engine && <span className="chip">{engine}</span>}
            </span>
            <button type="button" className="icon-button" aria-label="收起译文" onClick={closeSide}>
              <CloseIcon size={13} />
            </button>
          </header>
          <div className="ocr-side-body">
            {side.phase === "loading" ? (
              side.partial ? (
                <p className="translation-text">{side.partial}</p>
              ) : (
                <p className="placeholder">正在翻译…</p>
              )
            ) : side.phase === "error" ? (
              <p className="output-error">{side.message}</p>
            ) : (
              <>
                <p className="translation-text">{side.text}</p>
                {side.backup && <p className="sample-note">{side.backup}</p>}
              </>
            )}
          </div>
          <footer className="ocr-side-actions">
            <button type="button" disabled={side.phase !== "done"} onClick={() => void copyTranslation()}>
              拷贝译文
            </button>
          </footer>
        </aside>
      )}
    </section>
  );
}
