import { Channel, invoke } from "@tauri-apps/api/core";
import { emitTo, listen, type UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  defaultConfig,
  normalizeConfig,
  validateConfig,
  type AppConfig,
  type CloudAccount,
  type CloudPlans,
  type CloudUsage,
  type EngineProfile,
  type Ping,
  type TranslateResult,
  type TranslateShow,
  type WindowKind,
} from "./defaults";
import { emptyStore, type TodoStore } from "./todo";

const PREVIEW_KEY = "tip.preview.config";

export function isTauri(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

export function errorMessage(error: unknown): string {
  if (typeof error === "string" && error.trim()) return error;
  if (error instanceof Error && error.message.trim()) return error.message;
  return "出了点问题";
}

export async function ping(): Promise<Ping> {
  if (!isTauri()) return { ok: true, version: "preview" };
  return invoke<Ping>("ping");
}

export async function loadConfig(): Promise<AppConfig> {
  if (!isTauri()) return readPreviewConfig();
  return invoke<AppConfig>("load_config");
}

export async function saveConfig(config: AppConfig): Promise<void> {
  if (!isTauri()) {
    validatePreview(config);
    localStorage.setItem(PREVIEW_KEY, JSON.stringify(config));
    window.dispatchEvent(new CustomEvent<AppConfig>("tip:config-changed", { detail: config }));
    return;
  }
  await invoke("save_config", { config });
}

function validatePreview(config: AppConfig): void {
  validateConfig(config);
}

/** Matches `StreamEvent` in `src-tauri/src/translate/mod.rs`. */
type StreamEvent = { kind: "start" } | { kind: "delta"; text: string };

/**
 * `onPartial` receives the text so far while a streaming engine (Tip 云翻译)
 * writes. It restarts from "" when the backup engine takes over. The promise
 * still resolves with the whole translation.
 */
export async function translateText(
  text: string,
  onPartial?: (soFar: string) => void,
): Promise<TranslateResult> {
  if (!isTauri()) {
    throw new Error("浏览器预览不会请求翻译引擎。");
  }
  let soFar = "";
  const onEvent = new Channel<StreamEvent>();
  onEvent.onmessage = (event) => {
    soFar = event.kind === "start" ? "" : soFar + event.text;
    onPartial?.(soFar);
  };
  return invoke<TranslateResult>("translate_text", { text, onEvent });
}

export async function testProfile(
  profile: EngineProfile,
  sourceLanguage: string,
  targetLanguage: string,
): Promise<string> {
  if (!isTauri()) {
    throw new Error("浏览器预览不会请求翻译引擎。");
  }
  const result = await invoke<{ text: string }>("test_profile", {
    profile,
    sourceLanguage,
    targetLanguage,
  });
  return result.text;
}

export async function cloudAccount(): Promise<CloudAccount> {
  if (!isTauri()) return { serverUrl: "", email: "", signedIn: false };
  return invoke<CloudAccount>("cloud_account");
}

export async function cloudSignIn(
  email: string,
  password: string,
  register: boolean,
): Promise<CloudAccount> {
  if (!isTauri()) {
    throw new Error("浏览器预览不会连接 Tip 服务器。");
  }
  return invoke<CloudAccount>("cloud_sign_in", { email, password, register });
}

export type SmsChallenge = {
  captchaId: string;
  imageBase64: string;
  retryAfter: number;
};

export async function cloudSmsCaptcha(phone: string): Promise<SmsChallenge> {
  if (!isTauri()) {
    throw new Error("浏览器预览不会连接 Tip 服务器。");
  }
  return invoke<SmsChallenge>("cloud_sms_captcha", { phone });
}

export async function cloudSmsSend(phone: string, captchaId: string, captchaCode: string): Promise<number> {
  if (!isTauri()) {
    throw new Error("浏览器预览不会连接 Tip 服务器。");
  }
  return invoke<number>("cloud_sms_send", { phone, captchaId, captchaCode });
}

export async function cloudLoginCaptcha(): Promise<SmsChallenge> {
  if (!isTauri()) throw new Error(PREVIEW_OFFLINE);
  return invoke<SmsChallenge>("cloud_login_captcha");
}

export async function cloudPasswordLogin(phone: string, password: string): Promise<CloudAccount> {
  if (!isTauri()) throw new Error(PREVIEW_OFFLINE);
  return invoke<CloudAccount>("cloud_password_login", { phone, password });
}

export async function cloudPhoneRegister(phone: string, code: string, password: string): Promise<void> {
  if (!isTauri()) throw new Error(PREVIEW_OFFLINE);
  await invoke("cloud_phone_register", { phone, code, password });
}

export async function cloudPasswordReset(phone: string, code: string, password: string): Promise<void> {
  if (!isTauri()) throw new Error(PREVIEW_OFFLINE);
  await invoke("cloud_password_reset", { phone, code, password });
}

export async function cloudUpdateProfile(nickname: string): Promise<CloudUsage> {
  if (!isTauri()) throw new Error(PREVIEW_OFFLINE);
  return invoke<CloudUsage>("cloud_update_profile", { nickname });
}

export async function cloudUpdateAvatar(image: string): Promise<CloudUsage> {
  if (!isTauri()) throw new Error(PREVIEW_OFFLINE);
  return invoke<CloudUsage>("cloud_update_avatar", { image });
}

export async function cloudAvatar(): Promise<string> {
  if (!isTauri()) return "";
  return invoke<string>("cloud_avatar");
}

export async function cloudSmsLogin(phone: string, code: string): Promise<CloudAccount> {
  if (!isTauri()) {
    throw new Error("浏览器预览不会连接 Tip 服务器。");
  }
  return invoke<CloudAccount>("cloud_sms_login", { phone, code });
}

export async function cloudSignOut(): Promise<CloudAccount> {
  if (!isTauri()) return { serverUrl: "", email: "", signedIn: false };
  return invoke<CloudAccount>("cloud_sign_out");
}

export async function cloudUsage(): Promise<CloudUsage> {
  if (!isTauri()) {
    throw new Error("浏览器预览不会连接 Tip 服务器。");
  }
  return invoke<CloudUsage>("cloud_usage");
}

const PREVIEW_OFFLINE = "浏览器预览不会连接 Tip 服务器。";

export const SERVER_DOWN = "Tip 服务器暂时连不上，稍后再试";

/** Matches the connection and 5xx messages from `src-tauri/src/translate/cloud.rs`. */
export function isServerDown(message: string): boolean {
  return /连不上 Tip 服务器|连接 Tip 服务器超时|Tip 服务器出错|Tip 服务器的回复/.test(message);
}

/** Like `errorMessage`, but an unreachable or failing server reads as maintenance. */
export function cloudErrorMessage(error: unknown): string {
  const message = errorMessage(error);
  return isServerDown(message) ? SERVER_DOWN : message;
}

export async function cloudPlans(): Promise<CloudPlans> {
  if (!isTauri()) throw new Error(PREVIEW_OFFLINE);
  return invoke<CloudPlans>("cloud_plans");
}

export async function cloudRedeem(code: string): Promise<CloudUsage> {
  if (!isTauri()) throw new Error(PREVIEW_OFFLINE);
  return invoke<CloudUsage>("cloud_redeem", { code });
}

export async function cloudChangePassword(code: string, newPassword: string): Promise<void> {
  if (!isTauri()) throw new Error(PREVIEW_OFFLINE);
  await invoke("cloud_change_password", { code, newPassword });
}

export async function cloudDeleteAccount(password: string): Promise<CloudAccount> {
  if (!isTauri()) throw new Error(PREVIEW_OFFLINE);
  return invoke<CloudAccount>("cloud_delete_account", { password });
}

export type FeedbackMessage = {
  id: string;
  role: "user" | "admin";
  body: string;
  createdAt: string;
  unseen: boolean;
};

export type FeedbackItem = {
  id: string;
  kind: "bug" | "request";
  status: "open" | "replied" | "closed";
  createdAt: string;
  updatedAt: string;
  messages: FeedbackMessage[];
};

export type FeedbackList = {
  unread: number;
  records: FeedbackItem[];
};

export async function cloudFeedbackUnread(): Promise<number> {
  if (!isTauri()) return 0;
  return invoke<number>("cloud_feedback_unread");
}

export async function cloudFeedbackList(): Promise<FeedbackList> {
  if (!isTauri()) throw new Error(PREVIEW_OFFLINE);
  return invoke<FeedbackList>("cloud_feedback_list");
}

export async function cloudFeedbackSeen(): Promise<void> {
  if (!isTauri()) return;
  await invoke("cloud_feedback_seen");
}

export async function cloudFeedbackSubmit(kind: "bug" | "request", content: string): Promise<FeedbackItem> {
  if (!isTauri()) throw new Error(PREVIEW_OFFLINE);
  return invoke<FeedbackItem>("cloud_feedback_submit", { kind, content });
}

export async function cloudFeedbackFollow(id: string, content: string): Promise<FeedbackItem> {
  if (!isTauri()) throw new Error(PREVIEW_OFFLINE);
  return invoke<FeedbackItem>("cloud_feedback_follow", { id, content });
}

export type SyncDevice = {
  deviceId: string;
  name: string;
  platform: string;
  thisDevice: boolean;
  lastSeenAt: string;
};

export type SyncStatus = {
  signedIn: boolean;
  pro: boolean;
  ready: boolean;
  needsKey: boolean;
  keyExported: boolean;
  generation: number;
  thisDeviceId: string;
  devices: SyncDevice[];
};

export async function syncStatus(): Promise<SyncStatus> {
  if (!isTauri()) throw new Error(PREVIEW_OFFLINE);
  return invoke<SyncStatus>("sync_status");
}

export async function syncExportKey(): Promise<string> {
  if (!isTauri()) throw new Error(PREVIEW_OFFLINE);
  return invoke<string>("sync_export_key");
}

export async function syncImportKey(text: string): Promise<SyncStatus> {
  if (!isTauri()) throw new Error(PREVIEW_OFFLINE);
  return invoke<SyncStatus>("sync_import_key", { text });
}

export async function syncRemoveDevice(deviceId: string): Promise<SyncStatus> {
  if (!isTauri()) throw new Error(PREVIEW_OFFLINE);
  return invoke<SyncStatus>("sync_remove_device", { deviceId });
}

export async function onNoteReload(handler: (id: string) => void): Promise<UnlistenFn> {
  if (!isTauri()) return () => {};
  return listen<string>("tip:note-reload", (event) => handler(event.payload));
}

export async function onTodosReload(handler: () => void): Promise<UnlistenFn> {
  if (!isTauri()) return () => {};
  return listen("tip:todos-reload", () => handler());
}

export async function showWindow(label: WindowKind): Promise<void> {
  if (!isTauri()) {
    const url = new URL(window.location.href);
    url.searchParams.set("window", label);
    window.history.pushState({}, "", url);
    window.dispatchEvent(new PopStateEvent("popstate"));
    return;
  }
  await invoke("show_window", { label });
}

export async function hideCurrentWindow(): Promise<void> {
  if (!isTauri()) {
    await showWindow("main");
    return;
  }
  await getCurrentWindow().hide();
}

/** Calls `handler` when this window loses focus, e.g. a click on another app. */
export async function onWindowBlur(handler: () => void): Promise<UnlistenFn> {
  if (!isTauri()) return () => {};
  return getCurrentWindow().onFocusChanged(({ payload: focused }) => {
    if (!focused) handler();
  });
}

export type ShotAction = "translate" | "copy" | "inplace";

export async function beginScreenshot(mode: ShotAction): Promise<void> {
  if (!isTauri()) {
    await showWindow("overlay");
    return;
  }
  await invoke("begin_screenshot", { mode });
}

export async function editorKeyDebug(input: {
  key: string;
  code: string;
  ctrl: boolean;
  shift: boolean;
  alt: boolean;
  repeat: boolean;
}): Promise<void> {
  if (!isTauri()) return;
  await invoke("editor_key_debug", input);
}

export async function cancelScreenshot(): Promise<void> {
  if (!isTauri()) {
    await showWindow("main");
    return;
  }
  await invoke("cancel_screenshot");
}

/// Ctrl/⌘+C while aiming: the colour under the crosshair to the clipboard,
/// then the capture closes with a toast.
export async function shotCopyColor(hex: string): Promise<void> {
  if (!isTauri()) {
    await navigator.clipboard.writeText(hex);
    return;
  }
  await invoke("shot_copy_color", { hex });
}

export type OverlayArm = {
  nonce: number;
  index: number;
  width: number;
  height: number;
  scale: number;
  originX: number;
  originY: number;
  mode: string;
  /** 截图 only: windows to highlight, front to back, `[x, y, w, h]` in bitmap pixels. */
  windows?: number[][];
};

export async function overlayArm(index: number): Promise<OverlayArm | null> {
  if (!isTauri()) return null;
  return invoke<OverlayArm | null>("overlay_arm", { index });
}

export async function overlayBmp(index: number, nonce: number): Promise<ArrayBuffer> {
  const bytes = await invoke<ArrayBuffer | Uint8Array | number[]>("overlay_bmp", { index, nonce });
  if (bytes instanceof ArrayBuffer) return bytes;
  if (ArrayBuffer.isView(bytes)) {
    return bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength) as ArrayBuffer;
  }
  return new Uint8Array(bytes).buffer;
}

