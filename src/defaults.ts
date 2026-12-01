export type EngineProfile = {
  id: string;
  name: string;
  provider: string;
  apiKey: string;
  secret: string;
  appId: string;
  region: string;
  apiBaseUrl: string;
  model: string;
  extraHeaders: string;
};

export type AppConfig = {
  version: number;
  hotkey: string;
  sourceLanguage: string;
  targetLanguage: string;
  profiles: EngineProfile[];
  primaryProfileId: string;
  backupProfileId: string;
  /** Hotkey captures translate immediately. Omitted config migrates to on. */
  autoTranslateOnSelection: boolean;
  screenshotHotkey: string;
  inplaceHotkey: string;
  ocrCopyHotkey: string;
  typeHotkey: string;
  settingsHotkey: string;
  annotateHotkey: string;
  /** 录屏, 新建便签, 屏幕画板. */
  recordHotkey: string;
  noteHotkey: string;
  boardHotkey: string;
  /** 待办: toggles the to-do panel. Omitted config stays unbound. */
  todoHotkey: string;
  /** 超级快捷键: opens the radial menu at the cursor. `Cmd+Click` is a mouse chord. */
  radialHotkey: string;
  /** Last folder for 截图 → 保存. Empty means Pictures\\Tip. */
  annotateSaveDir: string;
  /** auto, zh-Hans, zh-Hant, or en. */
  ocrLanguage: string;
  /** Also copy recognized text when screenshot translation opens the panel. */
  ocrAutoCopy: boolean;
  /** paddle or system. */
  ocrEngine: string;
  /** Always auto: the colour tile, or the mono glyph while MyDockFinder runs. No longer offered in 设置. */
  trayIconStyle: string;
  /** dark or light. Omitted config means dark. */
  theme: string;
  /** 录屏: short side `source`, `1440`, `1080`, or `720`. */
  recordResolution: string;
  /** high, medium, or low. */
  recordQuality: string;
  /** 24, 30, or 60. */
  recordFps: number;
  /** Fetch a new version's installer while the computer is idle. Omitted config means on. */
  autoDownloadUpdate: boolean;
};

export type TranslateResult = {
  text: string;
  engineId: string;
  profileName: string;
  usedBackup: boolean;
};

/** Keep in sync with `PROVIDERS` in `src-tauri/src/translate/registry.rs`. */
export const PROVIDERS = [
  { id: "baidu", category: "machine", label: "百度翻译" },
  { id: "tencent", category: "machine", label: "腾讯翻译君" },
  { id: "microsoft", category: "machine", label: "微软 Translator" },
  { id: "deepl", category: "machine", label: "DeepL（API）" },
  { id: "openai_compatible", category: "ai", label: "OpenAI 兼容" },
  { id: "tip_cloud", category: "cloud", label: "Tip 云翻译" },
] as const;

export type ProviderCategory = "machine" | "ai" | "cloud";

export function categoryLabel(category: string): string {
  if (category === "machine") return "机器翻译";
  if (category === "ai") return "AI 翻译";
  if (category === "cloud") return "云翻译";
  return "翻译";
}

/** Tip 账号 as the settings window sees it. The token stays in Rust. */
export type CloudAccount = {
  serverUrl: string;
  email: string;
  signedIn: boolean;
};

export type CloudUsage = {
  email: string;
  nickname?: string;
  /** `pro` only while the membership runs. */
  plan: string;
  /** RFC 3339. Kept after the membership lapses; null when there is none or it never ends. */
  planExpiresAt?: string | null;
  /** `0` when this account has no subscription. */
  monthlyLimit: number;
  usedMonth: number;
  phone?: string;
  hasAvatar?: boolean;
};

export type CloudPlans = {
  proMonthlyChars: number;
  /** Display only. Missing means the subscription card shows 限时免费. */
  promoFree?: boolean;
};

/**
 * Empty on purpose: this build ships without a cloud account service. Set
 * `TIP_SERVER` to an http(s) address to point it at one (see README).
 * Keep in sync with `DEFAULT_SERVER` in `src-tauri/src/translate/cloud.rs`.
 */
