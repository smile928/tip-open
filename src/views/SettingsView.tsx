import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { listen } from "@tauri-apps/api/event";
import { cloudFeedbackUnread, errorMessage, isTauri, loadConfig, pendingSettingsPrompt, ping, saveConfig } from "../api";
import { useNotice } from "../notice";
import { defaultConfig, validateConfig, type AppConfig } from "../defaults";
import { InfoIcon, KeyboardIcon, LanguageIcon, ReportIcon, ScanIcon, SlidersIcon, UserIcon, VideoIcon } from "./icons";
import { AccountSettings } from "./settings/AccountSettings";
import { FeedbackSettings } from "./settings/FeedbackSettings";
import { AboutSettings, CaptureSettings, GeneralSettings, HotkeySettings, RecordSettings } from "./settings/panels";
import type { Edit } from "./settings/rows";
import { TranslateSettings } from "./settings/TranslateSettings";
import { usePendingUpdate, VersionDialog, VersionRow } from "./settings/VersionInfo";

const TABS: ReadonlyArray<{ id: TabId; label: string; icon: ReactNode }> = [
  { id: "account", label: "账户", icon: <UserIcon size={16} /> },
  { id: "general", label: "通用", icon: <SlidersIcon size={16} /> },
  { id: "translate", label: "翻译", icon: <LanguageIcon size={16} /> },
  { id: "capture", label: "截图与 OCR", icon: <ScanIcon size={16} /> },
  { id: "record", label: "录屏", icon: <VideoIcon size={16} /> },
  { id: "hotkey", label: "快捷键", icon: <KeyboardIcon size={16} /> },
  { id: "feedback", label: "反馈", icon: <ReportIcon size={16} /> },
  { id: "about", label: "关于", icon: <InfoIcon size={16} /> },
];

type TabId = "account" | "general" | "translate" | "capture" | "record" | "hotkey" | "feedback" | "about";

/** `invalid` holds edits back until the form passes validation again. */
type SaveState =
  | { kind: "idle" }
  | { kind: "pending" }
  | { kind: "saving" }
  | { kind: "saved" }
  | { kind: "invalid"; text: string }
  | { kind: "error"; text: string };

/** Quiet period after the last edit before the config is written. */
const SAVE_DELAY_MS = 500;

/** Tip 云翻译先不开放。已经设成主引擎或备用引擎的，改回不选。 */
function hideTipCloud(config: AppConfig): AppConfig {
  const hidden = new Set(
    config.profiles.filter((profile) => profile.provider === "tip_cloud").map((profile) => profile.id),
  );
  if (!hidden.has(config.primaryProfileId) && !hidden.has(config.backupProfileId)) return config;
  return {
    ...config,
    primaryProfileId: hidden.has(config.primaryProfileId) ? "" : config.primaryProfileId,
    backupProfileId: hidden.has(config.backupProfileId) ? "" : config.backupProfileId,
  };
}