export async function overlayReady(index: number, nonce: number): Promise<void> {
  await invoke("overlay_ready", { index, nonce });
}

/// One line in the capture log, for timings measured in the page.
export async function overlayNote(index: number, message: string): Promise<void> {
  if (!isTauri()) return;
  await invoke("overlay_note", { index, message });
}

export async function onOverlayArm(handler: (arm: OverlayArm) => void): Promise<UnlistenFn> {
  if (!isTauri()) return () => {};
  return listen<OverlayArm>("tip:overlay-arm", (event) => {
    handler(event.payload);
  });
}

/// Physical pixels of the edited monitor, as `annotate::PxRect`.
export type EditRect = { x: number; y: number; w: number; h: number };

/// `annotate::Shape`. Colours are `0xRRGGBB`; widths and sizes are pixels.
export type EditShape =
  | { kind: "rect" | "ellipse"; x: number; y: number; w: number; h: number; color: number; width: number }
  | { kind: "arrow" | "line"; x0: number; y0: number; x1: number; y1: number; color: number; width: number }
  | { kind: "pen" | "marker"; pts: [number, number][]; color: number; width: number }
  | { kind: "mosaic"; x: number; y: number; w: number; h: number; block: number }
  | { kind: "text"; x: number; y: number; text: string; color: number; size: number }
  | { kind: "badge"; x: number; y: number; n: number; color: number; radius: number };