export const DEFAULT_CLOUD_SERVER = "";

/** 订阅兑换页。官网上线后仍走这个地址。 */
export const TIP_SITE = "https://tip.luapex.com";

export function providerById(id: string) {
  return PROVIDERS.find((provider) => provider.id === id);
}

export function emptyProfile(provider = "openai_compatible"): EngineProfile {
  const known = providerById(provider);
  return {
    id: newProfileId(),
    name: known?.label ?? "新配置",
    provider: known?.id ?? "openai_compatible",
    apiKey: "",
    secret: "",
    appId: "",
    region: "",
    apiBaseUrl: "",
    model: "",
    extraHeaders: "",
  };
}

export function newProfileId(): string {
  return `p_${Math.random().toString(36).slice(2, 10)}`;
}

export function primaryLabel(config: AppConfig): string {
  const profile = config.profiles.find((item) => item.id === config.primaryProfileId);
  const name = profile?.name.trim();
  if (name) return name;
  if (!config.primaryProfileId) return "基础翻译";
  return "未连接";
}

export type TranslateShow = {
  text: string;
  origin: string;
  autoTranslate?: boolean;
};

export type Ping = {
  ok: boolean;
  version: string;
};

export function isApplePlatform(): boolean {
  const platform =
    typeof navigator === "undefined" ? "" : `${navigator.platform} ${navigator.userAgent}`;
  return /Mac|iPhone|iPad/i.test(platform);
}

/** macOS shows Cmd. Other desktops show Ctrl. Matches the Rust defaults. */
export function liveHotkey(): string {
  return isApplePlatform() ? "Cmd+Shift+T" : "Ctrl+Shift+T";
}

export function liveAnnotateHotkey(): string {
  return isApplePlatform() ? "Cmd+Option+A" : "Ctrl+Alt+A";
}

export function liveScreenshotHotkey(): string {
  return isApplePlatform() ? "Cmd+Option+S" : "Ctrl+Alt+S";
}

export function liveOcrCopyHotkey(): string {
  return isApplePlatform() ? "Cmd+Option+O" : "Ctrl+Alt+O";
}

export function liveInplaceHotkey(): string {
  return isApplePlatform() ? "Cmd+Option+D" : "Ctrl+Alt+D";
}

export function liveRecordHotkey(): string {
  return isApplePlatform() ? "Cmd+Option+R" : "Ctrl+Alt+R";
}

export function liveNoteHotkey(): string {
  return isApplePlatform() ? "Cmd+Option+N" : "Ctrl+Alt+N";
}

export function liveRadialHotkey(): string {
  // Both platforms default to modifier + left click.
  return isApplePlatform() ? "Cmd+Shift+Click" : "Ctrl+Alt+Click";
}

export function liveBoardHotkey(): string {
  return isApplePlatform() ? "Cmd+Option+B" : "Ctrl+Alt+B";
}

export const OCR_LANGUAGES = [
  { value: "auto", label: "跟随系统" },
  { value: "zh-Hans", label: "简体中文" },
  { value: "zh-Hant", label: "繁体中文" },
  { value: "en", label: "英语" },
] as const;

export const OCR_ENGINES = [
  { value: "paddle", label: "PaddleOCR（离线，推荐）" },
  { value: "system", label: "系统 OCR" },
] as const;

/** Keep in sync with `normalize` in `src-tauri/src/config.rs`. */
export const RECORD_RESOLUTIONS = [
  { value: "source", label: "原始分辨率" },
  { value: "1440", label: "2K（1440p）" },
  { value: "1080", label: "1080p" },
  { value: "720", label: "720p" },
] as const;

export const RECORD_QUALITIES = [
  { value: "high", label: "高（文件较大）" },
  { value: "medium", label: "中" },
  { value: "low", label: "低（文件最小）" },
] as const;

export const RECORD_FPS = [60, 30, 24] as const;

export const THEMES = [
  { value: "dark", label: "深色" },
  { value: "light", label: "浅色" },
] as const;

