import { getCurrentWindow } from "@tauri-apps/api/window";
import { useEffect, useRef, useState, type KeyboardEvent } from "react";
import {
  errorMessage,
  loadConfig,
  onConfigChanged,
  openAccessibilitySettings,
  onTranslateShow,
  onWindowBlur,
  pendingTranslate,
  ping,
  showWindow,
  hideCurrentWindow,
  isTauri,
  translateText,
} from "../api";
import {
  SAMPLE_SELECTION,
  captureStartsTranslation,
  languageLabel,
  primaryLabel,
  liveHotkey,
  type AppConfig,
  type TranslateShow,
} from "../defaults";
import { AppIcon } from "../brand";
import { CloseIcon } from "./icons";
import { Keys } from "./keys";

/** A blur this soon after showing is the show itself settling focus. */
const BLUR_GRACE_MS = 300;

/** A header drag counts as over once the window has held still this long. */
const DRAG_SETTLE_MS = 300;

/// Two frames so the cleared panel is what the window holds when hidden.
/// WebKit shows a hidden window's last picture first on the next show.
function afterPaint(): Promise<void> {
  return new Promise((resolve) => {
    window.requestAnimationFrame(() => window.requestAnimationFrame(() => resolve()));
    window.setTimeout(resolve, 80);
  });
}

type PingState = "loading" | "ready" | "error";
type TranslatePhase = "idle" | "loading" | "done" | "error" | "preview";