export type EditButton = {
  id: string;
  rect: EditRect;
  glyph: number | null;
  iconPx: number;
  tint: number;
  plate: [number, number, number] | null;
  swatch: number | null;
  active: boolean;
};

export type EditView = {
  nonce: number;
  scale: number;
  /// Last custom colour, `0xRRGGBB`; seeds the colour panel.
  custom: number;
  rect: EditRect;
  shapes: EditShape[];
  draft: EditShape | null;
  selected: EditRect | null;
  /** Tail and head of the selected arrow or line, drawn in place of `selected`. */
  ends: [[number, number], [number, number]] | null;
  bar: EditRect;
  sub: EditRect | null;
  sizeWell: EditRect | null;
  dividers: EditRect[];
  buttons: EditButton[];
  tip: { x: number; y: number; text: string } | null;
  /// The selection is being moved or resized: the toolbar is not drawn.
  reshaping: boolean;
  cursor: string;
};

export type EditAction = "copy" | "save" | "pin" | "long" | "ocr" | "translate" | "note" | "cancel";

export type EditOp =
  | { kind: "text"; x: number; y: number; size: number; color: number }
  | { kind: "pick"; rgb: number }
  | { kind: "act"; action: EditAction };

export type EditReply = { view: EditView; op: EditOp | null };