/** macOS keeps Vision as the default. Other desktops default to PaddleOCR. */
export function liveOcrEngine(): string {
  return isApplePlatform() ? "system" : "paddle";
}

/** Keep in sync with `AppConfig::default` in `src-tauri/src/config.rs`. */
export const defaultConfig: AppConfig = {
  version: 2,
  hotkey: liveHotkey(),
  sourceLanguage: "auto",
  targetLanguage: "zh-CN",
  profiles: [],
  primaryProfileId: "",
  backupProfileId: "",
  autoTranslateOnSelection: true,
  screenshotHotkey: liveScreenshotHotkey(),
  inplaceHotkey: liveInplaceHotkey(),
  ocrCopyHotkey: liveOcrCopyHotkey(),
  typeHotkey: "",
  settingsHotkey: "",
  annotateHotkey: liveAnnotateHotkey(),
  recordHotkey: liveRecordHotkey(),
  noteHotkey: liveNoteHotkey(),
  boardHotkey: liveBoardHotkey(),
  todoHotkey: "",
  radialHotkey: liveRadialHotkey(),
  annotateSaveDir: "",
  ocrLanguage: "auto",
  ocrAutoCopy: false,
  ocrEngine: liveOcrEngine(),
  trayIconStyle: "auto",
  theme: "dark",
  recordResolution: "1080",
  recordQuality: "medium",
  recordFps: 60,
  autoDownloadUpdate: true,
};

/** Keep in sync with `SAMPLE_SELECTION` in `src-tauri/src/window.rs`. */
export const SAMPLE_SELECTION = "The quick brown fox jumps over the lazy dog.";

export const WINDOW_KINDS = [
  "main",
  "translate",
  "ocr",
  "settings",
  "overlay",
  "toast",
  "inplace",
  "traymenu",
  "note",
  "board",
  "boardbar",
  "recbar",
  "pin",
  "longbar",
  "todo",
  "radial",
] as const;
export type WindowKind = (typeof WINDOW_KINDS)[number];

export function parseWindowKind(value: string | null): WindowKind | null {
  if (!value) return null;
  if (value === "toast" || value.startsWith("toast")) return "toast";
  if (value === "overlay" || value.startsWith("overlay")) return "overlay";
  if (value.startsWith("note-")) return "note";
  if (value.startsWith("pin-")) return "pin";
  if (WINDOW_KINDS.includes(value as WindowKind)) {
    return value as WindowKind;
  }
  return null;
}

const LANGUAGE_LABELS: Record<string, string> = {
  auto: "自动检测",
  "zh-CN": "简体中文",
  en: "英语",
  ja: "日语",
};

export function languageLabel(code: string): string {
  return LANGUAGE_LABELS[code] ?? code;
}

/** Same rule as `should_auto_translate` in `src-tauri/src/hotkey.rs`. */
export function captureStartsTranslation(auto: boolean, text: string, origin: string): boolean {
  return (
    auto &&
    text.trim().length > 0 &&
    (origin === "selection" || origin === "clipboard-fallback" || origin === "ocr")
  );
}

export function providerLabel(id: string): string {
  return providerById(id)?.label ?? id;
}

type LegacyConfig = Partial<AppConfig> & {
  engine?: string;
  apiBaseUrl?: string;
  apiKey?: string;
  model?: string;
};

