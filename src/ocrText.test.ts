import assert from "node:assert/strict";
import test from "node:test";
import { joinLines, toAscii, transformOcrText } from "./ocrText.ts";

test("取消换行 adds a space only between Latin runs", () => {
  assert.equal(joinLines("The quick brown\nfox jumps"), "The quick brown fox jumps");
  assert.equal(joinLines("下周三之前把\n多语言界面文案"), "下周三之前把多语言界面文案");
  assert.equal(joinLines("合进 main\n分支"), "合进 main分支");
  assert.equal(joinLines("well-\nknown"), "well-known");
});

test("取消换行 keeps blank lines as paragraph breaks", () => {
  assert.equal(joinLines("one\ntwo\n\n  three\nfour\n"), "one two\nthree four");
  assert.equal(joinLines("a\r\nb"), "a b");
});

test("强制英文符号 maps full-width punctuation to ASCII", () => {
  assert.equal(toAscii("你好，世界。（测试）：“引号”！"), '你好,世界.(测试):"引号"!');
  assert.equal(toAscii("ＡＢＣ１２３　——…"), "ABC123 -...");
  assert.equal(toAscii("plain ascii, kept."), "plain ascii, kept.");
});

test("options apply to the raw text and off returns it unchanged", () => {
  const raw = "第一行，\n第二行。";
  assert.equal(transformOcrText(raw, { joinLines: false, ascii: false }), raw);
  assert.equal(transformOcrText(raw, { joinLines: true, ascii: true }), "第一行,第二行.");
});
