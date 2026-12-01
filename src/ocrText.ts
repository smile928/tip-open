/// Text options of the 识别结果 window. Both work on the raw OCR text, so
/// turning one off again gives the original back.
export type OcrTextOptions = { joinLines: boolean; ascii: boolean };

const PUNCTUATION: Record<string, string> = {
  "，": ",",
  "。": ".",
  "：": ":",
  "；": ";",
  "！": "!",
  "？": "?",
  "（": "(",
  "）": ")",
  "【": "[",
  "】": "]",
  "“": '"',
  "”": '"',
  "‘": "'",
  "’": "'",
  "、": ",",
  "《": "<",
  "》": ">",
  "—": "-",
  "…": "...",
  "～": "~",
  "　": " ",
};

/// Full-width punctuation and forms to ASCII. "——" becomes one "-".
export function toAscii(text: string): string {
  return text
    .replace(/——/g, "—")
    .replace(/[！-～]/g, (char) => String.fromCharCode(char.charCodeAt(0) - 0xfee0))
    .replace(/[，。：；！？（）【】“”‘’、《》—…～　]/g, (char) => PUNCTUATION[char] ?? char);
}

const ASCII_WORD = /[\x21-\x7e]/;

/// Lines of one paragraph run together. A space separates two Latin or digit
/// runs; nothing is added next to CJK, which has no spaces. A trailing hyphen
/// joins with no space. Blank lines stay paragraph breaks.
export function joinLines(text: string): string {
  return text
    .replace(/\r\n?/g, "\n")
    .split(/\n[ \t]*\n+/)
    .map((paragraph) =>
      paragraph
        .split("\n")
        .map((line) => line.trim())
        .filter((line) => line.length > 0)
        .reduce((joined, line) => {
          if (!joined) return line;
          const last = joined[joined.length - 1] ?? "";
          const first = line[0] ?? "";
          const space = last !== "-" && ASCII_WORD.test(last) && ASCII_WORD.test(first);
          return joined + (space ? " " : "") + line;
        }, ""),
    )
    .filter((paragraph) => paragraph.length > 0)
    .join("\n");
}

export function transformOcrText(raw: string, options: OcrTextOptions): string {
  let text = raw;
  if (options.joinLines) text = joinLines(text);
  if (options.ascii) text = toAscii(text);
  return text;
}