export async function editBegin(input: {
  index: number;
  nonce: number;
  x: number;
  y: number;
  width: number;
  height: number;
  viewWidth: number;
  viewHeight: number;
}): Promise<EditView> {
  return invoke<EditView>("edit_begin", input);
}

export async function editPointer(kind: "down" | "move" | "up" | "right", x: number, y: number): Promise<EditReply> {
  return invoke<EditReply>("edit_pointer", { kind, x, y });
}

export async function editKey(code: string, ctrl: boolean, shift: boolean): Promise<EditReply> {
  return invoke<EditReply>("edit_key", { code, ctrl, shift });
}

export async function editText(text: string | null): Promise<EditView> {
  return invoke<EditView>("edit_text", { text });
}

export async function editColor(rgb: number): Promise<EditView> {
  return invoke<EditView>("edit_color", { rgb });
}

export async function editGlyphs(): Promise<string[]> {
  return invoke<string[]>("edit_glyphs");
}

export async function editFocus(): Promise<void> {
  await invoke("edit_focus");
}

export async function editChooseSave(): Promise<boolean> {
  return invoke<boolean>("edit_choose_save");
}

/// `layer` is the selection's annotation layer, straight RGBA.
export async function editExport(action: EditAction, nonce: number, layer: Uint8Array | null): Promise<void> {
  await invoke("edit_export", layer ?? new Uint8Array(0), {
    headers: { "x-tip-action": action, "x-tip-nonce": String(nonce) },
  });
}

export async function onOverlayEditing(
  handler: (notice: { nonce: number; index: number }) => void,
): Promise<UnlistenFn> {
  if (!isTauri()) return () => {};
  return listen<{ nonce: number; index: number }>("tip:overlay-editing", (event) => handler(event.payload));
}

/// Another monitor's overlay asks the editor to close, so the editor blanks
/// its own page before the windows hide.
export async function requestEditCancel(index: number): Promise<void> {
  if (!isTauri()) return;
  await emitTo(`overlay-${index}`, "tip:edit-cancel");
}

export async function onEditCancel(handler: () => void): Promise<UnlistenFn> {
  if (!isTauri()) return () => {};
  return getCurrentWindow().listen("tip:edit-cancel", () => handler());
}

/// A 截图 OCR result for the 识别结果 window.
export type OcrShow = { nonce: number; text: string };

export async function ocrPending(): Promise<OcrShow | null> {
  if (!isTauri()) return null;
  return invoke<OcrShow | null>("ocr_pending");
}

export async function onOcrShow(handler: (show: OcrShow) => void): Promise<UnlistenFn> {
  if (!isTauri()) return () => {};
  return listen<OcrShow>("tip:ocr-show", (event) => handler(event.payload));
}

/// 窗口置顶 for the 识别结果 window.
export async function ocrPin(pinned: boolean): Promise<void> {
  if (!isTauri()) return;
  await invoke("ocr_pin", { pinned });
}

