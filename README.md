# Tip

Selection and screenshot translator. A hotkey reads the current selection, or you freeze the screen and drag a rectangle. Tip recognizes the text with offline PaddleOCR. With 划词后自动翻译 on, a non-empty capture translates immediately through a primary engine and one backup.

## English

### Run on macOS

Install [Rust](https://rustup.rs) (stable, 1.92 or newer), Node.js 20+, and Xcode Command Line Tools:

```bash
xcode-select --install
npm install
npm run models     # 下载 OCR 模型和 ONNX Runtime（约 26 MB，不在仓库里）
npm run tauri dev
```

`npm run tauri dev` builds for the Mac you are on. Apple Silicon produces an arm64 binary. No extra target flag is required.

Tip keeps running when its windows are closed. Right-click the menu-bar icon (a monochrome t inside crop marks). Left-click does nothing. The menu is **划词翻译**, **截图**, **截图翻译**, **截图原位翻译**, **截图 OCR**, **输入翻译**, **设置**, and **退出**, each with its shortcut when one is bound. **退出** is the way to exit. During `tauri dev` the process can also show in the Dock.

The default shortcuts are **Cmd+Shift+T** (selection), **Cmd+Option+A** (screenshot editor), **Cmd+Option+S** (screenshot translation), **Cmd+Option+D** (in-place translation), and **Cmd+Option+O** (OCR and copy, no panel). **输入翻译** and **打开设置** start unbound. Change them in **快捷键**; a field can be cleared, duplicates are rejected, and saving registers them immediately. The selection shortcut reads the current selection and opens the translate panel. Tip tries Accessibility `AXSelectedText` first. If that is empty, it sends **Cmd+C**, reads the pasteboard, and **always restores** the previous pasteboard. A miss clears the panel, including any previous translation, and does not call a translation API. It does not keep the previous selection, and it does not treat an unchanged clipboard as the selection. With **划词后自动翻译** on (the default), a non-empty selection or screenshot OCR starts translation immediately. A newer capture ignores a translation that is still in flight. Turn the switch off in **基础设置** to only fill the text. **翻译** and Ctrl+Enter (or Cmd+Enter) still translate after you edit.

Screenshot translation freezes every display and paints that frame before the overlay appears. Drag a rectangle and release to confirm. A click does not select anything. There is no toolbar and no resize step. Esc or a right-click leaves. **截图** is not on this path yet: macOS shows “截图编辑将在后续版本支持 macOS” instead of opening the webview. The overlay hides with no zoom. **截图翻译** opens the panel already at its final size. **截图原位翻译** covers each recognized block with the surrounding background color and draws the translation in the box, on a borderless window that sits on the selection. Drag that window, press Esc, click outside, or use **关闭** to dismiss it. Hover shows **复制译文**, **显示原文** (click to toggle, hold to peek), and **关闭**. macOS defaults to Apple Vision (`VNRecognizeTextRequest`, accurate, 简体中文 and English unless you pick one language in **基础设置**). Choose **PaddleOCR（离线，推荐）** under **OCR 引擎** to use the bundled PP-OCRv5 models; place `libonnxruntime.dylib` (ONNX Runtime 1.31, same CPU build as Windows) next to the app or the runtime fails over to Vision. The panel opens beside the selection. **仅识别文字（复制）** copies the text and shows a short toast. **识别后复制文字** also copies when the panel opens. macOS needs Screen Recording permission for the capture.

### 待办

**待办** in the menu-bar menu slides a to-do panel in from the right edge of the screen under the cursor. It has no default shortcut; bind one under **快捷键 → 待办**. Click outside or press Esc and it slides away. The pin button keeps it on top and stops it closing on blur.

Type one line to add an item. `周五前 交方案 #客户A !高 @老王` sets the deadline, project, priority, and contact. Dates such as `明天下午3点`, `11月3日`, `3天后`, and ranges such as `周一到周三` work, as do repeats (`每天`, `工作日`, `每周五`, `每月`). A line starting with 等 is marked as waiting on someone, and the panel counts how many days you have waited. **今天** shows overdue, today, waiting, and the next three days. **清单** groups by date, project, priority, or status and sorts by deadline, priority, newest, or manual drag. **甘特** shows one or two weeks; drag a bar to move it or its ends to change the dates. **生成周报** builds this week's done, in-progress, and next-week lists by project, for you to edit and copy. The gear holds width, week start, the off-work time used by the countdown, showing finished items, and project colours.

Items are stored in `todos.json` next to `config.json`. Reminders are not in this build.

### Settings

Tip is dark by default: a blue-violet to purple gradient that matches the menu-bar icon. **通用 → 外观 → 主题** switches every window between 深色 and 浅色 at once; macOS menus and Windows Mica follow it too.

设置 has four tabs: **基础设置** (languages, auto-translate, OCR engine, OCR language, copy-after-OCR), **引擎设置**, **快捷键**, and **关于**. A **账户** tab now comes first; see below.

**引擎设置** has three groups: **内置翻译** (**Tip 内置翻译**, through a Tip account), **机器翻译** (百度翻译, 腾讯翻译君, 微软 Translator, DeepL（API）), and **AI 翻译** (OpenAI-compatible base URL, key, model, and optional headers). Add as many named profiles as you need. Choose exactly one **主引擎** and, if you want, one **备用引擎**. They can be any mix of the groups.

设置 opens on **账户**, which talks to the Tip backend in smile-aio (`/api/tip` on `https://api.luapex.com`; set `TIP_SERVER` to point a build at another server). Signed out, it has 邮箱 and 密码 with **登录** and **注册**, and a 免费版与会员 comparison with the server's daily limits. Signed in, it shows the email, plan and membership end date; today's characters used on a bar that turns amber at 80% and red when used up; **设为主引擎**, which adds a **Tip 内置翻译** profile if there is none, makes it the primary, and moves the old primary to the backup slot when that slot is empty; a 兑换码 field that extends the membership; and 账户安全 with 修改密码, 退出 (this computer only), and 注销 (asks for the password, then deletes the account on the server). The session token is kept in `account.json` beside `config.json` and is never sent to a webview; settings saves do not touch it. The **内置翻译** group under **翻译** shows one line on the account with **管理账户** (or **去登录**), which opens 账户. A **Tip 内置翻译** profile needs no fields. It streams: the translate panel and the OCR window's 翻译 pane show the text as the server writes it, and if it fails half-way the partial text is cleared before the backup's result appears. Other engines still answer all at once. Not signed in, it fails without trying the backup. A used-up daily quota, an expired session (which also signs you out), or a server error lets the backup run.

Select text and press **Cmd+Shift+T**. Tip opens the panel and, by default, translates immediately. It calls the primary profile. If that request fails to connect or the service returns an error, it tries the backup once. A missing or badly formatted local setting does not fall through. **微软 Translator** calls Azure AI Translator v3. The key is required; an empty key shows a prompt and does not call Bing. A regional or multi-service resource also needs the region shown in the Azure portal; leave it empty for a global resource. Each profile row has **测试**, which translates “Hello, world” with that profile only. 百度翻译, 腾讯翻译君, and DeepL（API） still save their settings and fail the request so the backup can run. With no primary, the panel stays untranslated. The browser preview can edit the same settings in `localStorage`, but **翻译** and **测试** there do not call the network.

An OpenAI-compatible base URL includes `/v1`, for example `https://api.deepseek.com/v1` or `http://127.0.0.1:11434/v1`. Ollama can use any non-empty key such as `ollama`. Keys stay in the local `config.json`.

macOS blocks global shortcuts and selection reads until the app is allowed to control the computer. The app still launches without that permission.

1. Open **System Settings → Privacy & Security → Accessibility**.
2. Enable **Tip**. For `npm run tauri dev`, the binary is `src-tauri/target/debug/tip`.
3. If the shortcut still does nothing, or the panel says it read nothing, enable the terminal that launched it (Terminal, iTerm, or Cursor) and restart `npm run tauri dev`.

No extra entitlement is required for local development. Tip is not sandboxed. `src-tauri/Entitlements.plist` is used when signing a release build and does not turn the sandbox on. Accessibility is a system privacy toggle, not a Tauri capability.

A saved hotkey in Settings is stored only. This build keeps listening for Cmd+Shift+T.

Open a window on startup:

```bash
TIP_OPEN=translate npm run tauri dev
```

`TIP_OPEN` accepts `translate`, `settings`, `overlay`, or `main`.

Release app (on a Mac):

```bash
npm run tauri build
```

The bundle is `src-tauri/target/release/bundle/macos/Tip.app`.

Config file: `~/Library/Application Support/app.tip.translate/config.json`.

Frontend only, without the desktop shell:

```bash
npm run dev
```

Open `http://127.0.0.1:1420`. That preview stores settings in `localStorage`.

#### macOS limits in this build

- **Selection.** macOS reads `AXSelectedText`, then Cmd+C with pasteboard restore. Windows tries UI Automation, then Ctrl+C (and one Ctrl+Insert retry) with clipboard restore. The panel opens after the copy.
- **Screenshot OCR.** macOS captures each display with `CGDisplayCreateImage`. Vision is the default recognizer and needs Screen Recording permission. PaddleOCR runs too when `libonnxruntime.dylib` is beside the app. Linux can run the geometry, line-merge, and (with the ONNX Runtime library) Paddle tests. It does not capture the screen.

### Install on Windows

The installer is unsigned. SmartScreen will say Windows protected your PC. Choose **更多信息**, then **仍要运行**.

`Tip_0.1.0_x64-setup.exe` is an NSIS setup for the current user. If WebView2 is missing, the installer downloads the bootstrapper and installs it (needs a network). Windows 11 usually already has it. `tip-portable.zip` is the app without an installer: `tip.exe` plus `onnxruntime.dll` and `onnxruntime_providers_shared.dll` in the same folder. The PP-OCRv5 models are inside the exe. The zip does not install WebView2. A lone exe still runs and falls back to system OCR if the DLL is missing.

The app lives in the notification area. Right-click the icon. Left-click does nothing. The menu is **划词翻译**, **截图**, **截图翻译**, **截图原位翻译**, **截图 OCR**, **输入翻译**, **设置**, and **退出**. On Windows that menu is a frosted glass window, with the shortcut in keycaps. If the window cannot be shown, the native menu opens instead and puts the shortcut after a tab. macOS keeps the native menu. **退出** is how you quit. Closing a window does not quit.

**基础设置** has **托盘图标样式**. **自动（检测 MyDockFinder）** is the default: about every 10 seconds Tip looks for `Mydock.exe`, `Dock_64.exe`, `Dockmod.exe`, or `Dockmod64.exe` and reads `config.ini` next to that process. While MyDockFinder is running, the tray bitmap becomes a heavier monochrome crop-mark t, pixel-fit at the tray DPI (16, 20, 24, 32, 40, or 48). The macOS menu-bar template stays the thinner glyph. `darkmode=1` uses white. `autocolor=1`, or a missing `autocolor`, samples the wallpaper behind the top-right of the primary monitor and uses white on a dark bar, black on a light bar, with a little hysteresis. Otherwise the glyph follows `SystemUsesLightTheme`. **彩色** keeps the colored icon. **单色白** and **单色黑** force that glyph even when MyDockFinder is not running. The icon entry is not recreated, so a right-click in MyDockFinder's bar still opens the glass menu. Detection and the chosen color are appended to `capture.log`. Wallpaper sampling does not use the screenshot capture path.

The default shortcuts are **Ctrl+Shift+T** (selection), **Ctrl+Alt+A** (screenshot editor), **Ctrl+Alt+S** (screenshot translation), **Ctrl+Alt+D** (in-place translation), and **Ctrl+Alt+O** (OCR and copy). **输入翻译** and **打开设置** start unbound. Change them in **快捷键**. An empty field stays unbound. Saving registers them immediately and rebuilds the tray menu. The selection shortcut tries UI Automation `TextPattern` first. Cursor and other Electron apps usually expose no selection that way, so Tip waits up to 400 ms for Ctrl, Shift, Alt, and the Windows key to come up. If they are still held it sends key-up events, then a scan-code **Ctrl+C**. It polls `GetClipboardSequenceNumber` for up to 600 ms and reads Unicode text only after the sequence changes. If it does not change, Tip tries **Ctrl+Insert** once. The previous clipboard (text, and other formats when they can be copied) is restored after a short delay. The translate panel stays hidden until that copy finishes, so it does not take focus first. A miss clears the panel, including any previous translation, and does not call a translation API. A non-empty capture translates immediately when **划词后自动翻译** is on. Each attempt is appended to `%APPDATA%\app.tip.translate\logs\selection.log`.

Screenshot translation freezes every monitor at once, including ones left of or above the primary and ones with a different scale. Windows takes the current frame with DXGI Desktop Duplication kept warm from startup, and falls back to BitBlt without `CAPTUREBLT` when that fails. The frame is painted into a pre-created native topmost window on each monitor, so the first frame is the frozen image and the full bitmap is not pushed into WebView2. The dim, selection, size label, crosshair, and magnifier are drawn in that window. Selection is drag-only: releasing the mouse confirms, and a click does not select a window. There is no toolbar and no resize step. Esc or a right-click leaves. DWM show/hide transitions are forced off, so the overlay does not zoom in or shrink away. The webview overlay remains the fallback when the native windows cannot be created, and it is still the path on macOS. A tray-menu capture hides the menu with `ShowWindow(SW_HIDE)` and one `DwmFlush` before the grab. **Ctrl+Alt+S** opens the translate panel. **Ctrl+Alt+D** draws the translation on the frozen crop. **Ctrl+Alt+O** copies the recognized text and shows a toast. A magnifier follows the cursor while you aim or drag and shows the zoomed pixels, position, and RGB. Confirming a selection hides the overlays immediately, with no scale or fade, and the translate panel is positioned while it is still hidden so it does not animate out of the screenshot. Timings are appended to `%APPDATA%\app.tip.translate\logs\capture.log`. `hotkey_to_visible_ms` is the number to watch. `capture_ms` includes `method=dxgi` or `method=bitblt`, `paint_ms` is the native paint, and `menu_hide_ms` is 0 on the hotkey path. The selection is cropped at physical pixels. The default engine is bundled PP-OCRv5 (mobile det, cls, and rec) on ONNX Runtime 1.31 CPU. It reads mixed 简体中文 and English offline. Small crops are upscaled before detection. If `onnxruntime.dll` fails to load, Tip falls back to `Windows.Media.Ocr` (present since Windows 10 1809, so build 19044 is in range) and says so. System OCR picks a recognizer from your Windows language list, preferring 简体中文 then English, or the language under **识别语言**. If that language has no OCR feature, the toast tells you to open **设置 → 时间和语言 → 语言**, choose the language's **选项**, and download **光学字符识别**. Windows 11 uses **设置 → 时间和语言 → 语言和区域**. Switch engines under **OCR 引擎**. There is no cloud OCR.

**截图** (default **Ctrl+Alt+A**, configurable under **快捷键**) uses that same freeze. Drag a rectangle; releasing the mouse keeps the selection and opens a glass toolbar instead of confirming. No tool is selected until you pick one. Drag inside the selection to move it; the edges and corners resize it. Tools are 矩形, 椭圆, 箭头, 直线, 画笔, 荧光笔, 马赛克, 文字, and 序号标注. The second row is red `#ef4444`, orange `#f97316`, yellow `#eab308`, green `#22c55e`, blue `#3b82f6`, white `#ffffff`, and black `#18181b`, then a custom colour button that opens the Windows colour dialog and remembers the last colour, then three size marks at 2, 4, and 8 px (those same three steps are the text sizes). Ctrl+Z undoes; Ctrl+Y and Ctrl+Shift+Z redo (Cmd+Z and Cmd+Shift+Z on macOS). A rectangle or ellipse is grabbed only on a border band about 6px wide or on its handles, and a line, arrow, or pen stroke only near the stroke, so a click inside a box starts a new mark. Ctrl+C copies the selected annotation, or the image when nothing is selected. Ctrl+V pastes a duplicate about 16px away, clamped inside the selection, and Ctrl+D does the same. Ctrl+V with nothing copied does nothing. Click the border to select an annotation, then Delete or Backspace removes it. While a text box is open those keys edit the characters: Enter commits, Shift+Enter inserts a line, and the first Esc closes the text box. The next Esc cancels the screenshot, which Esc also does while you are still dragging the selection. Enter or a double-click copies the composited image and closes when no text box is open. Ctrl+S saves a PNG (the dialog remembers the last folder, and the default is Pictures\\Tip with a timestamp name). 置顶 pins an always-on-top window with a thin border: drag to move, the wheel zooms, and on hover a close button shows in the top-right corner with a transparency bar under it on the right edge. Drag the bar up for more transparency (0 by default, 100 is fully transparent); Ctrl+wheel does the same. Only the image and its border fade, so the bar and the close button stay visible and a fully transparent pin can still be dragged. Ctrl+C copies, Esc or a double-click closes. The right-click menu copies, saves, sets the border (none, thin, medium, thick, and six colours; the last choice is reused for the next pin) and transparency, or closes. 长截图 hides the editor and keeps a blue frame around the selection; scroll the window underneath with the wheel and new rows are stitched on (sticky headers and footers are kept once, and the right edge is ignored so the scrollbar does not break the match). The panel beside it shows the stitched preview and copies, saves, pins, or cancels; Esc cancels. The frame and panel are excluded from capture. 识别文字 sends the annotated region through the existing OCR path. 翻译 runs 截图原位翻译 on the raw selection, and the overlay sits on that same screen rectangle. Strokes, moves, and resizes stay inside the selection; if the selection is later made smaller, drawing is clipped to it. Esc cancels. A right-click outside the selection cancels without copying; a right-click inside removes the annotation under the cursor. A right-click before there is a selection also cancels. Annotations are painted on the original pixels, so a 4K capture exports at 4K. The editor stays in the native window, so the switch from selection to editing does not flash. **录屏** (default **Ctrl+Alt+R**; press again to stop) uses the same selection overlay: drag a region, or click once for the whole monitor. A red frame marks the region and a bar beside it shows the time, pause, 画笔 (opens 屏幕画板 over the recorded monitor), system audio, microphone, 完成, and discard; the frame and bar are excluded from capture. Frames come from DXGI duplication with the cursor drawn in, cropped on the GPU, and encoded with Media Foundation to H.264/AAC MP4. A 3-second countdown runs first. 基础设置 → 录屏 sets the resolution (by the short side: source, 1440p, 1080p, 720p; never upscaled), quality, and frame rate (24, 30, 60); the default is 1080p at 60 fps. 完成 asks where to save (default Videos\Tip). **屏幕画板** (**Ctrl+Alt+B**) is a transparent board over the monitor under the cursor: pen, highlighter, line, arrow, rectangle, ellipse, eraser, seven colours, three sizes, undo/redo, clear. 鼠标 mode lets clicks through to the desktop while the marks stay; the tool strip is excluded from capture, so shared screens and recordings show only the marks. **便签** (**Ctrl+Alt+N**) opens a sticky note near the cursor. Notes start pinned on top; the pin button unpins them and they stay on the desktop as normal windows. The edit button (or a double-click) edits the text and colour; notes, positions, and sizes are saved in `notes.json` and reopen at launch. **隔空互联** (a shared clipboard between two computers) is reserved in the tray and settings; it needs accounts and a server, so it is not built yet. On macOS, **截图** runs the same editor on the webview overlay, with Cmd in place of Ctrl. 置顶 opens the same kind of pin: the wheel or a pinch zooms, Cmd+wheel or the bar sets the transparency, and the right-click menu is a system menu. 长截图 streams the selection through ScreenCaptureKit with every Tip window left out, so the blue frame and the panel never end up in the image.

Windows 11 uses Mica. Windows 10 uses classic DWM blur, not Acrylic, so dragging the settings window stays responsive. If blur is unavailable the window stays translucent. Drag a window from its header.

Config file: `%APPDATA%\app.tip.translate\config.json`.

To build from source on Windows instead:

```powershell
npm install
npm run models
npm run tauri dev
```

```powershell
$env:TIP_OPEN = "translate"
npm run tauri dev
```

### Check on Linux

Linux can typecheck the crate. WebKitGTK is required because Tauri links it there.

```bash
sudo apt install libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev librsvg2-dev patchelf build-essential
npm install
npm run models
cargo check --manifest-path src-tauri/Cargo.toml
cargo test --manifest-path src-tauri/Cargo.toml
npm run build
```

Hotkey and tray registration can fail in a headless session. The process keeps running and logs the failure. A Mac `.app` is not produced on Linux.

### Layout

```
src/                          React UI, one entry for every window
src-tauri/src/hotkey.rs       one shortcut per action; empty means unbound
src-tauri/src/clipboard.rs    macOS AX then Cmd+C; Windows Ctrl+C; both restore the clipboard
src-tauri/src/screenshot.rs   physical capture (DXGI, BitBlt, or CGDisplay)
src-tauri/src/dxgi.rs         warm Desktop Duplication outputs on Windows
src-tauri/src/native_overlay.rs  Windows GDI selection overlay
src-tauri/src/shot.rs         overlay session, crop, then OCR
src-tauri/src/inplace.rs      in-place translation window over the selection
src-tauri/src/geom.rs         multi-monitor coordinate mapping
src-tauri/src/ocr/mod.rs      PaddleOCR default, system OCR fallback
src-tauri/src/ocr/paddle/     PP-OCRv5 det, cls, rec (ONNX Runtime)
src-tauri/src/ocr/layout.rs   line merge and language pick
src-tauri/src/ocr/macos.rs    Apple Vision
src-tauri/src/ocr/windows.rs  Windows.Media.Ocr
src-tauri/models/             bundled det.onnx, cls.onnx, rec.onnx, dictionary
src-tauri/runtime/windows/    onnxruntime.dll shipped beside the exe
src-tauri/src/translate/mod.rs   lazy translate; primary, then one backup
src-tauri/src/translate/registry.rs  机器翻译 and AI 翻译 providers
src-tauri/src/window.rs       show / hide, panel placement, toast
src-tauri/src/config.rs       profiles, hotkeys, and OCR settings in JSON
src-tauri/src/tray.rs         tray icon; native menu on macOS, fallback on Windows
src-tauri/src/dock.rs         MyDockFinder monochrome tray glyph on Windows
src-tauri/src/traymenu.rs     Windows glass tray menu
```

`ping` returns `{ ok: true, version }`.

### Release notes

Before tagging a version, commit `release-notes/<version>.md`: plain-language, user-facing Markdown that the release workflow puts under `## 更新内容`. Tip shows only that part (everything above `## 下载`) in **设置 → version row**. How to write it and the supported syntax are under **发布说明** in the Chinese section.

### Roadmap

macOS selection is Accessibility selected text, then Cmd+C with pasteboard restore. Windows selection tries UI Automation, then Ctrl+C with one Ctrl+Insert retry and clipboard restore. The panel is shown after the copy. A miss comes back empty. A non-empty selection or screenshot translates immediately when **划词后自动翻译** is on, primary first and then one backup. Failures are logged under `%APPDATA%\app.tip.translate\logs\selection.log`.

Screenshot OCR is in this build. Windows grabs the desktop with warm DXGI Desktop Duplication and paints the overlay in a native window. macOS still freezes a bitmap into the webview. Selection is drag-only, and the overlay hides with no shrink animation before the panel appears. PaddleOCR is the default on Windows. Timings go to `%APPDATA%\app.tip.translate\logs\capture.log`. The translation is not drawn on the capture surface.

## 中文

### 在 macOS 上运行

安装 [Rust](https://rustup.rs)（stable，1.92 或更新）、Node.js 20+，以及 Xcode 命令行工具：

```bash
xcode-select --install
npm install
npm run models     # 下载 OCR 模型和 ONNX Runtime（约 26 MB，不在仓库里）
npm run tauri dev
```

`npm run tauri dev` 会按当前这台 Mac 编译。Apple Silicon 得到 arm64，不用额外指定 target。

关掉窗口不会退出。右键菜单栏图标（单色的 t 和四角取景框）打开菜单，左键没有动作。菜单是 **划词翻译**、**截图**、**截图翻译**、**截图原位翻译**、**截图 OCR**、**输入翻译**、**设置** 和 **退出**，已绑定的快捷键显示在右侧。退出走 **退出**。`tauri dev` 时进程也可能出现在程序坞。

默认快捷键是 **Cmd+Shift+T**（划词）、**Cmd+Option+A**（截图）、**Cmd+Option+S**（截图翻译）、**Cmd+Option+D**（截图原位翻译）和 **Cmd+Option+O**（截图 OCR）。**输入翻译** 和 **打开设置** 默认不绑定。在 **快捷键** 里修改，可以清除，重复的会拒绝，保存后立即生效。划词读取当前选中的文字并打开翻译浮窗。先走辅助功能 `AXSelectedText`。读不到时再发送 **Cmd+C**，读完粘贴板后**一定会恢复**原来的剪贴板。没读到就清空面板，包括上一次的译文，也不会请求翻译。不会留下上一次的选区，也不会把没变化的旧剪贴板当成这次的选区。**划词后自动翻译** 默认打开：划词或截图识别到文字就立刻翻译。新的一次捕获会丢掉还没返回的旧结果。在 **基础设置** 关掉后，只填原文。改完原文仍可点 **翻译**，或在文本框按 Ctrl+Enter（Mac 上 Cmd+Enter 也可以）。

截图翻译按下快捷键后冻结每块屏幕，画好再显示。拖出矩形后松开即确认，单击不会选中。没有工具栏，也没有改大小这一步。Esc 或右键退出。macOS 的 **截图** 会提示尚未支持，不会走进这个浮层。确认后浮层立刻消失，不缩放。**截图原位翻译** 把每行文字盖上周围的背景色，再把译文画在原来的位置。这个窗口可以拖动，Esc、点外面或 **关闭** 都会关掉。悬停时有 **复制译文**、**显示原文**（点一下切换，按住看原文）和 **关闭**。macOS 默认用 Apple Vision（准确模式，默认简体中文和英语，可在 **基础设置** 的 **识别语言** 里改）。在 **OCR 引擎** 里选 **PaddleOCR（离线，推荐）** 会用内置的 PP-OCRv5；需要把 `libonnxruntime.dylib`（ONNX Runtime 1.31）放在应用旁边，加载失败会自动改回 Vision。面板出现在选区旁边。**仅识别文字（复制）** 把文字放进剪贴板并提示一下。**识别后复制文字** 会在打开面板时也复制。截图需要「屏幕录制」权限。

### 设置

设置分成四页：**基础设置**（语言、划词后自动翻译、OCR 引擎、识别语言、识别后复制文字）、**引擎设置**、**快捷键**、**关于**。

**引擎设置** 分两组：**机器翻译**（百度翻译、腾讯翻译君、微软 Translator、DeepL（API））和 **AI 翻译**（OpenAI 兼容的接口地址、密钥、模型，以及可选请求头）。可以添加多个配置，每个有自己的名称。全应用只选一个 **主引擎** 和一个 **备用引擎**，两组可以混用。

划词，按 **Cmd+Shift+T**。面板打开后默认立刻翻译。先请求主引擎；连不上或服务返回错误时，自动再试一次备用引擎。本地配置填错不会改走备用。**微软 Translator** 走 Azure AI Translator v3。密钥必填，留空会提示填写，不再走必应网页翻译。区域或多服务资源要填 Azure 门户里的区域，全球资源留空。每条配置都有 **测试**，只用这一条把 “Hello, world” 译出来。百度翻译、腾讯翻译君和 DeepL（API）仍只保存配置，请求会失败并落到备用引擎。没选主引擎就不会翻译。`npm run dev` 的浏览器预览可以改同一套设置（存在 `localStorage`），但那里的 **翻译** 和 **测试** 不会访问网络。

AI 接口地址写到 `/v1`，例如 `https://api.deepseek.com/v1` 或 `http://127.0.0.1:11434/v1`。Ollama 的密钥可以填 `ollama`。密钥写在本机 `config.json`。

没有辅助功能权限时应用仍然能启动，但快捷键和划词不会成功。

1. 打开 **系统设置 → 隐私与安全性 → 辅助功能**。
2. 打开 **Tip**。`npm run tauri dev` 时要勾选的是 `src-tauri/target/debug/tip`。
3. 如果快捷键没反应，或面板显示没有读到文字，把启动它的终端（Terminal、iTerm 或 Cursor）也打开，然后重新执行 `npm run tauri dev`。

本地开发不需要额外的 entitlement。Tip 不开沙盒。发布签名用 `src-tauri/Entitlements.plist`，里面没有打开 App Sandbox。辅助功能是系统隐私开关，不是 Tauri capability。

快捷键保存在配置里，保存后会重新注册。

启动时打开窗口：

```bash
TIP_OPEN=translate npm run tauri dev
```

`TIP_OPEN` 可以是 `translate`、`settings`、`overlay`、`main`。

在 Mac 上打发布包：

```bash
npm run tauri build
```

产物在 `src-tauri/target/release/bundle/macos/Tip.app`。

配置文件：`~/Library/Application Support/app.tip.translate/config.json`。

只看界面、不启桌面壳：

```bash
npm run dev
```

浏览器打开 `http://127.0.0.1:1420`。预览把设置放在 `localStorage`。

#### 这一版在 macOS 上的边界

- **划词。** macOS 已读 `AXSelectedText`，失败再 Cmd+C 并恢复粘贴板。Windows 先试 UI Automation，再 Ctrl+C（序号不变时再试一次 Ctrl+Insert）并恢复剪贴板。面板在复制完成之后才出现。
- **截图 OCR。** macOS 用 `CGDisplayCreateImage` 抓每块屏幕。默认识别是 Vision，需要屏幕录制权限。把 `libonnxruntime.dylib` 放在应用旁边时也可以跑 PaddleOCR。Linux 能跑坐标、换行，以及（有 ONNX Runtime 动态库时）Paddle 测试，但不能截图。

### 在 Windows 上安装

安装包没有签名。SmartScreen 会提示「Windows 已保护你的电脑」。点 **更多信息**，再点 **仍要运行**。

`Tip_0.1.0_x64-setup.exe` 是当前用户的 NSIS 安装包。机器上没有 WebView2 时，安装程序会下载引导程序并装上（需要网络）。Windows 11 通常已经带了。`tip-portable.zip` 是免安装包：`tip.exe` 和同目录的 `onnxruntime.dll`、`onnxruntime_providers_shared.dll`。PP-OCRv5 模型编进了 exe。这个压缩包不会安装 WebView2。只有 exe、没有 DLL 时仍能打开，并自动改用系统 OCR。

程序停在通知区域。右键图标打开菜单，左键没有动作。菜单是 **划词翻译**、**截图**、**截图翻译**、**截图原位翻译**、**截图 OCR**、**输入翻译**、**设置** 和 **退出**。Windows 上这是一块圆角毛玻璃，快捷键在右侧的键帽里；窗口打不开时自动改用系统菜单，快捷键写在文字后面。macOS 仍是系统菜单。退出走 **退出**。关掉窗口不会退出。

**基础设置** 里有 **托盘图标样式**。默认是 **自动（检测 MyDockFinder）**：大约每 10 秒查找 `Mydock.exe`、`Dock_64.exe`、`Dockmod.exe` 或 `Dockmod64.exe`，并读取该进程旁边的 `config.ini`。MyDockFinder 在运行时，托盘换成更粗的单色取景框 t，按托盘 DPI 逐档对齐像素，画成 16、20、24、32、40 或 48。macOS 菜单栏模板仍是较细的那一版。`darkmode=1` 用白色。`autocolor=1` 或没有这项时，取主屏幕右上角壁纸的亮度，暗条用白、亮条用黑，并带一点滞后。否则跟随 `SystemUsesLightTheme`。**彩色** 保持原来的图标。**单色白** 和 **单色黑** 即使没开 MyDockFinder 也用对应字形。图标项不会重建，所以在 MyDockFinder 顶栏里右键仍会打开毛玻璃菜单。检测结果和选中的颜色写在 `capture.log`。壁纸取样不走截图那条路径。

默认快捷键是 **Ctrl+Shift+T**（划词）、**Ctrl+Alt+A**（截图）、**Ctrl+Alt+S**（截图翻译）、**Ctrl+Alt+D**（截图原位翻译）和 **Ctrl+Alt+O**（截图 OCR）。**输入翻译** 和 **打开设置** 默认不绑定，可在 **快捷键** 里改。留空就是不绑定。保存后马上注册，托盘菜单一起更新。划词先试 UI Automation 的文本选区。Cursor 这类 Electron 应用通常读不到，于是最多等 400 毫秒，直到 Ctrl、Shift、Alt 和 Win 都松开。若仍按着，就补发这些键的松开，再发送带扫描码的 **Ctrl+C**。然后最多 600 毫秒轮询剪贴板序号，只有序号变了才读取 Unicode 文本。序号没变就再试一次 **Ctrl+Insert**。读完后稍等一下，再把原来的剪贴板写回去（文本，以及其他能复制的格式）。翻译面板在这次复制结束之前不会显示，避免抢走焦点。没读到就清空面板，包括上一次的译文，也不会请求翻译。读到文字且 **划词后自动翻译** 打开时立刻翻译。每次尝试追加到 `%APPDATA%\app.tip.translate\logs\selection.log`。

截图翻译按下快捷键后立刻冻结每块显示器，包括在主屏左边或上边、缩放不同的屏幕。Windows 用启动时就建好的 DXGI Desktop Duplication 取当前帧，失败再 BitBlt（不用 `CAPTUREBLT`）。画面直接画进每块屏幕上预先建好的原生置顶窗口，第一帧就是冻结的图，不再把整屏 BMP 送进 WebView。变暗、选区、尺寸、十字线和放大镜都在这个窗口里画。选区只能拖出来，松开鼠标即确认，单击不会选中窗口。没有工具栏，也没有改大小。Esc 或右键退出。关掉了 DWM 的显示/隐藏过渡，所以不会放大出现，确认后也不会缩小收起。原生窗口建不起来时才退回网页浮层。从托盘菜单进入时，菜单先 `ShowWindow(SW_HIDE)` 再 `DwmFlush()` 一次，然后立刻截图。**Ctrl+Alt+S** 打开翻译面板。**Ctrl+Alt+D** 把译文画在冻结的截图上。**Ctrl+Alt+O** 只识别并复制，然后提示一下。瞄准和拖动时，光标旁有放大镜（像素、坐标、RGB）。确认后浮层马上隐藏，翻译面板在还不可见时就移到选区旁边，再原样显示，没有从截图缩进去的动画。耗时写在 `%APPDATA%\app.tip.translate\logs\capture.log`。`hotkey_to_visible_ms` 是从按下到浮层显示，`capture_ms` 带 `method=dxgi` 或 `method=bitblt`，`paint_ms` 是把冻结画面画上屏幕的时间，`menu_hide_ms` 是托盘菜单从屏幕上消失的时间（热键路径为 0）。选区按物理像素截取。默认识别是随应用打包的 PP-OCRv5（mobile 检测、方向、识别）和 ONNX Runtime 1.31 CPU，离线读取中英混排。过小的选区会先放大再检测。`onnxruntime.dll` 加载失败时自动改用 `Windows.Media.Ocr`（Windows 10 1809 就有，19044 可以用）并提示。系统 OCR 从系统语言列表里选，优先简体中文，其次英语；也可以在 **识别语言** 里指定。如果没装该语言的光学字符识别，提示会说明：打开 **设置 → 时间和语言 → 语言**，进入该语言的 **选项**，下载 **光学字符识别**。Windows 11 在 **设置 → 时间和语言 → 语言和区域**。引擎在 **OCR 引擎** 里切换。默认不走云端 OCR。

**截图**（默认 **Ctrl+Alt+A**，可在 **快捷键** 里改）走同一条冻结。拖出矩形后松开，选区留在屏幕上，并出现一块玻璃工具栏，而不是直接确认。工具栏默认没有选中的工具。在选区里拖动会移动选区，边缘和四角改大小，旁边有尺寸。工具有矩形、椭圆、箭头、直线、画笔、荧光笔、马赛克、文字和序号标注。下面一排是红 `#ef4444`、橙 `#f97316`、黄 `#eab308`、绿 `#22c55e`、蓝 `#3b82f6`、白 `#ffffff`、黑 `#18181b`，接着是自定义调色板（Windows 上打开系统颜色对话框，并记住上次的自定义颜色），再是细、中、粗三档（2、4、8 像素；文字工具上这三档是字号）。Ctrl+Z 撤销，Ctrl+Y 和 Ctrl+Shift+Z 重做（macOS 上是 Cmd+Z 和 Cmd+Shift+Z）。矩形和椭圆只能在描边大约 6 像素的边上或手柄上抓住，直线、箭头和画笔只在笔画附近抓住，所以点在方框里面会开始新的标注。Ctrl+C 复制选中的标注，没选中时仍复制整张图。Ctrl+V 贴出一份，偏移大约 16 像素并限制在选区内，Ctrl+D 同样再制一份。内部剪贴板是空的时 Ctrl+V 什么也不做。点在边上选中标注，Delete 或 Backspace 删除，并且可以撤销。文字框打开时这些键只改文字：Enter 确认，Shift+Enter 换行，第一次 Esc 结束文字，不会复制或关闭。没有文字框时，Enter 或双击把合成后的图放进剪贴板并关闭。Ctrl+S 弹出保存对话框，记住上次的文件夹，默认是图片\\Tip，文件名带时间戳。置顶把截图钉成带细边框的置顶窗口：拖动移动，滚轮缩放；鼠标移上去时右上角出现关闭按钮，下面沿右边是一根透明度条。往上拖越透明（默认 0，100 为全透明），Ctrl+滚轮也一样。只有图片和边框变透明，透明度条和关闭按钮一直看得见，全透明时也能拖动。Ctrl+C 复制，Esc 或双击关闭。右键菜单可以复制、保存、调边框（无、细、中、粗和六种颜色，下一次置顶沿用上次的选择）和透明度，或关闭。长截图会收起编辑器，在选区外画一圈蓝框；用滚轮往下滚动下面的窗口，新露出的行会拼接上去（吸顶和吸底的栏只保留一份，右边缘不参与比对，滚动条移动不影响拼接）。旁边的面板显示拼接预览，可以复制、保存、置顶或取消，Esc 取消。蓝框和面板不会被截进图里。识别文字把带标注的区域交给现有的 OCR。翻译走截图原位翻译，用选区里的原始画面，译文盖在屏幕上同一位置。笔画、移动和缩放都限制在选区里；之后把选区缩小，绘制会裁到选区边缘。Esc 在拖选和编辑时都会取消；文字框打开时要再按一次。选区外右键直接取消、不复制；选区内右键删掉光标下的标注。还没有选区时右键也取消。标注画在原始像素上，4K 截图就按 4K 导出。编辑留在原来的原生窗口里，从选区切到标注不会闪一下。**录屏**（默认 **Ctrl+Alt+R**，再按一次停止）用同一个选区浮层：拖出区域，或单击录整个屏幕。红框标出区域，旁边的控制条有计时、暂停、画笔（在录制的屏幕上打开屏幕画板）、系统声音、麦克风、完成和放弃；红框和控制条都不会被录进去。画面来自 DXGI 桌面复制并画上鼠标，在 GPU 上裁出选区，再用 Media Foundation 编码成 H.264/AAC MP4。开始前先倒计时 3 秒。在 基础设置 → 录屏 里可以调分辨率（按短边：原始、1440p、1080p、720p，不会放大）、画质和帧率（24、30、60），默认 1080p、60 帧。点完成后选择保存位置（默认 视频\Tip）。**屏幕画板**（**Ctrl+Alt+B**）在光标所在屏幕上盖一层透明画板：画笔、荧光笔、直线、箭头、矩形、椭圆、橡皮擦，七种颜色、三档粗细，撤销/重做、清空。鼠标模式下点击会穿过画板操作桌面，笔迹保留；工具条不会被截进共享画面和录屏，别人只看到笔迹。**便签**（**Ctrl+Alt+N**）在光标附近新建一张便签，默认置顶；点置顶按钮取消置顶后便签仍留在桌面上。点编辑按钮或双击编辑文字和颜色；内容、位置和大小存在 `notes.json`，下次启动自动恢复。**隔空互联**（两台电脑共享剪贴板）先在托盘菜单和设置里预留入口，需要账号和服务器，暂未实现。macOS 上 **截图** 在网页浮层上跑同一个编辑器，Ctrl 换成 Cmd。置顶同样钉成置顶窗口：滚轮或双指捏合缩放，Cmd+滚轮或透明度条调透明度，右键菜单是系统菜单。长截图用 ScreenCaptureKit 只取选区画面，并排除 Tip 的所有窗口，所以蓝框和面板不会被截进图里。

Windows 11 用 Mica。Windows 10 用经典 DWM 模糊，不用 Acrylic，避免拖动设置窗口时卡顿。模糊不可用时窗口保持半透明。拖动窗口请按住标题区域。

配置文件：`%APPDATA%\app.tip.translate\config.json`。

在 Windows 上从源码运行：

```powershell
npm install
npm run models
npm run tauri dev
```

```powershell
$env:TIP_OPEN = "translate"
npm run tauri dev
```

### 在 Linux 上检查

Linux 可以做类型检查。需要 WebKitGTK，是因为 Tauri 在 Linux 上会链接它。

```bash
sudo apt install libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev librsvg2-dev patchelf build-essential
npm install
npm run models
cargo check --manifest-path src-tauri/Cargo.toml
cargo test --manifest-path src-tauri/Cargo.toml
npm run build
```

没有桌面会话时，热键和托盘注册可能失败。进程会记下失败并继续运行。Linux 上打不出 Mac 的 `.app`。

### 目录

见上面的英文布局。`ping` 返回 `{ ok: true, version }`。

### 发布说明

发布说明就是 GitHub Release 的正文，用 **Markdown** 写。它分两段：

| 段落 | 从哪来 | 谁看得到 |
| --- | --- | --- |
| `## 更新内容` | 打 tag 前提交的 `release-notes/<版本号>.md`，例如 `release-notes/0.1.2.md` | **Tip 客户端「发现新版本」里**，也显示在 GitHub 上 |
| `## 下载` 及以后 | `release.yml` 自动生成的下载和 macOS 安装步骤 | 只在 GitHub 上 |

客户端只显示第一个 `## 下载` 标题之前的内容（服务器截一次，客户端再截一次）。正文里用两行 `<!-- -->` 注释标出了这个范围，注释在 GitHub 和客户端都不显示。`## 更新内容` 这个标题客户端会省掉，因为卡片上已经写着「发现新版本」。服务器最多给客户端 2000 字，按整行截断。

**发版步骤**

1. 写 `release-notes/<版本号>.md`，和代码一起提交。
2. 打 tag 推送：`git tag v0.1.2 && git push origin v0.1.2`。`release.yml` 把这个文件放进 `## 更新内容`，构建完自动发布。文件不存在时，构建日志里会有警告，用户只会看到「修复了一些已知问题，优化了性能和稳定性」。
3. 在后台发布这个版本。说明是**发布时**存下的；之后再改 GitHub 上的正文，要在后台把这个版本再发布一次，客户端才会看到新说明。

**怎么写：更新说明是给用户看的**

- 说用户能感觉到的变化：多了什么、哪里更好用了、哪个问题不会再出现。
- 用简单易懂的大白话，一条一句，不超过一行。
- 不写代码、文件名、函数名、框架或技术名词，不写「重构」「改了某某模块」「升级依赖」。
- 实在没有可说的功能，就写通用的话，例如「修复了一些已知问题」「优化了性能和稳定性」「改进了界面细节」。
- 按 `### 新增`、`### 优化`、`### 修复` 分组，没有内容的小节整段删掉。文件里不要再写 `## 更新内容`，工作流会自己加。

| 不要这样写 | 这样写 |
| --- | --- |
| 重构 `annotate.rs` 的命中测试，新增 `Hit::ShapeEnd` | 选中箭头后，直接拖动两端就能改方向和长短 |
| `hide_for_capture` 前加 `DwmFlush` | 修复从菜单截图时，偶尔会把菜单一起截进去的问题 |
| 升级 tauri、调整 CI 缓存 | 修复了一些已知问题，优化了性能和稳定性 |

`release-notes/0.1.2.md` 是一个完整的例子：

```markdown
### 新增
- 在 Tip 里直接更新：点「更新」下载新版本，下完点「重启并更新」就好

### 优化
- 箭头更好看，画笔更顺滑，拖动选区更跟手

### 修复
- 修复荧光笔点一下会留下一个调不了大小的方块
```

**支持的语法**

只用下面这些，其余的会按原文显示：

- 标题 `###`
- 列表 `-`、`1.`，缩进两格是子项，最多三层
- 段落和换行（单个换行就是换行）
- `**粗体**`、`*斜体*`、`~~删除线~~`
- 链接 `[文字](https://…)`，点了用浏览器打开；只认 `http://` 和 `https://`
- 引用 `>`、分隔线 `---`

不要写 HTML：客户端不渲染 HTML，标签会被去掉，只留文字。图片只显示替代文字。`<!-- 注释 -->` 两边都不显示，可以留给自己看。

**客户端怎么更新**

点「更新」会在窗口里下载安装包，下完后点「重启并更新」。Windows 静默运行安装包（`/P /UPDATE /R`），装完自动重新打开 Tip；macOS 从 dmg 里把 Tip.app 换掉再打开。**设置 → 通用 → 自动下载最新安装包**（默认开）打开时，电脑一分钟没有操作就会自动下载。

### 路线

macOS 划词已经接上：辅助功能选中文本，再 Cmd+C 并恢复粘贴板。Windows 先试 UI Automation，再 Ctrl+C，序号不变时再试 Ctrl+Insert，并恢复剪贴板。面板在复制完成之后才显示。失败就空着，不请求翻译。读到文字且 **划词后自动翻译** 打开时立刻请求，先主引擎，再试一次备用。截图 OCR 也走这个开关。诊断日志在 `%APPDATA%\app.tip.translate\logs\selection.log`。

截图 OCR 已经接上：Windows 用 DXGI 抓当前帧，画进原生浮层。macOS 仍把画面画进网页浮层。选区只能拖出来，松开确认。确认后浮层立刻关掉，没有缩小动画。Windows 默认 PaddleOCR。耗时在 `%APPDATA%\app.tip.translate\logs\capture.log`。**截图原位翻译**（默认 Ctrl+Alt+D）会把译文画在截图上。

## macOS 安装与签名

macOS 安装包用一张自签名根证书签名，不经过 Apple 公证。这样做的好处是：**升级后「辅助功能」「屏幕录制」的授权不会丢**。

首次安装需要三步：

1. 打开 dmg，把 Tip 拖进「应用程序」；
2. 导入 `signing/tip-signing-root.crt`，双击展开证书，把「使用此证书时」设为「始终信任」，输一次管理员密码；
3. 终端执行一次 `xattr -cr /Applications/Tip.app`，然后正常打开。

之后每次更新在应用里点「重启并更新」即可，不用重复上面的步骤。

## 许可证

Tip 以 **GNU Affero General Public License v3.0**（AGPL-3.0-only）发布，全文见 [`LICENSE`](LICENSE)。

你可以自由使用、修改、分发，也可以商用；但如果分发修改版，必须以同一许可证公开源代码。修改版如果作为网络服务提供，也要向使用者提供源代码。

几点说明：

- **官方构建**：官方发布的安装包用 `Tip Signing Root` 签名，并在启动时校验签名（`TIP_OFFICIAL_BUILD=1`）。从源码自行构建不会触发这个校验，也不会禁止调试器附加。
- **不在本仓库的内容**：云翻译后端、签名私钥、发布用的证书密码，以及 OCR 模型和 ONNX Runtime（用 `npm run models` 下载）。应用可以指向自己的服务器（`TIP_SERVER`），也可以只用本地引擎和自配密钥。
- **官方安装包**：<https://tip.luapex.com/>。
- **商标**：AGPL 只授权代码，不授权「Tip」名称和图标；修改版请换一个名字和图标，避免被当成官方版本。

## License

Tip is released under the **GNU Affero General Public License v3.0** (AGPL-3.0-only); see [`LICENSE`](LICENSE).

You may use, modify and redistribute it, including commercially. A modified version you distribute must be released under the same licence, and if you run it as a network service, its users must be offered the source.

Official builds are signed with `Tip Signing Root` and check that signature at startup (`TIP_OFFICIAL_BUILD=1`); builds from source skip that check. The cloud backend, the signing key and the certificate password are not part of this repository. The licence covers code only, not the Tip name or icon.
