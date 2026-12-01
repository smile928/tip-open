import assert from "node:assert/strict";
import test from "node:test";
import { clientNotes, inline, parseNotes, plain } from "./releaseNotes.ts";

const RELEASE = [
  "## 更新内容",
  "",
  "<!-- 写给自己：截图那块要单独测 -->",
  "### 新增",
  "- 截图标注：选中箭头后可**拖动两端**",
  "- 荧光笔可以调粗细，见 `设置 → 截图`",
  "  - 细、中、粗三档",
  "",
  "### 修复",
  "1. 从菜单截图偶尔截到菜单 https://github.com/smile928/tip/pull/42",
  "2. 更新说明按 [Markdown](https://docs.github.com/zh) 显示",
  "",
  "## 下载",
  "",
  "- **Windows**：`Tip_*_x64-setup.exe`，双击安装。",
  "",
  "## macOS 首次打开",
  "",
  "```",
  "xattr -cr /Applications/Tip.app",
  "```",
].join("\n");

test("the client keeps what changed and leaves the install steps on GitHub", () => {
  const notes = clientNotes(RELEASE);
  assert.ok(notes.startsWith("## 更新内容"));
  assert.ok(notes.endsWith("[Markdown](https://docs.github.com/zh) 显示"));
  assert.ok(!notes.includes("写给自己"));
  assert.ok(!notes.includes("xattr"));
});

test("headings, nested items, numbered items, code and links come through", () => {
  const blocks = parseNotes(RELEASE);
  assert.deepEqual(
    blocks.map((block) => block.kind),
    ["heading", "list", "heading", "list"],
    "the leading 更新内容 is dropped: the card already says it",
  );
  const [added, list, , fixed] = blocks;
  assert.equal(added.kind === "heading" && added.level, 4);
  assert.ok(list.kind === "list" && !list.ordered);
  if (list.kind !== "list" || fixed.kind !== "list") throw new Error("lists");
  assert.deepEqual(
    list.items.map((item) => item.depth),
    [0, 0, 1],
  );
  assert.deepEqual(list.items[0].content[1], { kind: "strong", children: [{ kind: "text", text: "拖动两端" }] });
  assert.deepEqual(list.items[1].content[1], { kind: "code", text: "设置 → 截图" });
  assert.ok(fixed.ordered);
  assert.equal(fixed.start, 1);
  const pr = fixed.items[0].content.find((node) => node.kind === "link");
  assert.deepEqual(pr, {
    kind: "link",
    href: "https://github.com/smile928/tip/pull/42",
    children: [{ kind: "text", text: "#42" }],
  });
  assert.equal(plain(fixed.items[1].content), "更新说明按 Markdown 显示");
});

test("raw HTML is never markup and a script stays text", () => {
  const nodes = inline('<b>粗</b><script>alert(1)</script> <img src=x onerror="x"> 好<br>换行');
  assert.equal(plain(nodes), "粗alert(1)  好\n换行");
  assert.ok(nodes.every((node) => node.kind === "text" || node.kind === "br"));
  assert.deepEqual(inline("[点我](javascript:alert(1))")[0], { kind: "strong", children: [{ kind: "text", text: "点我" }] });
});

test("emphasis needs a closing mark and snake_case is not italic", () => {
  assert.equal(plain(inline("2*3 = 6，file_name_here")), "2*3 = 6，file_name_here");
  assert.deepEqual(inline("*很*")[0], { kind: "em", children: [{ kind: "text", text: "很" }] });
  assert.equal(plain(inline(String.raw`\*不是斜体\*`)), "*不是斜体*");
});

test("notes with nothing but headings or install steps read as empty", () => {
  assert.deepEqual(parseNotes("## 下载\n\n- Windows 安装包"), []);
  assert.deepEqual(parseNotes("## 更新内容\n\n<!-- 每条一行 -->\n\n## 下载\n- x"), []);
  assert.deepEqual(parseNotes(""), []);
});

test("plain text and soft line breaks still read like before", () => {
  const blocks = parseNotes("修复了几个问题\n速度更快\n\n第二段");
  assert.deepEqual(
    blocks.map((block) => block.kind),
    ["para", "para"],
  );
  assert.equal(blocks[0].kind === "para" && plain(blocks[0].content), "修复了几个问题\n速度更快");
});

test("the release template's blank items and their headings vanish until filled in", () => {
  const template = [
    "## 更新内容",
    "",
    "<!-- 发布前填写，Tip 会显示这一段。 -->",
    "### 新增",
    "- ",
    "",
    "### 优化",
    "- ",
    "",
    "### 修复",
    "- ",
    "",
    "## 下载",
    "- **Windows**",
  ].join("\n");
  assert.deepEqual(parseNotes(template), []);

  const filled = template.replace("### 优化\n- ", "### 优化\n- 截图更快");
  assert.deepEqual(
    parseNotes(filled).map((block) => (block.kind === "heading" ? `#${plain(block.content)}` : block.kind)),
    ["#优化", "list"],
  );
});