/** Keep in sync with `StoredConfig::into_config` and `normalize` in config.rs. */
export function normalizeConfig(raw: LegacyConfig): AppConfig {
  const profiles = Array.isArray(raw.profiles) ? raw.profiles.map(fillProfile) : [];
  const legacy =
    raw.engine === "openai_compatible" ||
    Boolean(raw.apiBaseUrl?.trim()) ||
    Boolean(raw.apiKey?.trim()) ||
    Boolean(raw.model?.trim());
  if (profiles.length === 0 && legacy) {
    profiles.push({
      ...emptyProfile("openai_compatible"),
      id: "migrated-openai",
      name: "OpenAI 兼容",
      apiBaseUrl: raw.apiBaseUrl ?? "",
      apiKey: raw.apiKey ?? "",
      model: raw.model ?? "",
    });
  }
  let primaryProfileId = raw.primaryProfileId ?? "";
  if (profiles.length > 0 && !primaryProfileId && profiles.some((item) => item.id === "migrated-openai")) {
    primaryProfileId = "migrated-openai";
  }
  const config: AppConfig = {
    version: 2,
    hotkey: migrateHotkey(raw.hotkey, liveHotkey()),
    sourceLanguage: raw.sourceLanguage?.trim() || "auto",
    targetLanguage: raw.targetLanguage?.trim() || "zh-CN",
    profiles: profiles.slice(0, 20),
    primaryProfileId,
    backupProfileId: raw.backupProfileId ?? "",
    autoTranslateOnSelection: raw.autoTranslateOnSelection ?? true,
    screenshotHotkey: migrateHotkey(raw.screenshotHotkey, liveScreenshotHotkey()),
    inplaceHotkey: migrateHotkey(raw.inplaceHotkey, liveInplaceHotkey()),
    ocrCopyHotkey: migrateHotkey(raw.ocrCopyHotkey, liveOcrCopyHotkey()),
    typeHotkey: migrateHotkey(raw.typeHotkey, ""),
    settingsHotkey: migrateHotkey(raw.settingsHotkey, ""),
    annotateHotkey: migrateHotkey(raw.annotateHotkey, liveAnnotateHotkey()),
    recordHotkey: migrateHotkey(raw.recordHotkey, liveRecordHotkey()),
    noteHotkey: migrateHotkey(raw.noteHotkey, liveNoteHotkey()),
    boardHotkey: migrateHotkey(raw.boardHotkey, liveBoardHotkey()),
    todoHotkey: migrateHotkey(raw.todoHotkey, ""),
    radialHotkey: migrateHotkey(raw.radialHotkey, liveRadialHotkey()),
    annotateSaveDir: raw.annotateSaveDir?.trim() ?? "",
    ocrLanguage: OCR_LANGUAGES.some((item) => item.value === raw.ocrLanguage) ? raw.ocrLanguage! : "auto",
    ocrAutoCopy: raw.ocrAutoCopy ?? false,
    ocrEngine: OCR_ENGINES.some((item) => item.value === raw.ocrEngine) ? raw.ocrEngine! : liveOcrEngine(),
    theme: raw.theme === "light" ? "light" : "dark",
    trayIconStyle: "auto",
    recordResolution: RECORD_RESOLUTIONS.some((item) => item.value === raw.recordResolution)
      ? raw.recordResolution!
      : "1080",
    recordQuality: RECORD_QUALITIES.some((item) => item.value === raw.recordQuality) ? raw.recordQuality! : "medium",
    recordFps: RECORD_FPS.some((value) => value === raw.recordFps) ? raw.recordFps! : 60,
    autoDownloadUpdate: raw.autoDownloadUpdate ?? true,
  };
  if (!config.profiles.some((item) => item.id === config.primaryProfileId)) {
    config.primaryProfileId = "";
  }
  if (
    !config.profiles.some((item) => item.id === config.backupProfileId) ||
    config.backupProfileId === config.primaryProfileId
  ) {
    config.backupProfileId = "";
  }
  return config;
}

function fillProfile(profile: Partial<EngineProfile>): EngineProfile {
  const blank = emptyProfile(profile.provider);
  return {
    ...blank,
    ...profile,
    id: profile.id?.trim() || blank.id,
    name: profile.name ?? blank.name,
    provider: profile.provider || blank.provider,
    apiKey: profile.apiKey ?? "",
    secret: profile.secret ?? "",
    appId: profile.appId ?? "",
    region: profile.region ?? "",
    apiBaseUrl: profile.apiBaseUrl ?? "",
    model: profile.model ?? "",
    extraHeaders: profile.extraHeaders ?? "",
  };
}

/** Keep in sync with `validate` in `src-tauri/src/config.rs`. */
function migrateHotkey(value: string | undefined, fallback: string): string {
  if (value === undefined) return fallback;
  return value.trim();
}

