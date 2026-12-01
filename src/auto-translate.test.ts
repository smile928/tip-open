import assert from "node:assert/strict";
import test from "node:test";
import {
  captureStartsTranslation,
  liveAnnotateHotkey,
  liveHotkey,
  liveInplaceHotkey,
  liveOcrCopyHotkey,
  liveOcrEngine,
  liveScreenshotHotkey,
  normalizeConfig,
  validateConfig,
} from "./defaults.ts";

test("only a real non-empty capture auto-translates", () => {
  assert.equal(captureStartsTranslation(true, "Hello", "selection"), true);
  assert.equal(captureStartsTranslation(true, "Hello", "clipboard-fallback"), true);
  assert.equal(captureStartsTranslation(false, "Hello", "selection"), false);
  assert.equal(captureStartsTranslation(true, "   ", "selection"), false);
  assert.equal(captureStartsTranslation(true, "", "empty"), false);
  assert.equal(captureStartsTranslation(true, "Hello", "empty"), false);
  assert.equal(captureStartsTranslation(true, "Hello", "sample"), false);
  assert.equal(captureStartsTranslation(true, "你好", "ocr"), true);
  assert.equal(captureStartsTranslation(false, "你好", "ocr"), false);
});

test("a missing switch migrates to on, and false stays off", () => {
  assert.equal(normalizeConfig({}).autoTranslateOnSelection, true);
  assert.equal(normalizeConfig({ autoTranslateOnSelection: false }).autoTranslateOnSelection, false);
  assert.equal(normalizeConfig({ autoTranslateOnSelection: true }).autoTranslateOnSelection, true);
  const migrated = normalizeConfig({});
  assert.equal(migrated.annotateHotkey, liveAnnotateHotkey());
  assert.equal(migrated.annotateSaveDir, "");
  assert.equal(migrated.screenshotHotkey, liveScreenshotHotkey());
  assert.equal(migrated.inplaceHotkey, liveInplaceHotkey());
  assert.equal(migrated.ocrCopyHotkey, liveOcrCopyHotkey());
  assert.equal(migrated.typeHotkey, "");
  assert.equal(migrated.settingsHotkey, "");
  assert.equal(normalizeConfig({ hotkey: "" }).hotkey, "");
  assert.equal(migrated.ocrLanguage, "auto");
  assert.equal(migrated.ocrAutoCopy, false);
  assert.equal(migrated.ocrEngine, liveOcrEngine());
  assert.equal(normalizeConfig({ ocrAutoCopy: true, ocrLanguage: "en" }).ocrLanguage, "en");
  assert.equal(normalizeConfig({ ocrAutoCopy: true }).ocrAutoCopy, true);
  assert.equal(normalizeConfig({ ocrEngine: "system" }).ocrEngine, "system");
  assert.equal(normalizeConfig({ ocrEngine: "cloud" }).ocrEngine, liveOcrEngine());
  assert.equal(normalizeConfig({}).trayIconStyle, "auto");
  assert.equal(normalizeConfig({ trayIconStyle: "white" }).trayIconStyle, "auto", "a style picked before stays out of the way");
  assert.notEqual(liveHotkey(), liveScreenshotHotkey());
  assert.throws(
    () =>
      validateConfig(
        normalizeConfig({
          hotkey: "Ctrl+Alt+S",
          screenshotHotkey: "Ctrl+Alt+S",
          ocrCopyHotkey: "Ctrl+Alt+O",
        }),
      ),
    /互不相同/,
  );
});
