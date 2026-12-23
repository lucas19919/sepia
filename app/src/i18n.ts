// The app's own words, in English or German. English is written in the code as it reads, and is its own key: `t()`
// gives it back as it is in English, and looks it up in the German catalogue (`i18n/de/*.ts`) in German. The model's
// own text, such as type names, labels, values and anything a firm wrote, never goes through `t()`. Nor do messages
// from the engine, such as a refusal, which stay English for now.
//
// Each person's language is kept with them (`set_language`, read back in `/api/me`), so it follows them across
// devices. Until /api/me answers, such as on the sign-in page, the language this browser last used is shown.

import { useSyncExternalStore } from "react";
import { AREAS } from "./i18n/de";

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
const listeners = new Set<() => void>();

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
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => listeners.delete(listener);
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