/// 重新识别当前区域: OCR the last region again; the result arrives as a new show.
export async function ocrReread(): Promise<void> {
  if (!isTauri()) return;
  await invoke("ocr_reread");
}

export async function ocrCopy(text: string): Promise<void> {
  if (!isTauri()) {
    await navigator.clipboard.writeText(text);
    return;
  }
  await invoke("ocr_copy", { text });
}

/// Widen the 识别结果 window for the 翻译 pane on its right, or narrow it back.
export async function ocrSide(open: boolean): Promise<void> {
  if (!isTauri()) return;
  await invoke("ocr_side", { open });
}

export async function completeScreenshot(selection: {
  index: number;
  x: number;
  y: number;
  width: number;
  height: number;
  viewWidth: number;
  viewHeight: number;
  action: ShotAction | "annotate" | "record";
}): Promise<void> {
  if (!isTauri()) return;
  await invoke("complete_screenshot", selection);
}

export type InplaceBlock = {
  x: number;
  y: number;
  width: number;
  height: number;
  source: string;
  translation: string;
  bg: [number, number, number];
  fg: [number, number, number];
};

export type InplaceOpen = { nonce: number; width: number; height: number };
export type InplaceReady = { nonce: number; blocks: InplaceBlock[] };

export async function inplaceState(): Promise<InplaceReady | null> {
  if (!isTauri()) return null;
  return invoke<InplaceReady | null>("inplace_state");
}

/** The in-place window drew this capture and can be made visible. */
export async function inplacePainted(nonce: number): Promise<void> {
  if (!isTauri()) return;
  await invoke("inplace_painted", { nonce });
}

export async function inplaceBmp(nonce: number): Promise<ArrayBuffer> {
  const bytes = await invoke<ArrayBuffer | Uint8Array | number[]>("inplace_bmp", { nonce });
  if (bytes instanceof ArrayBuffer) return bytes;
  if (ArrayBuffer.isView(bytes)) {
    return bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength) as ArrayBuffer;
  }
  return new Uint8Array(bytes).buffer;
}

export async function copyInplace(): Promise<void> {
  await invoke("inplace_copy");
}

export async function dismissInplace(): Promise<void> {
  if (!isTauri()) {
    await showWindow("main");
    return;
  }
  await invoke("dismiss_inplace");
}

export async function onInplaceOpen(handler: (payload: InplaceOpen) => void): Promise<UnlistenFn> {
  if (!isTauri()) return () => {};
  return listen<InplaceOpen>("tip:inplace-open", (event) => handler(event.payload));
}

export async function onInplaceReady(handler: (payload: InplaceReady) => void): Promise<UnlistenFn> {
  if (!isTauri()) return () => {};
  return listen<InplaceReady>("tip:inplace-ready", (event) => handler(event.payload));
}

export type UpdateOffer = {
  version: string;
  notes: string;
  name: string;
};

export type UpdateCheck = {
  state: "offline" | "none" | "current" | "available" | string;
  message: string;
};

export async function checkUpdate(): Promise<UpdateCheck> {
  if (!isTauri()) return { state: "none", message: "预览里不检查更新" };
  return invoke<UpdateCheck>("check_update");
}

export async function pendingUpdate(): Promise<UpdateOffer | null> {
  if (!isTauri()) {
    // `?update` previews the waiting-update state in the browser.
    if (!new URLSearchParams(location.search).has("update")) return null;
    return {
      version: "0.9.0",
      name: "Tip_0.9.0_x64-setup.exe",
      notes: [
        "## 更新内容",
        "",
        "### 新增",
        "- 截图标注：选中箭头后可**拖动两端**，想指哪指哪",
        "- 荧光笔从边缘拖动可调粗细，见 `设置 → 截图与 OCR`",
        "",
        "### 修复",
        "- 从菜单点截图，偶尔会把菜单一起截进去 https://github.com/smile928/tip/pull/42",
        "",
        "## 下载",
        "",
        "- **Windows**：`Tip_*_x64-setup.exe`，双击安装。",
      ].join("\n"),
    };
  }
  return invoke<UpdateOffer | null>("pending_update");
}

/** Fires when an update appears, changes, or goes away (`null`). */
export async function onUpdate(handler: (offer: UpdateOffer | null) => void): Promise<UnlistenFn> {
  if (!isTauri()) return () => {};
  return listen<UpdateOffer | null>("tip:update", (event) => {
    handler(event.payload);
  });
}

export async function openReleaseLink(url: string): Promise<void> {
  if (!isTauri()) {
    window.open(url, "_blank", "noopener");
    return;
  }
  await invoke("update_open_link", { url });
}

export type UpdateDownload = {
  state: "idle" | "downloading" | "ready" | "failed";
  version: string;
  received: number;
  /** 0 while the size is unknown. */
  total: number;
  message: string;
};

