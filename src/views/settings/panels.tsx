import { useEffect, useState } from "react";
import { beginScreenshot, checkUpdate, errorMessage, isTauri, showWindow } from "../../api";
import { AppIcon } from "../../brand";
import {
  OCR_ENGINES,
  OCR_LANGUAGES,
  RECORD_FPS,
  RECORD_QUALITIES,
  RECORD_RESOLUTIONS,
  THEMES,
  isApplePlatform,
  liveAnnotateHotkey,
  liveHotkey,
  liveInplaceHotkey,
  liveOcrCopyHotkey,
  liveRadialHotkey,
  liveScreenshotHotkey,
  type AppConfig,
} from "../../defaults";
import { useNotice } from "../../notice";
import { Keys } from "../keys";
import { Group, Row, Select, Toggle, type PanelProps } from "./rows";

export function GeneralSettings({ config, edit }: PanelProps) {
  return (
    <>
      <Group title="外观">
        <Row label="主题" htmlFor="theme" hint="暖黑的深色，或暖白的浅色，所有窗口一起切换">
          <Select id="theme" value={config.theme} options={THEMES} onChange={(theme) => edit({ theme })} />
        </Row>
      </Group>
      <Group title="更新">
        <Row label="自动下载最新安装包" htmlFor="auto-download-update" hint="在空闲时自动下载最新安装包，减少升级等待时间">
          <Toggle
            id="auto-download-update"
            checked={config.autoDownloadUpdate}
            onChange={(autoDownloadUpdate) => edit({ autoDownloadUpdate })}
          />
        </Row>
      </Group>
      <Group title="快速打开">
        <Row label="翻译面板">
          <button type="button" onClick={() => void showWindow("translate")}>
            显示
          </button>
        </Row>
        <Row label="截图翻译">
          <button type="button" onClick={() => void beginScreenshot("translate")}>
            开始
          </button>
        </Row>
      </Group>
    </>
  );
}

export function CaptureSettings({ config, edit }: PanelProps) {
  return (
    <Group title="文字识别" foot="截图翻译仍会打开面板。仅识别文字的快捷键总会复制。">
      <Row label="OCR 引擎" htmlFor="ocr-engine" hint="PaddleOCR 随应用离线运行，中英混排更清楚，加载失败时自动改用系统 OCR。">
        <Select id="ocr-engine" value={config.ocrEngine} options={OCR_ENGINES} onChange={(ocrEngine) => edit({ ocrEngine })} />
      </Row>
      <Row
        label="识别语言"
        htmlFor="ocr-language"
        hint="只影响系统 OCR。Windows 上需要装好该语言的光学字符识别，Mac 上使用 Vision。"
      >
        <Select
          id="ocr-language"
          value={config.ocrLanguage}
          options={OCR_LANGUAGES}
          onChange={(ocrLanguage) => edit({ ocrLanguage })}
        />
      </Row>
      <Row label="识别后复制文字" htmlFor="ocr-auto-copy" hint="把识别出的文字放进剪贴板">
        <Toggle id="ocr-auto-copy" checked={config.ocrAutoCopy} onChange={(ocrAutoCopy) => edit({ ocrAutoCopy })} />
      </Row>
    </Group>
  );
}

export function RecordSettings({ config, edit }: PanelProps) {
  return (
    <Group title="录屏" foot="下一次录屏生效">
      <Row label="分辨率" htmlFor="record-resolution" hint="按短边计算。选区比它小时保持原样，不会放大。">
        <Select
          id="record-resolution"
          value={config.recordResolution}
          options={RECORD_RESOLUTIONS}
          onChange={(recordResolution) => edit({ recordResolution })}
        />
      </Row>
      <Row label="画质" htmlFor="record-quality" hint="画质越高文件越大">
        <Select
          id="record-quality"
          value={config.recordQuality}
          options={RECORD_QUALITIES}
          onChange={(recordQuality) => edit({ recordQuality })}
        />
      </Row>
      <Row label="帧率" htmlFor="record-fps">
        <Select
          id="record-fps"
          value={config.recordFps}
          options={RECORD_FPS.map((value) => ({ value, label: `${value} 帧/秒` }))}
          onChange={(value) => edit({ recordFps: Number(value) })}
        />
      </Row>
    </Group>
  );
}

