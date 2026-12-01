#!/usr/bin/env bash
# Download the OCR models and the ONNX Runtime DLL that are not kept in this
# repository (about 26 MB). They are Apache-2.0 / MIT third-party binaries; see
# THIRD_PARTY_NOTICES.md.
#
# Usage: npm run models   (or: bash scripts/fetch-models.sh)
set -euo pipefail

cd "$(dirname "$0")/.."

URL="${TIP_MODELS_URL:-https://tip.luapex.com/downloads/tip-ocr-models.zip}"
SHA256="${TIP_MODELS_SHA256:-84c2a921a9ecfb0422c4941c5c4573c1b56e027a785603f1cffa7fbf4dc5ae74}"

tmp="$(mktemp -t tip-models.XXXXXX.zip)"
trap 'rm -f "$tmp"' EXIT

echo "下载 $URL"
curl -fL --retry 3 --connect-timeout 20 -o "$tmp" "$URL"

if command -v sha256sum >/dev/null 2>&1; then
  echo "$SHA256  $tmp" | sha256sum -c -
elif command -v shasum >/dev/null 2>&1; then
  echo "$SHA256  $tmp" | shasum -a 256 -c -
else
  echo "找不到 sha256sum / shasum，跳过校验" >&2
fi

mkdir -p src-tauri
if command -v unzip >/dev/null 2>&1; then
  unzip -oq "$tmp" -d .
elif command -v python3 >/dev/null 2>&1; then
  python3 -c "import sys,zipfile; zipfile.ZipFile(sys.argv[1]).extractall('.')" "$tmp"
elif command -v powershell.exe >/dev/null 2>&1; then
  powershell.exe -NoProfile -Command "Expand-Archive -LiteralPath '$(cygpath -w "$tmp" 2>/dev/null || echo "$tmp")' -DestinationPath '.' -Force"
else
  echo "需要 unzip 或 python3 才能解压" >&2
  exit 1
fi

echo "已放到 src-tauri/models 和 src-tauri/runtime"
