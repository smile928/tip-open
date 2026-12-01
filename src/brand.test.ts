import assert from "node:assert/strict";
import { existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";
import test from "node:test";

const IMAGE = /["'`][^"'`\s]*\.(png|svg|ico|icns|jpe?g|webp)["'`]/i;

function files(dir: string): string[] {
  return readdirSync(dir).flatMap((name) => {
    const path = join(dir, name);
    return statSync(path).isDirectory() ? files(path) : [path];
  });
}

test("only src/brand.tsx names an icon file; pages use <AppIcon>", () => {
  const offenders = files("src")
    .filter((path) => /\.(tsx?|css)$/.test(path) && !path.endsWith("brand.tsx") && !path.endsWith(".test.ts"))
    .filter((path) => IMAGE.test(readFileSync(path, "utf8")));
  assert.deepEqual(offenders, []);
});

test("public/ holds no icon copies", () => {
  const images = existsSync("public") ? files("public").filter((path) => IMAGE.test(`"${path}"`)) : [];
  assert.deepEqual(images, []);
});