type HotkeyKey =
  | "hotkey"
  | "typeHotkey"
  | "annotateHotkey"
  | "screenshotHotkey"
  | "inplaceHotkey"
  | "ocrCopyHotkey"
  | "recordHotkey"
  | "boardHotkey"
  | "noteHotkey"
  | "todoHotkey"
  | "radialHotkey"
  | "settingsHotkey";

const HOTKEY_GROUPS: ReadonlyArray<{ title: string; items: ReadonlyArray<{ key: HotkeyKey; label: string }> }> = [
  {
    title: "超级快捷键",
    items: [{ key: "radialHotkey", label: "环形菜单（鼠标处展开）" }],
  },
  {
    title: "翻译",
    items: [
      { key: "hotkey", label: "划词翻译" },
      { key: "typeHotkey", label: "输入翻译" },
    ],
  },
  {
    title: "截图",
    items: [
      { key: "annotateHotkey", label: "截图" },
      { key: "screenshotHotkey", label: "截图翻译" },
      { key: "inplaceHotkey", label: "截图原位翻译" },
      { key: "ocrCopyHotkey", label: "截图 OCR（仅识别并复制）" },
    ],
  },
  {
    title: "工具",
    items: [
      { key: "recordHotkey", label: "录屏" },
      { key: "boardHotkey", label: "屏幕画板" },
      { key: "noteHotkey", label: "新建便签" },
      { key: "todoHotkey", label: "待办" },
      { key: "settingsHotkey", label: "打开设置" },
    ],
  },
];

export function HotkeySettings({ config, edit }: PanelProps) {
  return (
    <>
      {HOTKEY_GROUPS.map((group) => (
        <Group key={group.title} title={group.title}>
          {group.items.map((item) => (
            <HotkeyRow key={item.key} id={item.key} label={item.label} config={config} edit={edit} />
          ))}
          {group.title === "超级快捷键" && (
            <p className="set-foot">
              这个输入框也可以直接录鼠标：按住 {isApplePlatform() ? "Command+Shift" : "Ctrl+Alt"} 点一下左键，就成了{" "}
              <Keys combo={liveRadialHotkey()} />。
            </p>
          )}
        </Group>
      ))}
      <p className="set-foot">
        改完立即生效，留空表示不绑定。修饰键在前，主键在后，例如 <Keys combo={liveScreenshotHotkey()} />。默认划词是{" "}
        <Keys combo={liveHotkey()} />，截图是 <Keys combo={liveAnnotateHotkey()} />，原位翻译是{" "}
        <Keys combo={liveInplaceHotkey()} />，截图 OCR 是 <Keys combo={liveOcrCopyHotkey()} />。
      </p>
    </>
  );
}

/** The main key of a combo, in the spelling the validators accept. */
function keyName(code: string): string | null {
  if (/^Key[A-Z]$/.test(code)) return code.slice(3);
  if (/^Digit[0-9]$/.test(code)) return code.slice(5);
  if (/^F([1-9]|1[0-9]|2[0-4])$/.test(code)) return code;
  if (code === "Space") return "Space";
  return null;
}

/** A pressed combo as `Ctrl+Alt+S`, or null while it is still incomplete. */
function comboFrom(event: KeyboardEvent): string | null {
  const key = keyName(event.code);
  if (!key) return null;
  const mods = [
    event.ctrlKey && "Ctrl",
    event.altKey && "Alt",
    event.shiftKey && "Shift",
    event.metaKey && (navigator.userAgent.includes("Mac") ? "Cmd" : "Super"),
  ].filter(Boolean);
  if (mods.length === 0) return null;
  return [...mods, key].join("+");
}