// `?update=downloading` or `?update=ready` previews those states in the browser;
// 更新 there plays a fake download.
const previewDownload = (() => {
  const listeners = new Set<(state: UpdateDownload) => void>();
  const total = 18_400_000;
  const mode = typeof location === "undefined" ? null : new URLSearchParams(location.search).get("update");
  let state: UpdateDownload = {
    state: mode === "ready" ? "ready" : mode === "downloading" ? "downloading" : "idle",
    version: "0.9.0",
    received: mode === "ready" ? total : mode === "downloading" ? Math.round(total * 0.46) : 0,
    total: mode === "idle" || !mode ? 0 : total,
    message: "",
  };
  const set = (next: UpdateDownload) => {
    state = next;
    listeners.forEach((listener) => listener(state));
  };
  return {
    get: () => state,
    listen(listener: (state: UpdateDownload) => void) {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    start() {
      if (state.state === "downloading" || state.state === "ready") return state;
      set({ ...state, state: "downloading", received: 0, total, message: "" });
      const timer = window.setInterval(() => {
        const received = Math.min(total, state.received + total / 30);
        set({ ...state, received, state: received >= total ? "ready" : "downloading" });
        if (received >= total) window.clearInterval(timer);
      }, 100);
      return state;
    },
  };
})();

/** Starts downloading the new installer in Tip; progress arrives through `onUpdateDownload`. */
export async function updateDownload(): Promise<UpdateDownload> {
  if (!isTauri()) return previewDownload.start();
  return invoke<UpdateDownload>("update_download");
}

export async function updateDownloadState(): Promise<UpdateDownload> {
  if (!isTauri()) return previewDownload.get();
  return invoke<UpdateDownload>("update_download_state");
}

export async function onUpdateDownload(handler: (state: UpdateDownload) => void): Promise<UnlistenFn> {
  if (!isTauri()) return previewDownload.listen(handler);
  return listen<UpdateDownload>("tip:update-download", (event) => handler(event.payload));
}

/** Runs the downloaded installer; Tip quits and the installer starts it again. */
export async function updateInstall(): Promise<void> {
  if (!isTauri()) return;
  await invoke("update_install");
}

export async function pendingSettingsPrompt(): Promise<{ message: string; plans: boolean } | null> {
  if (!isTauri()) return null;
  return invoke<{ message: string; plans: boolean } | null>("pending_settings_prompt");
}

export async function pendingToast(): Promise<string | null> {
  if (!isTauri()) return null;
  return invoke<string | null>("pending_toast");
}

export async function onToast(handler: (message: string) => void): Promise<UnlistenFn> {
  if (!isTauri()) return () => {};
  return listen<{ message: string }>("tip:toast", (event) => {
    handler(event.payload.message);
  });
}

export async function pendingTranslate(): Promise<TranslateShow | null> {
  if (!isTauri()) return null;
  return invoke<TranslateShow | null>("pending_translate");
}

/** Open macOS Accessibility settings with Tip listed. */
export async function openAccessibilitySettings(): Promise<void> {
  if (!isTauri()) return;
  await invoke("open_accessibility_settings");
}

export async function onTranslateShow(
  handler: (payload: TranslateShow) => void,
): Promise<UnlistenFn> {
  if (!isTauri()) return () => {};
  return listen<TranslateShow>("tip:translate-show", (event) => {
    handler(event.payload);
  });
}

export async function onConfigChanged(
  handler: (config: AppConfig) => void,
): Promise<UnlistenFn> {
  if (!isTauri()) {
    const listener = (event: Event) => {
      const custom = event as CustomEvent<AppConfig>;
      if (custom.detail) handler(custom.detail);
    };
    window.addEventListener("tip:config-changed", listener);
    return () => window.removeEventListener("tip:config-changed", listener);
  }
  return listen<AppConfig>("tip:config-changed", (event) => {
    handler(event.payload);
  });
}

export type TrayMenuEntry = {
  id: string;
  label: string;
  hotkey: string;
  separator: boolean;
  /** A NEW mark after the label: 设置 while a newer version is waiting. */
  badge?: boolean;
};

export type TrayMenuSnapshot = {
  generation: number;
  entries: TrayMenuEntry[];
};

export async function trayMenuReady(): Promise<void> {
  if (!isTauri()) return;
  await invoke("tray_menu_ready");
}

export async function trayMenuSnapshot(): Promise<TrayMenuSnapshot> {
  if (!isTauri()) return { generation: 0, entries: [] };
  return invoke<TrayMenuSnapshot>("tray_menu_snapshot");
}

export async function trayMenuChoose(id: string): Promise<void> {
  if (!isTauri()) return;
  await invoke("tray_menu_choose", { id });
}

export async function trayMenuDismiss(): Promise<void> {
  if (!isTauri()) return;
  await invoke("tray_menu_dismiss");
}

export type RadialEntry = {
  id: string;
  label: string;
  hotkey: string;
};

export type RadialSnapshot = {
  generation: number;
  cx: number;
  cy: number;
  entries: RadialEntry[];
};

export async function radialReady(): Promise<void> {
  if (!isTauri()) return;
  await invoke("radial_ready");
}

export async function radialSnapshot(): Promise<RadialSnapshot | null> {
  if (!isTauri()) return null;
  return invoke<RadialSnapshot | null>("radial_snapshot");
}

export async function radialChoose(id: string): Promise<void> {
  if (!isTauri()) return;
  await invoke("radial_choose", { id });
}

export async function radialDismiss(): Promise<void> {
  if (!isTauri()) return;
  await invoke("radial_dismiss");
}

export function currentWindowLabel(): string | null {
  if (!isTauri()) return null;
  return getCurrentWindow().label;
}

function readPreviewConfig(): AppConfig {
  const raw = localStorage.getItem(PREVIEW_KEY);
  if (!raw) return defaultConfig;
  try {
    const parsed = JSON.parse(raw) as Partial<AppConfig>;
    return normalizeConfig({ ...defaultConfig, ...parsed });
  } catch {
    return defaultConfig;
  }
}

export type Note = {
  id: string;
  text: string;
  color: string;
  pinned: boolean;
  x: number;
  y: number;
  width: number;
  height: number;
  /// File name of the picture; empty for a text note.
  image: string;
};

export async function noteGet(label: string): Promise<Note | null> {
  if (!isTauri()) {
    return { id: "preview", text: "便签预览\n双击编辑", color: "yellow", pinned: true, x: 0, y: 0, width: 0, height: 0, image: "" };
  }
  return invoke<Note | null>("note_get", { label });
}

/// The picture of a 便利贴 as PNG bytes.
export async function notePicture(id: string): Promise<Uint8Array<ArrayBuffer>> {
  return rawBytes("note_picture", { id });
}

/// Opens the picture full size in the screenshot editor.
export async function noteViewPicture(id: string): Promise<void> {
  if (!isTauri()) return;
  await invoke("note_view_picture", { id });
}

/// The picture of note `id` was edited and saved.
export async function onNotePicture(handler: (id: string) => void): Promise<UnlistenFn> {
  if (!isTauri()) return () => {};
  return listen<string>("tip:note-picture", (event) => handler(event.payload));
}

export async function noteUpdate(id: string, patch: { text?: string; color?: string }): Promise<void> {
  if (!isTauri()) return;
  await invoke("note_update", { id, text: patch.text ?? null, color: patch.color ?? null });
}

export async function noteSetPinned(id: string, pinned: boolean): Promise<void> {
  if (!isTauri()) return;
  await invoke("note_set_pinned", { id, pinned });
}

export async function noteCreate(): Promise<void> {
  if (!isTauri()) return;
  await invoke("note_create");
}

export async function noteDelete(id: string): Promise<void> {
  if (!isTauri()) return;
  await invoke("note_delete", { id });
}

export async function boardToggle(): Promise<void> {
  if (!isTauri()) return;
  await invoke("board_toggle");
}

export async function boardClose(): Promise<void> {
  if (!isTauri()) return;
  await invoke("board_close");
}

export async function boardPassthrough(enabled: boolean): Promise<void> {
  if (!isTauri()) return;
  await invoke("board_passthrough", { enabled });
}

export type RecorderState = {
  recording: boolean;
  elapsedMs: number;
  paused: boolean;
  system: boolean;
  mic: boolean;
  /** Seconds left before recording starts; 0 while recording. */
  countdown: number;
};

export async function recorderState(): Promise<RecorderState> {
  if (!isTauri()) return { recording: true, elapsedMs: 12_000, paused: false, system: true, mic: false, countdown: 0 };
  return invoke<RecorderState>("recorder_state");
}

export async function recorderPause(paused: boolean): Promise<void> {
  if (!isTauri()) return;
  await invoke("recorder_pause", { paused });
}

export async function recorderAudio(audio: { system?: boolean; mic?: boolean }): Promise<void> {
  if (!isTauri()) return;
  await invoke("recorder_audio", { system: audio.system ?? null, mic: audio.mic ?? null });
}

export async function recorderStop(keep: boolean): Promise<void> {
  if (!isTauri()) return;
  await invoke("recorder_stop", { keep });
}

/// A raw `tauri::ipc::Response` body, however the bridge delivered it.
async function rawBytes(command: string, args?: Record<string, unknown>): Promise<Uint8Array<ArrayBuffer>> {
  const bytes = await invoke<ArrayBuffer | Uint8Array | number[]>(command, args);
  if (bytes instanceof ArrayBuffer) return new Uint8Array(bytes);
  if (ArrayBuffer.isView(bytes)) return new Uint8Array(bytes.buffer as ArrayBuffer, bytes.byteOffset, bytes.byteLength);
  return new Uint8Array(bytes);
}

/// `transparency` is 0..=100; 100 leaves only the bar and the close button.
export type PinInfo = { width: number; height: number; border: number; color: number; transparency: number };

/// 置顶 (macOS). Each call acts on the calling pin window.
export async function pinInfo(): Promise<PinInfo> {
  return invoke<PinInfo>("pin_info");
}

/// Straight RGBA, `width × height`.
export async function pinBitmap(): Promise<Uint8Array<ArrayBuffer>> {
  return rawBytes("pin_bitmap");
}

/// Multiplies the zoom; resolves to the new zoom in percent.
export async function pinZoom(factor: number): Promise<number> {
  return invoke<number>("pin_zoom", { factor });
}

export async function pinTransparency(value: number): Promise<number> {
  return invoke<number>("pin_transparency", { value });
}

export async function pinCopy(): Promise<void> {
  await invoke("pin_copy");
}

/// `false` when the save panel was cancelled.
export async function pinSave(): Promise<boolean> {
  return invoke<boolean>("pin_save");
}

export async function pinClose(): Promise<void> {
  await invoke("pin_close");
}

export async function pinMenu(): Promise<void> {
  await invoke("pin_menu");
}

export async function onPinEvents(handlers: {
  style: (info: PinInfo) => void;
  hint: (text: string) => void;
}): Promise<UnlistenFn> {
  if (!isTauri()) return () => {};
  const window = getCurrentWindow();
  const stops = await Promise.all([
    window.listen<PinInfo>("tip:pin-style", (event) => handlers.style(event.payload)),
    window.listen<{ text: string }>("tip:pin-hint", (event) => handlers.hint(event.payload.text)),
  ]);
  return () => stops.forEach((stop) => stop());
}

export type LongState = {
  active: boolean;
  width: number;
  rows: number;
  status: "ready" | "lost" | "full" | "scrolling";
  version: number;
};

/// 长截图 (macOS).
export async function longState(): Promise<LongState> {
  return invoke<LongState>("long_state");
}

/// The newest rows scaled into `width × height` device pixels, as RGBA.
export async function longPreview(width: number, height: number): Promise<ImageData | null> {
  const bytes = await rawBytes("long_preview", { width, height });
  if (bytes.length < 8) return null;
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const w = view.getUint32(0, true);
  const h = view.getUint32(4, true);
  if (!w || !h || bytes.length < 8 + w * h * 4) return null;
  return new ImageData(new Uint8ClampedArray(bytes.buffer, bytes.byteOffset + 8, w * h * 4), w, h);
}

export async function longFinish(action: "copy" | "save" | "pin" | "cancel"): Promise<void> {
  await invoke("long_finish", { action });
}

const PREVIEW_TODOS = "tip.preview.todos";

export async function todoLoad(): Promise<TodoStore> {
  if (!isTauri()) {
    try {
      const raw = localStorage.getItem(PREVIEW_TODOS);
      if (raw) {
        const parsed = JSON.parse(raw) as Partial<TodoStore>;
        const blank = emptyStore();
        return { items: parsed.items ?? [], projects: parsed.projects ?? [], prefs: { ...blank.prefs, ...parsed.prefs } };
      }
    } catch {
      // Fall through to an empty list.
    }
    return emptyStore();
  }
  return invoke<TodoStore>("todo_load");
}

export async function todoSave(store: TodoStore): Promise<void> {
  if (!isTauri()) {
    try {
      localStorage.setItem(PREVIEW_TODOS, JSON.stringify(store));
    } catch {
      // Preview storage is best effort.
    }
    return;
  }
  await invoke("todo_save", { store });
}

/** The panel finished sliding out. */
export async function todoHide(): Promise<void> {
  if (!isTauri()) return;
  await invoke("todo_hide");
}

/** macOS window shadow: on once the panel sits still, off before it moves. */
export async function todoShadow(on: boolean): Promise<void> {
  if (!isTauri()) return;
  await invoke("todo_shadow", { on });
}

/** The page has painted its first frame after a show; macOS only. */
export async function todoReveal(): Promise<void> {
  if (!isTauri()) return;
  await invoke("todo_reveal");
}

/** Width in logical pixels; the right edge stays put. */
export async function todoResize(width: number): Promise<void> {
  if (!isTauri()) return;
  await invoke("todo_resize", { width });
}

export async function copyText(text: string): Promise<void> {
  if (!isTauri()) {
    await navigator.clipboard.writeText(text);
    return;
  }
  await invoke("ocr_copy", { text });
}