export function SettingsView() {
  const notify = useNotice();
  const [config, setConfig] = useState<AppConfig>(defaultConfig);
  const [loadState, setLoadState] = useState<"loading" | "ready" | "error">("loading");
  const [loadError, setLoadError] = useState("");
  useEffect(() => {
    if (loadError) notify(loadError, "err");
  }, [loadError, notify]);

  const showPrompt = useCallback(
    (prompt: { message: string; plans: boolean }) => {
      const key = `${prompt.plans}:${prompt.message}`;
      if (prompted.current === key) return;
      prompted.current = key;
      window.setTimeout(() => {
        if (prompted.current === key) prompted.current = "";
      }, 1500);
      setTab("account");
      if (prompt.plans) setPlansTicket((ticket) => ticket + 1);
      notify(prompt.message, "info");
    },
    [notify],
  );

  useEffect(() => {
    if (!isTauri()) return;
    let unlisten: (() => void) | undefined;
    void pendingSettingsPrompt().then((prompt) => {
      if (prompt) showPrompt(prompt);
    });
    void listen<{ message: string; plans: boolean }>("tip:settings-prompt", (event) => {
      showPrompt(event.payload);
      void pendingSettingsPrompt();
    }).then((stop) => {
      unlisten = stop;
    });
    return () => unlisten?.();
  }, [showPrompt]);
  const [tab, setTab] = useState<TabId>("account");
  const [feedbackUnread, setFeedbackUnread] = useState(0);
  const clearFeedbackUnread = useCallback(() => setFeedbackUnread(0), []);
  useEffect(() => {
    if (!isTauri() || tab === "feedback") return;
    let cancelled = false;
    void cloudFeedbackUnread()
      .then((count) => {
        if (!cancelled) setFeedbackUnread(count);
      })
      .catch(() => {
        if (!cancelled) setFeedbackUnread(0);
      });
    return () => {
      cancelled = true;
    };
  }, [tab]);
  const [plansTicket, setPlansTicket] = useState(0);
  const [loginTicket, setLoginTicket] = useState(0);
  const goLogin = useCallback(() => {
    setTab("account");
    setLoginTicket((ticket) => ticket + 1);
  }, []);
  const prompted = useRef("");
  const [version, setVersion] = useState("");
  const [offer, setOffer] = usePendingUpdate();
  const [versionOpen, setVersionOpen] = useState(false);
  const closeVersion = useCallback(() => setVersionOpen(false), []);
  const [save, setSave] = useState<SaveState>({ kind: "idle" });
  // Set by edits only, so loading a config never writes it back.
  const dirty = useRef(false);
  // The newest valid config not yet handed to saveConfig.
  const unsaved = useRef<AppConfig | null>(null);
  // Writes run one after another so an older config never lands last.
  const queue = useRef<Promise<void>>(Promise.resolve());

  const load = useCallback(async () => {
    setLoadState("loading");
    try {
      const loaded = await loadConfig();
      const next = hideTipCloud(loaded);
      dirty.current = next !== loaded;
      unsaved.current = dirty.current ? next : null;
      setConfig(next);
      setLoadState("ready");
    } catch (error) {
      setLoadState("error");
      setLoadError(errorMessage(error));
    }
  }, []);

  useEffect(() => {
    let cancelled = false;
    void load();
    void ping()
      .then((result) => {
        if (!cancelled) setVersion(result.version);
      })
      .catch(() => {
        if (!cancelled) setVersion("");
      });
    return () => {
      cancelled = true;
    };
  }, [load]);

  const flush = useCallback(() => {
    const next = unsaved.current;
    if (!next) return;
    unsaved.current = null;
    queue.current = queue.current.then(async () => {
      setSave({ kind: "saving" });
      try {
        await saveConfig(next);
        if (!unsaved.current) setSave({ kind: "saved" });
      } catch (error) {
        setSave({ kind: "error", text: errorMessage(error) });
      }
    });
  }, []);

  useEffect(() => {
    if (!dirty.current) return;
    let problem = "";
    try {
      validateConfig(config);
    } catch (error) {
      problem = errorMessage(error);
    }
    unsaved.current = problem ? null : config;
    setSave({ kind: "pending" });
    // A half-typed hotkey is invalid too, so the complaint waits for the same pause.
    const timer = window.setTimeout(
      () => (problem ? setSave({ kind: "invalid", text: problem }) : flush()),
      SAVE_DELAY_MS,
    );
    return () => window.clearTimeout(timer);
  }, [config, flush]);

  // Closing or leaving the window should not drop the last edit.
  useEffect(() => {
    const onHide = () => {
      if (document.visibilityState === "hidden") flush();
    };
    window.addEventListener("blur", flush);
    window.addEventListener("pagehide", flush);
    document.addEventListener("visibilitychange", onHide);
    return () => {
      window.removeEventListener("blur", flush);
      window.removeEventListener("pagehide", flush);
      document.removeEventListener("visibilitychange", onHide);
    };
  }, [flush]);

  const edit: Edit = useCallback((change) => {
    dirty.current = true;
    setConfig((current) => (typeof change === "function" ? change(current) : { ...current, ...change }));
  }, []);

  const current = TABS.find((item) => item.id === tab) ?? TABS[0];
  const panel = { config, edit };

  return (
    <main className="sheet settings">
      <nav className="settings-nav" aria-label="设置分类">
        <div className="settings-nav-drag" data-tauri-drag-region="deep" />
        {TABS.map((item) => (
          <button
            key={item.id}
            type="button"
            aria-current={tab === item.id ? "page" : undefined}
            onClick={() => setTab(item.id)}
          >
            {item.icon}
            <span>{item.label}</span>
            {item.id === "feedback" && feedbackUnread > 0 && <span className="settings-nav-dot" aria-hidden="true" />}
          </button>
        ))}
        <VersionRow version={version} offer={offer} onOpen={() => setVersionOpen(true)} />
      </nav>

      <section className="settings-pane">
        <header className="settings-pane-head" data-tauri-drag-region="deep">
          <h1>{current.label}</h1>
          {loadState === "ready" && <SaveStatus state={save} />}
        </header>

        {loadState === "loading" ? (
          <p className="status" role="status">
            正在加载设置…
          </p>
        ) : loadState === "error" ? (
          <div className="stack">
            <button type="button" onClick={() => void load()}>
              重试
            </button>
          </div>
        ) : (
          <div className="settings-body" role="region" aria-label={current.label}>
            {tab === "account" && <AccountSettings {...panel} plansTicket={plansTicket} loginTicket={loginTicket} />}
            {tab === "general" && <GeneralSettings {...panel} />}
            {tab === "translate" && <TranslateSettings {...panel} onManageAccount={() => setTab("account")} />}
            {tab === "capture" && <CaptureSettings {...panel} />}
            {tab === "record" && <RecordSettings {...panel} />}
            {tab === "hotkey" && <HotkeySettings {...panel} />}
            {tab === "feedback" && <FeedbackSettings onManageAccount={goLogin} onRead={clearFeedbackUnread} />}
            {tab === "about" && <AboutSettings version={version} />}
          </div>
        )}
      </section>
      {versionOpen && <VersionDialog version={version} offer={offer} onOffer={setOffer} onClose={closeVersion} />}
    </main>
  );
}

function SaveStatus({ state }: { state: SaveState }) {
  const notify = useNotice();
  const last = useRef("");
  useEffect(() => {
    if (state.kind === "idle" || state.kind === "pending" || state.kind === "saving") return;
    const text =
      state.kind === "saved"
        ? "已自动保存"
        : state.kind === "invalid"
          ? `${state.text}，改好后自动保存`
          : `没有保存：${state.text}`;
    if (text === last.current) return;
    last.current = text;
    notify(text, state.kind === "saved" ? "ok" : "err");
  }, [state, notify]);
  return null;
}