export function validateConfig(config: AppConfig): void {
  const fields = [
    config.hotkey,
    config.screenshotHotkey,
    config.inplaceHotkey,
    config.ocrCopyHotkey,
    config.typeHotkey,
    config.settingsHotkey,
    config.annotateHotkey,
    config.recordHotkey,
    config.noteHotkey,
    config.boardHotkey,
    config.todoHotkey,
  ];
  // 超级快捷键 is validated on its own: it also accepts a mouse chord.
  for (const field of fields) assertHotkey(field);
  assertRadialHotkey(config.radialHotkey);
  const identities = [...fields, config.radialHotkey]
    .map((value) => value.trim())
    .filter(Boolean)
    .map(hotkeyIdentity);
  if (new Set(identities).size !== identities.length) {
    throw new Error("快捷键需要互不相同");
  }
  if (!OCR_LANGUAGES.some((item) => item.value === config.ocrLanguage)) {
    throw new Error("识别语言无效");
  }
  if (!OCR_ENGINES.some((item) => item.value === config.ocrEngine)) {
    throw new Error("OCR 引擎无效");
  }
  if (!config.sourceLanguage.trim() || config.sourceLanguage.length > 32) {
    throw new Error("源语言缺失或过长");
  }
  if (!config.targetLanguage.trim() || config.targetLanguage.length > 32) {
    throw new Error("目标语言缺失或过长");
  }
  if (config.profiles.length > 20) {
    throw new Error("最多添加 20 个引擎配置");
  }
  const seen = new Set<string>();
  for (const profile of config.profiles) {
    if (seen.has(profile.id)) throw new Error("引擎配置的标识重复");
    seen.add(profile.id);
    validateProfile(profile);
  }
  if (config.primaryProfileId && !seen.has(config.primaryProfileId)) {
    throw new Error("主引擎不存在");
  }
  if (config.backupProfileId && !seen.has(config.backupProfileId)) {
    throw new Error("备用引擎不存在");
  }
  if (config.primaryProfileId && config.primaryProfileId === config.backupProfileId) {
    throw new Error("主引擎和备用引擎需要是两个不同的配置");
  }
}

const HOTKEY_MODS = new Set([
  "CTRL",
  "CONTROL",
  "ALT",
  "OPTION",
  "SHIFT",
  "CMD",
  "COMMAND",
  "SUPER",
  "META",
  "WIN",
]);

function assertHotkey(value: string): void {
  const hotkey = value.trim();
  if (!hotkey) return;
  if (hotkey.length > 64) {
    throw new Error("快捷键无法识别。示例：Ctrl+Alt+S");
  }
  const tokens = hotkey.split("+").map((token) => token.trim()).filter(Boolean);
  if (tokens.length < 2) {
    throw new Error(`快捷键「${hotkey}」无法识别。示例：Ctrl+Alt+S`);
  }
  const key = tokens[tokens.length - 1].toUpperCase();
  if (!/^([A-Z0-9]|SPACE|F([1-9]|1[0-9]|2[0-4]))$/.test(key)) {
    throw new Error(`快捷键「${hotkey}」无法识别。示例：Ctrl+Alt+S`);
  }
  for (const mod of tokens.slice(0, -1)) {
    if (!HOTKEY_MODS.has(mod.toUpperCase())) {
      throw new Error(`快捷键「${hotkey}」无法识别。示例：Ctrl+Alt+S`);
    }
  }
}

const MOUSE_KEYS = new Set(["CLICK", "RIGHTCLICK", "MIDDLECLICK"]);

/** 超级快捷键 takes a keyboard combo, or a mouse chord such as `Cmd+Click`. */
function assertRadialHotkey(value: string): void {
  const hotkey = value.trim();
  if (!hotkey) return;
  const tokens = hotkey.split("+").map((token) => token.trim()).filter(Boolean);
  const last = tokens[tokens.length - 1]?.toUpperCase() ?? "";
  if (tokens.length >= 2 && MOUSE_KEYS.has(last)) {
    for (const mod of tokens.slice(0, -1)) {
      if (!HOTKEY_MODS.has(mod.toUpperCase())) {
        throw new Error(`快捷键「${hotkey}」无法识别。示例：Cmd+Click`);
      }
    }
    return;
  }
  assertHotkey(hotkey);
}

