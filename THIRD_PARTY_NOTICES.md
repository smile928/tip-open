# Third-party notices

Tip includes or links the following third-party components. Their licences apply
to those parts; the rest of Tip is AGPL-3.0-only (see `LICENSE`).

## Bundled models

- **PaddleOCR PP-OCRv5** detection/classification/recognition models
  (`src-tauri/models/*.onnx`, `ppocrv5_dict.txt`) — Apache License 2.0,
  © PaddlePaddle Authors. <https://github.com/PaddlePaddle/PaddleOCR>

## Bundled runtime

- **ONNX Runtime** (`src-tauri/runtime/windows/onnxruntime.dll`) — MIT License,
  © Microsoft Corporation. <https://github.com/microsoft/onnxruntime>

## Vendored crates

- **wry**, **tao**, **tray-icon** (`src-tauri/vendor/`) — MIT or Apache-2.0.
  Each directory carries its own `LICENSE-MIT`, `LICENSE-APACHE` and
  `LICENSE.spdx`.

## npm and Rust dependencies

Other dependencies keep their own licences; see `package-lock.json` and
`src-tauri/Cargo.lock`. Run `cargo metadata` or `npm ls` for the full list.
