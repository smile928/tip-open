// Release notes: the GitHub Release body, which is Markdown.
//
// What the client shows is the part above the first `下载` heading, so the
// install steps the release workflow appends stay on GitHub. The supported
// subset is listed in README.md (发布说明). Everything else, raw HTML
// included, comes out as plain text: nothing here ever becomes markup.

export type Inline =
  | { kind: "text"; text: string }
  | { kind: "strong" | "em" | "del"; children: Inline[] }
  | { kind: "code"; text: string }
  | { kind: "link"; href: string; children: Inline[] }
  | { kind: "br" };

export type ListItem = { depth: number; content: Inline[] };

export type Block =
  | { kind: "heading"; level: 3 | 4; content: Inline[] }
  | { kind: "para"; content: Inline[] }
  | { kind: "list"; ordered: boolean; start: number; items: ListItem[] }
  | { kind: "code"; text: string }
  | { kind: "quote"; content: Inline[] }
  | { kind: "rule" };

const CUT = /^\s{0,3}#{1,6}\s*(下载|安装|download)/i;
const FENCE = /^\s{0,3}(```|~~~)/;
const HEADING = /^\s{0,3}(#{1,6})\s+(.*?)\s*#*\s*$/;
const RULE = /^\s{0,3}([-*_])(\s*\1){2,}\s*$/;
const QUOTE = /^\s{0,3}>\s?(.*)$/;
const ITEM = /^(\s*)([-*+]|\d{1,9}[.)])(?:\s+(.*))?$/;

/** The notes as shown in Tip: comments dropped, cut before `## 下载`. */
export function clientNotes(markdown: string): string {
  const lines = markdown.replace(/\r\n?/g, "\n").replace(/<!--[\s\S]*?(-->|$)/g, "").split("\n");
  const kept: string[] = [];
  let fenced = false;
  for (const line of lines) {
    if (FENCE.test(line)) fenced = !fenced;
    if (!fenced && CUT.test(line)) break;
    kept.push(line);
  }
  return kept.join("\n").trim();
}

/** Blocks to render. Empty when the notes say nothing beyond headings. */
export function parseNotes(markdown: string): Block[] {
  const blocks = parseBlocks(clientNotes(markdown));
  // The card already says this is what changed.
  if (blocks[0]?.kind === "heading" && /^(更新内容|更新说明|what'?s (new|changed))$/i.test(plain(blocks[0].content))) {
    blocks.shift();
  }
  const shown = blocks.filter((block, index) => block.kind !== "heading" || !emptySection(blocks, index));
  return shown.some((block) => block.kind !== "heading" && block.kind !== "rule") ? shown : [];
}

/** A heading with nothing under it before the next heading of its level or higher. */
function emptySection(blocks: Block[], index: number): boolean {
  const { level } = blocks[index] as { level: number };
  for (const block of blocks.slice(index + 1)) {
    if (block.kind === "heading") {
      if (block.level <= level) return true;
    } else if (block.kind !== "rule") return false;
  }
  return true;
}

function parseBlocks(text: string): Block[] {
  const lines = text.split("\n");
  const blocks: Block[] = [];
  let para: string[] = [];
  let quote: string[] = [];
  let list: { ordered: boolean; start: number; items: { depth: number; lines: string[] }[]; base: number } | null = null;

  const flush = () => {
    if (para.length) blocks.push({ kind: "para", content: inlineLines(para) });
    if (quote.length) blocks.push({ kind: "quote", content: inlineLines(quote) });
    // The release template ships with blank `- ` items; unfilled ones say nothing.
    const items = (list?.items ?? [])
      .map((item) => ({ depth: item.depth, content: inlineLines(item.lines) }))
      .filter((item) => plain(item.content).trim());
    if (list && items.length) blocks.push({ kind: "list", ordered: list.ordered, start: list.start, items });
    para = [];
    quote = [];
    list = null;
  };

  for (let i = 0; i < lines.length; i += 1) {
    const line = lines[i];
    if (FENCE.test(line)) {
      flush();
      const fence = line.trim().slice(0, 3);
      const body: string[] = [];
      for (i += 1; i < lines.length && !lines[i].trim().startsWith(fence); i += 1) body.push(lines[i]);
      blocks.push({ kind: "code", text: body.join("\n") });
      continue;
    }
    if (!line.trim()) {
      flush();
      continue;
    }
    const heading = HEADING.exec(line);
    if (heading) {
      flush();
      blocks.push({ kind: "heading", level: heading[1].length <= 2 ? 3 : 4, content: inline(heading[2]) });
      continue;
    }
    if (RULE.test(line)) {
      flush();
      blocks.push({ kind: "rule" });
      continue;
    }
    const item = ITEM.exec(line);
    if (item) {
      const ordered = /\d/.test(item[2]);
      const indent = item[1].replace(/\t/g, "  ").length;
      if (!list || (list.ordered !== ordered && indent <= list.base)) {
        flush();
        list = { ordered, start: ordered ? Number.parseInt(item[2], 10) : 1, items: [], base: indent };
      }
      list.items.push({ depth: Math.min(2, Math.floor(Math.max(0, indent - list.base) / 2)), lines: [item[3] ?? ""] });
      continue;
    }
    if (list && /^\s+\S/.test(line)) {
      list.items[list.items.length - 1].lines.push(line.trim());
      continue;
    }
    const quoted = QUOTE.exec(line);
    if (quoted) {
      if (para.length || list) flush();
      quote.push(quoted[1]);
      continue;
    }
    if (quote.length || list) flush();
    para.push(line.trim());
  }
  flush();
  return blocks;
}

/** Lines of one paragraph or item. A single newline is a line break, as on GitHub. */
function inlineLines(lines: string[]): Inline[] {
  const out: Inline[] = [];
  lines.forEach((line, index) => {
    if (index > 0) out.push({ kind: "br" });
    out.push(...inline(line));
  });
  return out;
}

const INLINE = new RegExp(
  [
    String.raw`\\([\\\x60*_{}\[\]()#+\-.!>~|])`, // 1 escape
    String.raw`(\x60+)([\s\S]+?)\2`, // 2,3 code
    String.raw`\*\*([\s\S]+?)\*\*|__([\s\S]+?)__`, // 4,5 strong
    String.raw`~~([\s\S]+?)~~`, // 6 del
    String.raw`\*([^*\s](?:[^*]*[^*\s])?)\*|(?<![\p{L}\p{N}])_([^_\s](?:[^_]*[^_\s])?)_(?![\p{L}\p{N}])`, // 7,8 em
    String.raw`!\[([^\]]*)\]\([^)]*\)`, // 9 image: its alt text
    String.raw`\[([^\]]+)\]\(\s*<?([^)\s>]+)>?(?:\s+"[^"]*")?\s*\)`, // 10,11 link
    String.raw`<(https?:\/\/[^>\s]+)>`, // 12 autolink
    String.raw`(https?:\/\/[^\s<>()]*[^\s<>().,;:!?'"，。；：！？）】])`, // 13 bare url
    String.raw`<br\s*\/?>`, // line break tag
    String.raw`<\/?[A-Za-z][^>]*>`, // other tags: dropped
  ].join("|"),
  "gu",
);

export function inline(text: string): Inline[] {
  const out: Inline[] = [];
  const push = (node: Inline) => {
    const last = out[out.length - 1];
    if (node.kind === "text" && last?.kind === "text") last.text += node.text;
    else if (node.kind !== "text" || node.text) out.push(node);
  };
  let at = 0;
  INLINE.lastIndex = 0;
  for (let match = INLINE.exec(text); match; match = INLINE.exec(text)) {
    push({ kind: "text", text: text.slice(at, match.index) });
    at = match.index + match[0].length;
    const [whole] = match;
    if (match[1] !== undefined) push({ kind: "text", text: match[1] });
    else if (match[3] !== undefined) push({ kind: "code", text: match[3].trim() || match[3] });
    else if (match[4] !== undefined || match[5] !== undefined) push({ kind: "strong", children: inline(match[4] ?? match[5]) });
    else if (match[6] !== undefined) push({ kind: "del", children: inline(match[6]) });
    else if (match[7] !== undefined || match[8] !== undefined) push({ kind: "em", children: inline(match[7] ?? match[8]) });
    else if (match[9] !== undefined) push({ kind: "text", text: match[9] });
    else if (match[10] !== undefined) push(link(match[11], inline(match[10])));
    else if (match[12] !== undefined || match[13] !== undefined) {
      const href = match[12] ?? match[13];
      push(link(href, [{ kind: "text", text: shortUrl(href) }]));
    } else if (/^<br/i.test(whole)) push({ kind: "br" });
    INLINE.lastIndex = at;
  }
  push({ kind: "text", text: text.slice(at) });
  return out;
}

/** Only web links are links; anything else keeps its text. */
function link(href: string, children: Inline[]): Inline {
  return /^https?:\/\//i.test(href) ? { kind: "link", href, children } : { kind: "strong", children };
}

/** GitHub writes pull requests and issues as `#12`, and so does Tip. */
function shortUrl(href: string): string {
  const ref = /^https?:\/\/github\.com\/[^/]+\/[^/]+\/(?:pull|issues)\/(\d+)\/?$/i.exec(href);
  if (ref) return `#${ref[1]}`;
  const compare = /^https?:\/\/github\.com\/[^/]+\/[^/]+\/compare\/([^/?#]+)$/i.exec(href);
  if (compare) return compare[1];
  return href.replace(/^https?:\/\//i, "");
}

export function plain(nodes: Inline[]): string {
  return nodes
    .map((node) =>
      node.kind === "text" || node.kind === "code" ? node.text : node.kind === "br" ? "\n" : plain(node.children),
    )
    .join("");
}