function HotkeyRow({ id, label, config, edit }: { id: HotkeyKey; label: string } & PanelProps) {
  const value = config[id];
  const [recording, setRecording] = useState(false);
  const [focused, setFocused] = useState(false);
  const [hint, setHint] = useState("");
  const set = (next: string) => edit({ [id]: next } as Partial<AppConfig>);
  // 超级快捷键 also takes a mouse chord: hold the modifier and click.
  const takesMouse = id === "radialHotkey";

  useEffect(() => {
    if (!recording) return;
    const onKey = (event: KeyboardEvent) => {
      event.preventDefault();
      event.stopPropagation();
      if (event.repeat) return;
      if (event.key === "Escape") {
        setRecording(false);
        return;
      }
      if (["Control", "Alt", "Shift", "Meta"].includes(event.key)) return;
      const combo = comboFrom(event);
      if (!combo) {
        setHint("需要修饰键加字母、数字、F 键或空格");
        return;
      }
      set(combo);
      setRecording(false);
    };
    const onMouse = (event: MouseEvent) => {
      if (!takesMouse || event.button !== 0) return;
      if (event.target instanceof Element && event.target.closest("button")) return;
      event.preventDefault();
      event.stopPropagation();
      const mods = [
        event.ctrlKey && "Ctrl",
        event.altKey && "Alt",
        event.shiftKey && "Shift",
        event.metaKey && (navigator.userAgent.includes("Mac") ? "Cmd" : "Super"),
      ].filter(Boolean);
      if (mods.length === 0) {
        setHint(`按住 ${isApplePlatform() ? "Command+Shift" : "Ctrl+Alt"} 再点鼠标左键`);
        return;
      }
      set([...mods, "Click"].join("+"));
      setRecording(false);
    };
    window.addEventListener("keydown", onKey, true);
    window.addEventListener("mousedown", onMouse, true);
    return () => {
      window.removeEventListener("keydown", onKey, true);
      window.removeEventListener("mousedown", onMouse, true);
    };
    // `set` only closes over `id` and `edit`; re-listening on every edit is not needed.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [recording]);

  const stop = () => {
    setRecording(false);
    setHint("");
  };
  const start = () => {
    setHint("");
    setRecording(true);
    document.getElementById(id)?.focus();
  };
  // Keycaps while idle; the raw text comes back while the field has focus so it can be edited.
  const caps = !recording && !focused && value.trim() !== "";
  return (
    <Row label={label} htmlFor={id}>
      <div className="set-hotkey">
        <div className="set-hotkey-field">
          <input
            id={id}
            className={recording ? "is-recording" : caps ? "has-caps" : undefined}
            value={recording ? "" : value}
            readOnly={recording}
            autoComplete="off"
            spellCheck={false}
            placeholder={
              recording
                ? hint ||
                  (takesMouse
                    ? `请按下快捷键，或按住 ${isApplePlatform() ? "⌘⇧" : "Ctrl+Alt"} 点左键`
                    : "请按下快捷键")
                : "未绑定"
            }
            onFocus={() => setFocused(true)}
            onBlur={() => {
              setFocused(false);
              stop();
            }}
            onChange={(event) => set(event.target.value)}
          />
          {caps ? (
            <span className="set-hotkey-caps" aria-hidden="true">
              <Keys combo={value} />
            </span>
          ) : null}
        </div>
        {recording ? (
          <button type="button" onMouseDown={(event) => event.preventDefault()} onClick={stop}>
            取消
          </button>
        ) : value ? (
          <button type="button" onClick={() => set("")}>
            清除
          </button>
        ) : (
          <button type="button" onClick={start}>
            录入
          </button>
        )}
      </div>
    </Row>
  );
}

export function AboutSettings({ version }: { version: string }) {
  const notify = useNotice();
  const [checking, setChecking] = useState(false);
  const label = !version ? "…" : version === "preview" ? "预览" : `v${version}`;

  async function check() {
    setChecking(true);
    try {
      const result = await checkUpdate();
      notify(result.state === "available" ? `${result.message}，左下角查看` : result.message, result.state === "offline" ? "err" : "ok");
    } catch (error) {
      notify(errorMessage(error), "err");
    } finally {
      setChecking(false);
    }
  }

  return (
    <div className="set-about">
      <AppIcon className="about-mark" size={72} />
      <p className="about-name">Tip</p>
      <p className="about-version">{label}</p>
      {isTauri() && (
        <p>
          <button type="button" onClick={() => void check()} disabled={checking}>
            {checking ? "正在检查…" : "检查更新"}
          </button>
        </p>
      )}
      <p>
        划词、截图、截图翻译、截图原位翻译和截图 OCR 各有自己的快捷键。截图可以标注后再复制、保存或贴在桌面上。原位翻译把译文画在截图上。
      </p>
      <p>
        偏好只存在这台电脑上，
        {isTauri() ? "写入应用配置目录中的 config.json。" : "浏览器预览存在 localStorage。"}
        关闭窗口后，Tip 仍留在{liveHotkey().startsWith("Cmd") ? "菜单栏" : "托盘"}。
      </p>
      <p>
        许可证{" "}
        <a href="https://opensource.org/licenses/MIT" target="_blank" rel="noreferrer">
          MIT
        </a>
      </p>
    </div>
  );
}