export function TranslatePanel() {
  const [source, setSource] = useState("");
  const [origin, setOrigin] = useState<string | null>(null);
  const [pair, setPair] = useState("自动检测 → 简体中文");
  const [engine, setEngine] = useState("未连接");
  const [pingState, setPingState] = useState<PingState>("loading");
  const [version, setVersion] = useState("");
  const [phase, setPhase] = useState<TranslatePhase>("idle");
  const [translation, setTranslation] = useState("");
  const [translationError, setTranslationError] = useState("");
  const [backupNote, setBackupNote] = useState("");
  const [autoOn, setAutoOn] = useState(true);
  const [hotkeyLabel, setHotkeyLabel] = useState(liveHotkey);
  const generation = useRef(0);
  const runTranslate = useRef<(text: string, id: number) => void>(() => {});
  const shownAt = useRef(0);
  const closing = useRef(false);

  function clearTranslation() {
    generation.current += 1;
    setTranslation("");
    setTranslationError("");
    setBackupNote("");
    setPhase("idle");
  }

  /** Hide, leaving the panel empty so the next show cannot flash this result. */
  const closePanel = useRef(() => {});
  closePanel.current = () => {
    if (closing.current) return;
    closing.current = true;
    const id = ++generation.current;
    setSource("");
    setOrigin(null);
    setTranslation("");
    setTranslationError("");
    setBackupNote("");
    setPhase("idle");
    void afterPaint()
      // A capture that arrived meanwhile keeps the panel up.
      .then(() => (generation.current === id ? hideCurrentWindow() : undefined))
      .finally(() => {
        closing.current = false;
      });
  };

  useEffect(() => {
    const onKey = (event: globalThis.KeyboardEvent) => {
      if (event.key === "Escape") closePanel.current();
    };
    // The header is a `data-tauri-drag-region`. Windows blurs the window as
    // soon as that drag begins, and the page sees a mouse-up and button-less
    // moves while the button is still held. So the drag ends at the first
    // button-less move after the window has settled, and focus comes back then.
    let dragging = false;
    let refocus = false;
    let lastMove = 0;
    const onDown = (event: MouseEvent) => {
      if (event.button !== 0) return;
      if (!(event.target instanceof Element) || !event.target.closest(".hud-bar")) return;
      dragging = true;
      refocus = false;
      lastMove = Date.now();
    };
    const onMove = (event: MouseEvent) => {
      if (!dragging || event.buttons !== 0) return;
      if (Date.now() - lastMove < DRAG_SETTLE_MS) return;
      dragging = false;
      if (refocus && isTauri()) void getCurrentWindow().setFocus().catch(() => undefined);
      refocus = false;
    };
    window.addEventListener("keydown", onKey);
    window.addEventListener("mousedown", onDown, true);
    window.addEventListener("mousemove", onMove, true);
    let unlisten: (() => void) | undefined;
    let unlistenMove: (() => void) | undefined;
    let cancelled = false;
    if (isTauri()) {
      void getCurrentWindow()
        .onMoved(() => {
          lastMove = Date.now();
        })
        .then((stop) => {
          if (cancelled) stop();
          else unlistenMove = stop;
        });
    }
    void onWindowBlur(() => {
      if (Date.now() - shownAt.current <= BLUR_GRACE_MS) return;
      if (dragging) {
        refocus = true;
        return;
      }
      closePanel.current();
    }).then((stop) => {
      if (cancelled) stop();
      else unlisten = stop;
    });
    return () => {
      cancelled = true;
      window.removeEventListener("keydown", onKey);
      window.removeEventListener("mousedown", onDown, true);
      window.removeEventListener("mousemove", onMove, true);
      unlisten?.();
      unlistenMove?.();
    };
  }, []);

  useEffect(() => {
    let cancelled = false;
    let unlistenConfig: (() => void) | undefined;
    let unlistenShow: (() => void) | undefined;

    const applyConfig = (config: AppConfig) => {
      setPair(
        `${languageLabel(config.sourceLanguage)} → ${languageLabel(config.targetLanguage)}`,
      );
      setEngine(primaryLabel(config));
      setAutoOn(config.autoTranslateOnSelection);
      setHotkeyLabel(config.hotkey.trim() || liveHotkey());
      generation.current += 1;
      setTranslation("");
      setTranslationError("");
      setBackupNote("");
      setPhase("idle");
    };

    const applyShow = (payload: TranslateShow) => {
      shownAt.current = Date.now();
      const id = ++generation.current;
      setSource(payload.text);
      setOrigin(payload.origin);
      setTranslation("");
      setTranslationError("");
      setBackupNote("");
      if (captureStartsTranslation(Boolean(payload.autoTranslate), payload.text, payload.origin)) {
        runTranslate.current(payload.text.trim(), id);
      } else {
        setPhase("idle");
      }
    };

    void (async () => {
      try {
        const config = await loadConfig();
        if (!cancelled) applyConfig(config);
      } catch {
        /* Keep the default pair if config cannot be read yet. */
      }
      if (cancelled) return;

      try {
        const result = await ping();
        if (cancelled) return;
        setVersion(result.version);
        setPingState(result.ok ? "ready" : "error");
      } catch {
        if (!cancelled) setPingState("error");
      }
      if (cancelled) return;

      if (!isTauri()) {
        applyShow({ text: SAMPLE_SELECTION, origin: "sample", autoTranslate: false });
      } else {
        try {
          const pending = await pendingTranslate();
          if (pending && !cancelled) applyShow(pending);
        } catch (error) {
          console.error(errorMessage(error));
        }
      }
      if (cancelled) return;

      unlistenConfig = await onConfigChanged((config) => {
        if (!cancelled) applyConfig(config);
      });
      if (cancelled) {
        unlistenConfig();
        return;
      }
      unlistenShow = await onTranslateShow((payload) => {
        if (!cancelled) applyShow(payload);
      });
      if (cancelled) unlistenShow();
    })();

    return () => {
      cancelled = true;
      unlistenConfig?.();
      unlistenShow?.();
    };
  }, []);

  runTranslate.current = (text: string, id: number) => {
    if (!isTauri()) {
      if (generation.current !== id) return;
      setTranslation("");
      setBackupNote("");
      setTranslationError("浏览器预览不会请求翻译引擎。");
      setPhase("preview");
      return;
    }
    setPhase("loading");
    setTranslation("");
    setTranslationError("");
    setBackupNote("");
    void translateText(text, (soFar) => {
      if (generation.current === id) setTranslation(soFar);
    })
      .then((result) => {
        if (generation.current !== id) return;
        setTranslation(result.text);
        setBackupNote(result.usedBackup ? `由备用引擎「${result.profileName}」译出。` : "");
        setPhase("done");
      })
      .catch((error: unknown) => {
        if (generation.current !== id) return;
        setTranslation("");
        setTranslationError(errorMessage(error));
        setPhase("error");
      });
  };

  function onTranslate() {
    const text = source.trim();
    if (!text) {
      clearTranslation();
      return;
    }
    if (phase === "loading") return;
    const id = ++generation.current;
    runTranslate.current(text, id);
  }

  function onSourceKeyDown(event: KeyboardEvent<HTMLTextAreaElement>) {
    if (event.key !== "Enter" || event.shiftKey || event.altKey) return;
    if (!event.ctrlKey && !event.metaKey) return;
    event.preventDefault();
    onTranslate();
  }

  const versionLabel =
    pingState === "loading"
      ? "…"
      : pingState === "error"
        ? "离线"
        : version === "preview"
          ? "预览"
          : `v${version}`;

  return (
    <section className="translate">
      <header className="hud-bar" data-tauri-drag-region="deep">
        <div className="titlebar-drag">
          <AppIcon className="mark-icon" size={18} />
          <span className="mark">Tip</span>
          {/* Status, not controls: plain text with dot separators, so nothing here looks clickable. */}
          <span className="hud-meta">
            <span className="hud-meta-pair">{pair}</span>
            <span>{engine}</span>
            {origin === "selection" && <span>来自选区</span>}
            {origin === "clipboard-fallback" && <span>来自复制</span>}
            {origin === "ocr" && <span>来自截图</span>}
          </span>
        </div>
        <button
          type="button"
          className="icon-button close-button"
          aria-label="隐藏翻译面板"
          onClick={() => closePanel.current()}
        >
          <CloseIcon size={14} />
        </button>
      </header>

      <div className="source">
        <label htmlFor="selection">选区</label>
        <textarea
          id="selection"
          value={source}
          spellCheck={false}
          placeholder={
            origin === "empty" || origin === "empty-no-accessibility"
              ? "没有读到选中的文字"
              : "选中的文字会出现在这里"
          }
          onChange={(event) => {
            setSource(event.target.value);
            setOrigin(null);
            clearTranslation();
          }}
          onKeyDown={onSourceKeyDown}
        />
        {origin === "sample" && (
          <p className="sample-note">示例句子。浏览器预览不会读取系统选区。</p>
        )}
        {origin === "empty" && (
          <>
            <p className="sample-note">没有读到选中的文字。上一次的内容不会留在这里。</p>
            <p className="sample-note permission-inline">
              如果确实选中了文字，多半是「辅助功能」权限没生效。
              <button
                type="button"
                className="text-button"
                onClick={() => void openAccessibilitySettings()}
              >
                检查权限
              </button>
            </p>
          </>
        )}
        {origin === "empty-no-accessibility" && (
          <div className="permission-hint">
            <p className="permission-title">缺少「辅助功能」权限</p>
            <p className="sample-note">
              Tip 要读取你在其他应用里选中的文字，必须拿到 macOS 的「辅助功能」权限。现在这项权限没有生效，所以这里是空的。
            </p>
            <ol className="permission-steps">
              <li>打开「系统设置 → 隐私与安全性 → 辅助功能」</li>
              <li>勾选 Tip</li>
              <li>
                如果已经勾着还是读不到：选中 Tip 点「−」删掉，再点「+」重新添加
                /Applications/Tip.app
              </li>
              <li>改完退出 Tip 再重新打开</li>
            </ol>
            <button
              type="button"
              className="text-button permission-open"
              onClick={() => void openAccessibilitySettings()}
            >
              打开辅助功能设置
            </button>
          </div>
        )}
      </div>

      <div className="output" aria-live="polite">
        <div className="output-head">
          <h2>译文</h2>
          <button
            type="button"
            className="primary translate-go"
            disabled={!source.trim() || phase === "loading"}
            onClick={() => void onTranslate()}
          >
            {phase === "loading" ? "正在翻译…" : "翻译"}
          </button>
        </div>
        {phase === "done" ? (
          <>
            <p className="translation-text">{translation}</p>
            {backupNote && <p className="sample-note">{backupNote}</p>}
          </>
        ) : phase === "loading" ? (
          translation ? (
            <p className="translation-text">{translation}</p>
          ) : (
            <p className="placeholder">正在翻译…</p>
          )
        ) : phase === "error" || phase === "preview" ? (
          <p className={phase === "preview" ? "sample-note" : "output-error"}>{translationError}</p>
        ) : origin === "empty" || origin === "empty-no-accessibility" ? (
          <>
            <p className="placeholder">没有读到选中的文字</p>
            <p className="sub">
              {origin === "empty-no-accessibility"
                ? "辅助功能权限没有生效，先按左侧提示授权，再选一次文字。"
                : "没有发起翻译"}
            </p>
          </>
        ) : (
          <>
            <p className="placeholder">译文会显示在这里</p>
            <p className="sub">
              {autoOn ? (
                <>
                  划词或截图识别到文字后会自动翻译。没有主引擎时使用本机基础翻译，稳定与否取决于自身网络环境。改完可再点「翻译」，或按{" "}
                  <Keys combo="Ctrl+Enter" />。
                </>
              ) : (
                <>
                  自动翻译已关闭。点「翻译」或按 <Keys combo="Ctrl+Enter" /> 才会请求。没有主引擎时使用本机基础翻译，稳定与否取决于自身网络环境。
                </>
              )}
            </p>
          </>
        )}
      </div>

      <footer className="statusbar">
        <span className="statusbar-keys" title="划词翻译">
          <Keys combo={hotkeyLabel} />
        </span>
        <button type="button" className="text-button" onClick={() => void showWindow("settings")}>
          设置
        </button>
        <span className="version">{versionLabel}</span>
      </footer>
    </section>
  );
}
