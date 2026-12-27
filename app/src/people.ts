// People's names as people read them: "Ida Berg" where the screens showed `ida`, her sign-in name. The engine
// gives a name only for people the reader may see by sign-in name already, through `people`, and only to a person
// signed in as themselves. A screen asks about the people it shows; the asks of one moment go as one call, and each
// answer is kept for the session. Anyone without a name, or whose name isn't known yet, shows by sign-in name.

import { createElement, useSyncExternalStore } from "react";
import { tool } from "./api";
import { watchers } from "./store";

/** What's known: a name, or `null` when they have none (or aren't a person). */
const known = new Map<string, string | null>();
const asking = new Set<string>();
const flying = new Set<string>();
const watching = watchers();
let version = 0;
let round = 0;
let timer: ReturnType<typeof setTimeout> | undefined;

function told() {
  version += 1;
  watching.tell();
}

/** Keeps names that came with something else, such as the person's own from `/api/me`, or Settings' people. */
export function rememberNames(names: Record<string, string | null | undefined>) {
  let changed = false;
  for (const [id, name] of Object.entries(names)) {
    const now = name?.trim() || null;
    if (known.get(id) !== now) {
      known.set(id, now);
      changed = true;
    }
  }
  if (changed) told();
}

/** Forgets every name when who's signed in, or what they may see, changes. One asked for before that is dropped. */
export function forgetNames() {
  known.clear();
  asking.clear();
  flying.clear();
  round += 1;
  // After the screen is drawn, since App forgets while it's drawing.
  if (watching.any()) setTimeout(told, 0);
}

/** The most one call asks about, as the engine takes it. */
const MOST_ASKED = 200;

/** The asks of one moment, as one call, and the rest in the next. */
function flush() {
  timer = undefined;
  const ids = [...asking].slice(0, MOST_ASKED);
  if (!ids.length) return;
  for (const id of ids) {
    asking.delete(id);
    flying.add(id);
  }
  if (asking.size) timer = setTimeout(flush, 0);
  const since = round;
  tool("people", { ids }).then(
    (r) => {
      if (since !== round) return;
      const names = (r as { people?: Record<string, string> }).people ?? {};
      for (const id of ids) flying.delete(id);
      rememberNames(Object.fromEntries(ids.map((id) => [id, names[id] ?? null])));
    },
    // Not asked again this session: the sign-in name shows.
    () => {
      if (since !== round) return;
      for (const id of ids) flying.delete(id);
      rememberNames(Object.fromEntries(ids.map((id) => [id, null])));
    },
  );
}

function ask(id: string) {
  if (known.has(id) || asking.has(id) || flying.has(id)) return;
  asking.add(id);
  timer ??= setTimeout(flush, 0);
}

/** A person's name, once it's known, asking for it the first time. Undefined while it's asked, or when they have none. */
export function usePersonName(id?: string | null): string | undefined {
  useSyncExternalStore(watching.subscribe, () => version, () => version);
  if (!id) return undefined;
  if (!known.has(id)) ask(id);
  return known.get(id) ?? undefined;
}

/** A person as shown: their name, else their sign-in name. */
export function usePerson(id?: string | null): string {
  return usePersonName(id) ?? id ?? "";
}

/** A person's name inline, with their sign-in name on hover. */
export function Person({ id }: { id?: string | null }) {
  const name = usePersonName(id);
  return createElement("span", { title: name ? id ?? undefined : undefined, "data-person": id ?? undefined }, name ?? id ?? "");
}

/** Up to two letters for a person: from their name's first and last words, else their sign-in name's parts, so
 * "Ida Berg" and `ida.berg` are both IB, and `admin` is A. */
export function personInitials(text: string): string {
  const words = text.replace(/(?<=\S)\s*<.*$|@.*$/, "").split(/[^\p{L}\p{N}]+/u).filter(Boolean);
  const picked = words.length > 2 ? [words[0], words[words.length - 1]] : words.slice(0, 2);
  return picked.map((w) => [...w][0]).join("").toUpperCase() || "?";
}

/** A first name to greet someone by: the first word of their name, else their sign-in name. */
export function firstName(name?: string | null, id?: string): string {
  return name?.trim().split(/\s+/)[0] || id || "";
}

/** Names people for a list, rendering again as their names arrive: each by name, else by sign-in name. */
export function useNames(): (id?: string | null) => string {
  useSyncExternalStore(watching.subscribe, () => version, () => version);
  return (id) => {
    if (!id) return "";
    if (!known.has(id)) ask(id);
    return known.get(id) ?? id;
  };
}