function hotkeyIdentity(value: string): string {
  const tokens = value.trim().split("+").map((token) => token.trim().toUpperCase());
  const key = tokens.pop() ?? "";
  const mods = tokens
    .map((mod) => {
      if (mod === "CONTROL" || mod === "CTRL") return "CTRL";
      if (mod === "OPTION" || mod === "ALT") return "ALT";
      if (mod === "COMMAND" || mod === "CMD" || mod === "SUPER" || mod === "META" || mod === "WIN") {
        return "SUPER";
      }
      return mod;
    })
    .sort();
  return `${mods.join("+")}+${key}`;
}

function validateProfile(profile: EngineProfile): void {
  const name = profile.name.trim();
  if (!name || [...name].length > 48) throw new Error("请填写引擎配置的名称");
  if (!/^[A-Za-z0-9_-]{1,40}$/.test(profile.id.trim())) {
    throw new Error("引擎配置的标识无效");
  }
  const provider = providerById(profile.provider.trim());
  if (!provider) throw new Error(`「${name}」使用了未知的翻译服务`);
  if (provider.id === "baidu") {
    requireToken(profile.appId, `「${name}」请填写 App ID`);
    requireSecret(profile.apiKey, `「${name}」请填写密钥`);
  } else if (provider.id === "tencent") {
    requireToken(profile.appId, `「${name}」请填写 SecretId`);
    requireSecret(profile.secret, `「${name}」请填写 SecretKey`);
  } else if (provider.id === "microsoft") {
    if (profile.apiKey.trim()) requireSecret(profile.apiKey, `「${name}」的密钥格式不正确`);
    if (profile.region.trim()) requireToken(profile.region, `「${name}」的区域格式不正确`);
  } else if (provider.id === "deepl") {
    requireSecret(profile.apiKey, `「${name}」请填写密钥`);
    if (profile.apiBaseUrl.trim()) requireUrl(profile.apiBaseUrl);
  } else if (provider.id === "openai_compatible") {
    requireUrl(profile.apiBaseUrl);
    requireSecret(profile.apiKey, `「${name}」请填写 API 密钥`);
    const model = profile.model.trim();
    if (!model || [...model].length > 128 || /[\u0000-\u001F]/.test(model)) {
      throw new Error(`「${name}」请填写模型名`);
    }
    validateHeaders(profile.extraHeaders);
  }
}

function requireSecret(value: string, message: string): void {
  const trimmed = value.trim();
  if (!trimmed || /\s/.test(trimmed) || trimmed.length > 512) throw new Error(message);
}

function requireToken(value: string, message: string): void {
  if (!/^[A-Za-z0-9_-]{1,128}$/.test(value.trim())) throw new Error(message);
}

function requireUrl(value: string): void {
  const base = value.trim();
  if (!base) throw new Error("请填写接口地址");
  if (base.length > 200) throw new Error("接口地址过长");
  if (/\s/.test(base)) throw new Error("接口地址里不能有空格");
  if (!/^https?:\/\//i.test(base)) throw new Error("接口地址需要以 http:// 或 https:// 开头");
}

function validateHeaders(raw: string): void {
  const lines = raw.split(/\r?\n/).map((line) => line.trim()).filter(Boolean);
  if (lines.length > 8) throw new Error("附加请求头最多 8 条");
  lines.forEach((line, index) => {
    const split = line.indexOf(":");
    if (split <= 0) throw new Error(`第 ${index + 1} 行请求头需要是「名称: 值」`);
    const name = line.slice(0, split).trim();
    const value = line.slice(split + 1).trim();
    if (!name || name.length > 64 || value.length > 512 || !/^[\x21-\x7E]+$/.test(name) || name.includes(":")) {
      throw new Error("附加请求头无效");
    }
    if (name.toLowerCase() === "authorization") {
      throw new Error("密钥请填在 API 密钥，不要写进请求头");
    }
  });
}
