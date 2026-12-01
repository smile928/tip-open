# Tip

<p>
  <a href="LICENSE"><img alt="License: AGPL-3.0" src="https://img.shields.io/badge/license-AGPL--3.0-blue"></a>
  <img alt="Platforms" src="https://img.shields.io/badge/platform-macOS%20%7C%20Windows-lightgrey">
  <a href="https://tip.luapex.com/"><img alt="Website" src="https://img.shields.io/badge/website-tip.luapex.com-2ea44f"></a>
</p>

**One tray icon instead of a pile of small tools.** Selection translation, in-place screenshot translation, offline OCR, annotation, long screenshots, screen recording, a drawing board, sticky notes and to-dos — all from a hotkey.

English · [简体中文](#简体中文)

![Tip](docs/assets/poster.jpg)

## What it does

- **Selection translation** — press one hotkey on selected text and a panel opens beside it. Reads the accessibility selection first, falls back to copy-and-restore, and never leaves your clipboard changed.
- **Screenshot translation** — freeze the screen, drag a rectangle, and read the translation. *In-place translation* paints the translated text over the original.
- **Offline OCR** — PaddleOCR runs locally. Screenshots never leave the machine; only text you choose to translate is sent to your engine.
- **Super shortcut** — hold `Ctrl` + `Alt` (Windows) or `Cmd` + `Shift` (macOS) and left-click anywhere; every tool appears in a ring around the cursor.
- **Engines** — Baidu, Tencent, Microsoft Translator, DeepL, and any OpenAI-compatible endpoint (DeepSeek, Ollama, …), with a primary and a backup engine.
- **Also included** — annotation, long screenshot, screen recording, drawing board, sticky notes and a to-do panel with natural-language dates, a timeline and weekly reports.

## Download

Get the official installers from **<https://tip.luapex.com/>**.

- **Windows 10 / 11 (64-bit)** — `Tip_*_x64-setup.exe`
- **macOS (Apple silicon: M1–M4)** — `Tip_*_aarch64.dmg`

Intel Macs are not supported. macOS needs **Accessibility** (selection) and **Screen Recording** (capture) permission. Windows SmartScreen may warn because the installer is not code-signed yet: choose *More info → Run anyway*.

## Build from source

Requirements: Rust stable 1.92+, Node.js 20+, and the platform toolchain (Xcode Command Line Tools on macOS, Visual Studio Build Tools on Windows; on Linux, WebKitGTK).

```bash
npm install
npm run models     # downloads the OCR models and ONNX Runtime (~26 MB, not in this repo)
npm run tauri dev
```

Build an installer with `npm run tauri build`. The OCR models and `onnxruntime.dll` are downloaded by `npm run models` from the official site and verified by SHA-256; see [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md).

### Cloud features in source builds

This repository ships **without a cloud backend**. `DEFAULT_SERVER` is empty, so account sign-in, built-in translation, sync and subscriptions are off unless you point the app at your own server:

```bash
TIP_SERVER=https://your-server.example npm run tauri dev
```

Everything local — selection, capture, OCR, annotation, recording, notes and to-dos — works without a server. You can also add your own engine keys in Settings.

Official installers are signed with the project's own certificate and check that signature at startup (`TIP_OFFICIAL_BUILD=1`). Builds from source skip that check, so a modified copy runs normally.

## License

Tip is released under the **GNU Affero General Public License v3.0** (AGPL-3.0-only); see [`LICENSE`](LICENSE). You may use, modify and redistribute it, including commercially. A modified version you distribute must be released under the same licence, and if you run it as a network service its users must be offered the source.

The licence covers code only. The **Tip name and icon are not licensed** — forks should use their own name and icon. The cloud backend, the signing key and the certificate password are not part of this repository.

---

## 简体中文

**一个托盘图标，代替一堆小工具。** 划词翻译、截图原位翻译、离线 OCR、标注、长截图、录屏、画板、便签和待办，按一下快捷键就能用。

[English](#tip) · 简体中文

![Tip](docs/assets/poster.jpg)

### 功能

- **划词翻译** —— 选中文字按一个快捷键，面板贴着选区打开。优先读辅助功能里的选中文本，读不到就复制再还原，不会改动你的剪贴板。
- **截图翻译** —— 先冻结屏幕再框选，松手即识别翻译。**原位翻译**把译文直接盖回原文的位置。
- **离线 OCR** —— PaddleOCR 在本机运行，截图不出电脑；只有你主动翻译时，识别出的文字才会发给你选择的引擎。
- **超级快捷键** —— Windows 按住 `Ctrl` + `Alt`、Mac 按住 `Cmd` + `Shift` 点一下左键，所有工具围着光标展开。
- **翻译引擎** —— 百度、腾讯、微软、DeepL，以及任意 OpenAI 兼容接口（DeepSeek、Ollama 等），可设主引擎和备用引擎。
- **还有** —— 截图标注、长截图、录屏、屏幕画板、便签，以及支持自然语言日期的待办、时间线和周报。

### 下载

官方安装包在 **<https://tip.luapex.com/>**。

- **Windows 10 / 11（64 位）** —— `Tip_*_x64-setup.exe`
- **macOS（Apple 芯片 M1–M4）** —— `Tip_*_aarch64.dmg`

不支持 Intel 芯片的 Mac。macOS 需要「辅助功能」（划词）和「屏幕录制」（截图）权限。Windows 安装包暂未做代码签名，SmartScreen 提示时点「更多信息 → 仍要运行」。

### 从源码构建

需要 Rust stable 1.92+、Node.js 20+，以及对应平台的工具链（macOS 装 Xcode 命令行工具，Windows 装 Visual Studio Build Tools，Linux 需要 WebKitGTK）。

```bash
npm install
npm run models     # 下载 OCR 模型和 ONNX Runtime（约 26 MB，不在仓库里）
npm run tauri dev
```

`npm run tauri build` 生成安装包。模型和 `onnxruntime.dll` 由 `npm run models` 从官网下载并校验 SHA-256，来源见 [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md)。

#### 源码版的云功能

本仓库**不含云端后端**。`DEFAULT_SERVER` 是空的，登录、内置翻译、同步和订阅默认不可用；要用的话把它指向你自己的服务器：

```bash
TIP_SERVER=https://your-server.example npm run tauri dev
```

本地功能——划词、截图、OCR、标注、录屏、便签、待办——不需要服务器。也可以在设置里填自己的引擎密钥。

官方安装包用项目自己的证书签名，启动时会校验（`TIP_OFFICIAL_BUILD=1`）；从源码构建不会触发校验，改过的版本可以正常跑。

### 许可证

Tip 以 **GNU Affero General Public License v3.0**（AGPL-3.0-only）发布，全文见 [`LICENSE`](LICENSE)。你可以自由使用、修改、分发，也可以商用；分发修改版必须以同一许可证开源，作为网络服务提供时还要向使用者提供源码。

许可证只覆盖代码，**「Tip」名称和图标不授权**，修改版请换自己的名字和图标。云端后端、签名私钥和证书密码不在本仓库中。
