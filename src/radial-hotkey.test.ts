import assert from "node:assert/strict";
import test from "node:test";

import { defaultConfig, validateConfig } from "./defaults.ts";

test("超级快捷键 takes a Cmd+Click chord", () => {
  const config = { ...defaultConfig, radialHotkey: "Cmd+Click" };
  validateConfig(config);
});

test("超级快捷键 still refuses a bare click", () => {
  const config = { ...defaultConfig, radialHotkey: "Click" };
  assert.throws(() => validateConfig(config), /无法识别/);
});

test("超级快捷键 still takes a keyboard combo", () => {
  const config = { ...defaultConfig, radialHotkey: "Ctrl+Alt+Space" };
  validateConfig(config);
});
