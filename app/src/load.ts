// Loading what a screen shows, so each screen says what it needs and nothing else.
//
// Every read a screen makes is kept in one cache, so moving back to a screen shows its last answer at once while the
// fresh read runs, and the fresh answer replaces it (stale-while-revalidate). A read is keyed by what it asks: a load
// that makes one request and shows its reply as it came is keyed by that request, its name and arguments, with nothing
// to set up. A load that puts several requests together is a `Read`, with a key of its own. A load whose answer seeds
// a form, such as an action's fields, says `fresh`, so a form never starts from an old answer.
//
// The cache holds the newest MOST answers, and only for whoever is signed in now: `clearLoadCache()` empties it on
// sign-out, when someone else signs in, and when the person's clearance, role or compartments change. An answer read for
// one person that comes back after that is dropped, never kept.
//
// `prefetch` starts a screen's reads before it opens, when a link to it is pointed at, through the same requests the
// screen makes, so the guard reads them at the person's clearance and nothing is read that the screen wouldn't read.

import { useLayoutEffect, useRef, useState } from "react";
import { forgetAhead, listening, Refused, SignedOut } from "./api";
import { useLive, type Live } from "./events";
import { t } from "./i18n";

export type Loaded<T> = { data?: T; problem?: string; loading: boolean };

/** A load that puts several requests together, under a key of its own that says what it is and what it's of. */
export type Read<T> = { key: string; load: () => Promise<T> };

/** How many answers the cache keeps. The least recently used goes first. */
export const MOST = 200;

const CACHE = new Map<string, unknown>();
// Counts the times the cache was emptied, so a read started before that is never kept after.
let generation = 0;

/** The answer kept for `key`, as the most recently used, if there is one. */
export function recall(key: string): { data: unknown } | undefined {
  if (!CACHE.has(key)) return undefined;
  const data = CACHE.get(key);
  CACHE.delete(key);
  CACHE.set(key, data);
  return { data };
}

function remember(key: string, data: unknown) {
  CACHE.delete(key);
  CACHE.set(key, data);
  while (CACHE.size > MOST) CACHE.delete(CACHE.keys().next().value as string);
}

/** How many answers are kept, for the tests. */
export function cacheSize(): number {
  return CACHE.size;
}

/** Forgets every answer, and every read started ahead, at once. */
export function clearLoadCache() {
  CACHE.clear();
  forgetAhead();
  generation += 1;
}

/** Keeps an answer for `key` if the cache hasn't been emptied since the read began. */
function keep(key: string, since: number, reply: Promise<unknown>) {
  reply.then(
    (data) => {
      if (since === generation) remember(key, data);
    },
    () => undefined,
  );
}

/** The key a load is kept under: a `Read`'s own, or the one request a plain load made when it shows that request's
 * reply as it came. A load that made several requests, or changed the reply, isn't kept. */
function keyOf(read: Read<unknown> | undefined, result: unknown, heard: { key: string; reply: Promise<unknown> }[]): string | undefined {
  if (read) return read.key;
  return heard.length === 1 && heard[0].reply === result ? heard[0].key : undefined;
}

/** Starts reads ahead of the screen that makes them, as `useLoad` would, into the same cache. */
export function prefetch(...loads: (Read<unknown> | (() => Promise<unknown>))[]) {
  const since = generation;
  for (const load of loads) {
    const read = typeof load === "function" ? undefined : load;
    const { result, heard } = listening(() => (read ? read.load() : (load as () => Promise<unknown>)()), true);
    // A failed read ahead says nothing: the screen reads again when it opens, and says what went wrong.
    result.catch(() => undefined);
    const key = keyOf(read, result, heard);
    if (key) keep(key, since, result);
    else for (const one of heard) keep(one.key, since, one.reply);
  }
}

/** Runs `load` whenever `keys` change, and keeps only the newest answer. A sign-in that's ended goes to `onSignedOut`.
 * Its last answer, kept in the cache, shows before anything is painted while it reads again (see the top). With
 * `live`, it runs again when a live update it follows arrives, quietly: what's on screen stays while it reads,
 * and stays if that read fails. */
export function useLoad<T>(
  load: (() => Promise<T>) | Read<T>,
  keys: unknown[],
  onSignedOut?: () => void,
  options: { live?: Live; fresh?: boolean } = {},
): Loaded<T> & { reload: () => void } {
  const read = typeof load === "function" ? undefined : load;
  const { live, fresh } = options;
  const [state, setState] = useState<Loaded<T>>(() => {
    const kept = read && !fresh ? recall(read.key) : undefined;
    return kept ? { data: kept.data as T, loading: true } : { loading: true };
  });
  const [round, setRound] = useState(0);
  const quiet = useRef(false);
  useLive(live, () => {
    quiet.current = true;
    setRound((r) => r + 1);
  });
  // Before paint, so a kept answer shows in the first frame the screen is drawn in, never after an empty one.
  useLayoutEffect(() => {
    let current = true;
    const quietly = quiet.current;
    quiet.current = false;
    const since = generation;
    const { result, heard } = listening(read ? read.load : (load as () => Promise<T>));
    const key = fresh ? undefined : keyOf(read, result, heard);
    if (!quietly) {
      const kept = key ? recall(key) : undefined;
      // Without a kept answer, the last one stays while it reads, as when what's typed in a search changes.
      setState((s) => {
        if (kept) return s.data === kept.data && s.loading ? s : { ...s, data: kept.data as T, loading: true };
        return s.loading ? s : { ...s, loading: true };
      });
    }
    if (key) keep(key, since, result);
    result.then(
      (data) => {
        if (current) setState({ data, loading: false });
      },
      (error) => {
        if (!current) return;
        if (error instanceof SignedOut) {
          clearLoadCache();
          onSignedOut?.();
        } else if (quietly) {
          // A live update's read that failed leaves the screen as it was, and the next one tries again.
          return;
        }
        setState({ problem: describe(error), loading: false });
      },
    );
    return () => {
      current = false;
    };
    // The keys are what the caller says it depends on.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [...keys, read?.key, round]);
  return { ...state, reload: () => setRound((r) => r + 1) };
}

export function describe(error: unknown): string {
  // A fix that names a tool is advice for an agent, and means nothing to a person.
  if (error instanceof Refused) return error.fix && !error.fix.includes("`") ? `${error.message} ${error.fix}` : error.message;
  if (error instanceof SignedOut) return t("Your sign-in has ended.");
  return t("Sepia can't be reached right now.");
}
