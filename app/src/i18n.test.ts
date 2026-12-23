// Every one of the app's own words has its German, and the German fills in the same blanks as the English.

import { describe, expect, it } from "vitest";
import { GERMAN } from "./i18n";
import { AREAS } from "./i18n/de";

// The app's own source, as text. Its tests aren't shown to anyone.
const sources = import.meta.glob<string>(["./**/*.ts", "./**/*.tsx", "!./**/*.test.ts", "!./i18n/**"], { query: "?raw", import: "default", eager: true });

/** Each word given to `t()` or marked with `k()` as written, a string in double quotes. */
function said(source: string): string[] {
  const found: string[] = [];
  for (const m of source.matchAll(/(?<![\w.])[tk]\(\s*"((?:[^"\\\n]|\\.)*)"/g)) found.push(JSON.parse(`"${m[1]}"`));
  return found;
}

// Each area's catalogue, apart, and every file in the folder, so none is left out of the index.
const catalogues = AREAS;
const files = Object.keys(import.meta.glob("./i18n/de/*.ts")).filter((f) => !f.endsWith("/index.ts"));

const blanks = (text: string) => [...text.matchAll(/\{(\w+)\}/g)].map((m) => m[1]).sort();

describe("the German catalogue", () => {
  const words = new Map<string, string>();
  for (const [file, source] of Object.entries(sources)) for (const w of said(source)) if (!words.has(w)) words.set(w, file);

  it("merges every area's file", () => {
    expect(files.length).toBe(Object.keys(AREAS).length);
  });

  it("finds the app's own words", () => {
    expect(words.size).toBeGreaterThan(100);
  });

  it("has German for every one of them", () => {
    const missing = [...words].filter(([w]) => !(w in GERMAN)).map(([w, file]) => `${file}: ${w}`);
    expect(missing).toEqual([]);
  });

  it("fills in the same blanks as the English", () => {
    const wrong = Object.entries(GERMAN).filter(([en, de]) => blanks(en).join() !== blanks(de).join()).map(([en, de]) => `${en} → ${de}`);
    expect(wrong).toEqual([]);
  });

  it("says the same English the same way in every area", () => {
    const seen = new Map<string, { de: string; file: string }>();
    const differ: string[] = [];
    for (const [file, words] of Object.entries(catalogues)) {
      for (const [en, de] of Object.entries(words)) {
        const before = seen.get(en);
        if (before && before.de !== de) differ.push(`${en}: ${before.file} says ${before.de}, ${file} says ${de}`);
        else seen.set(en, { de, file });
      }
    }
    expect(differ).toEqual([]);
  });

  it("gives no word in t() as a template, which can't be looked up", () => {
    const templates = Object.entries(sources).flatMap(([file, source]) => [...source.matchAll(/(?<![\w.])t\(\s*`/g)].map(() => file));
    expect(templates).toEqual([]);
  });
});
