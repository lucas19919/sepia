// The app's own words. English is written in the code and is its own key, and German is in `i18n/de/*.ts`. The model's
// text, the firm's data and the engine's messages never go through `t()`.

import { createElement, Fragment, useSyncExternalStore, type ReactNode } from "react";
import { AREAS } from "./i18n/de";
import { watchers } from "./store";

export type Language = "en" | "de";

export const LANGUAGES: { value: Language; label: string }[] = [
  // Each language is named in itself, so someone who can't read the other still finds their own.
  { value: "en", label: "English" },
  { value: "de", label: "Deutsch" },
];

// Every catalogue file under `i18n/de` maps English to German. They're split by area so screens are translated apart,
// and merged here. A word missing from them reads in English, and `i18n.test.ts` finds it.
export const GERMAN: Record<string, string> = Object.assign({}, ...Object.values(AREAS));

const STORED = "sepia.language";

function stored(): Language {
  try {
    return window.localStorage.getItem(STORED) === "de" ? "de" : "en";
  } catch {
    return "en";
  }
}

let current: Language = typeof window === "undefined" ? "en" : stored();
const { tell, subscribe } = watchers();

if (typeof document !== "undefined") document.documentElement.lang = current;

export function language(): Language {
  return current;
}

/** The locale dates, times, numbers and money are formatted in. */
export function locale(): string {
  return current === "de" ? "de-DE" : "en-GB";
}

/** Shows the app in `next`, kept in this browser for the next sign-in page. Keeping it with the person is
 * `set_language`'s job. */
export function setLanguage(next: Language) {
  try {
    window.localStorage.setItem(STORED, next);
  } catch {
    // A browser that keeps nothing still shows the language until it reloads.
  }
  if (next === current) return;
  current = next;
  if (typeof document !== "undefined") document.documentElement.lang = next;
  tell();
}

/** The language shown, which renders again when it changes. */
export function useLanguage(): Language {
  return useSyncExternalStore(subscribe, language, () => "en" as Language);
}

/** The app's own words in the language shown. `{name}` in the text is filled from `values`, after translating, so
 * a German sentence can put it where German needs it. A key may end in `#context`, such as `Change#noun`, when one
 * English word needs two German ones; English leaves it off. Only ever give it the app's own words, never the model's. */
export function t(text: string, values?: Record<string, string | number>): string {
  const said = current === "de" ? (GERMAN[text] ?? english(text)) : english(text);
  if (!values) return said;
  return said.replace(/\{(\w+)\}/g, (whole, name: string) => (name in values ? String(values[name]) : whole));
}

/** The app's words with each `{blank}` filled by something on screen, such as a link, where the reader's language puts
 * it. A blank nothing was given for shows as it's written. */
export function fill(text: string, parts: Record<string, ReactNode>): ReactNode {
  return text.split(/\{(\w+)\}/).map((piece, i) => createElement(Fragment, { key: i }, i % 2 === 0 ? piece : piece in parts ? parts[piece] : `{${piece}}`));
}

/** The English of a key, without the context some keys end in, such as `Change#noun`, where one English word needs
 * two German ones. */
function english(text: string): string {
  return text.replace(/#[a-z_]+$/, "");
}

/** Marks the app's own words kept in a constant outside a component, such as a map of labels, so they're found and
 * translated. It gives them back as they are: translate them with `t()` where they're shown. */
export function k<T extends string>(text: T): T {
  return text;
}
