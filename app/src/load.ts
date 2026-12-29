// Every read a screen makes, kept in one cache: the last answer shows at once while the fresh one is on its way. Emptied
// when who's signed in or what they may read changes, and an answer that comes back after that is dropped. A load whose
// answer fills a form says `fresh`, so a form never starts from an old one.

import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { forgetAhead, listening, Refused, SignedOut } from "./api";
import { useLive, type Live } from "./events";
import { t } from "./i18n";
import { afterSlide } from "./phone";

/** `refused` is the code of a refusal, which tells it apart from a failure. */
export type Loaded<T> = { data?: T; problem?: string; refused?: string; loading: boolean };

/** A load that puts several requests together, under a key of its own that says what it is and what it's of. */
export type Read<T> = { key: string; load: () => Promise<T> };

/** How many answers the cache keeps. The least recently used goes first. */
export const MOST = 200;

const CACHE = new Map<string, unknown>();
/** When each was kept, so one that's just been read isn't read ahead again. */
const KEPT_AT = new Map<string, number>();
const JUST_READ_MS = 10_000;
/** The reads going on, so screens that show the same thing ask once: the rail's count of what waits, and Home's. */
const GOING = new Map<string, { reply: Promise<unknown>; began: number }>();
/** How old one may be for a screen that opens to share it, and for the same update heard in several places. */
const SHARED_MS = 3000;
const TOGETHER_MS = 50;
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
  KEPT_AT.set(key, Date.now());
  while (CACHE.size > MOST) {
    const oldest = CACHE.keys().next().value as string;
    CACHE.delete(oldest);
    KEPT_AT.delete(oldest);
  }
}

/** How many answers are kept, for the tests. */
export function cacheSize(): number {
  return CACHE.size;
}

/** Forgets every answer, and every read started ahead, at once. */
export function clearLoadCache() {
  CACHE.clear();
  KEPT_AT.clear();
  GOING.clear();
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

/** Makes a read, or shares the one going on. What a person just changed is never read from before it. */
export function share<T>(read: Read<T>, opening: boolean): Promise<T> {
  const going = GOING.get(read.key);
  if (going && Date.now() - going.began < (opening ? SHARED_MS : TOGETHER_MS)) return going.reply as Promise<T>;
  const mine = { reply: read.load(), began: Date.now() };
  GOING.set(read.key, mine);
  const over = () => {
    if (GOING.get(read.key) === mine) GOING.delete(read.key);
  };
  mine.reply.then(over, over);
  return mine.reply;
}

/** The key a load is kept under: a `Read`'s own, or the one request a plain load made when it shows that request's
 * reply as it came. A load that made several requests, or changed the reply, isn't kept. */
function keyOf(read: Read<unknown> | undefined, result: unknown, heard: { key: string; reply: Promise<unknown> }[]): string | undefined {
  if (read) return read.key;
  return heard.length === 1 && heard[0].reply === result ? heard[0].key : undefined;
}

/** Starts reads ahead of the screen that makes them, as `useLoad` would, into the same cache. Gives when they're over,
 * for whoever reads more after. */
export function prefetch(...loads: (Read<unknown> | (() => Promise<unknown>))[]): Promise<void> {
  const since = generation;
  const over: Promise<unknown>[] = [];
  for (const load of loads) {
    const read = typeof load === "function" ? undefined : load;
    if (read && Date.now() - (KEPT_AT.get(read.key) ?? -Infinity) < JUST_READ_MS) continue;
    const { result, heard } = listening(() => (read ? share(read, true) : (load as () => Promise<unknown>)()), true);
    // A failed read ahead says nothing: the screen reads again when it opens, and says what went wrong.
    over.push(result.catch(() => undefined));
    const key = keyOf(read, result, heard);
    if (key) keep(key, since, result);
    else for (const one of heard) keep(one.key, since, one.reply);
  }
  return Promise.all(over).then(() => undefined);
}

/** Whose turn it is to read. An update that arrives during a read waits for its answer and then asks for one more, since
 * updates that come faster than answers, as a long import's do, would otherwise drop every answer before it shows. */
export function turns() {
  let reading = false;
  let waiting = false;
  return {
    began() {
      reading = true;
      waiting = false;
    },
    /** Whether an update may read at once. When it may not, it's kept for `ended`. */
    arrived(): boolean {
      waiting = reading;
      return !reading;
    },
    /** Whether an update arrived meanwhile, so it's read once more. */
    ended(): boolean {
      const again = waiting;
      reading = waiting = false;
      return again;
    },
  };
}

/** Runs `load` whenever `keys` change, and keeps only the newest answer. A sign-in that's ended goes to `onSignedOut`.
 * Its last answer, kept in the cache, shows before anything is painted while it reads again (see the top). With
 * `live`, it runs again when a live update it follows arrives, quietly: what's on screen stays while it reads,
 * and stays if that read fails. `refresh` does the same by hand; `reload` is for what a person just changed, and
 * drops an answer from before it. */
export function useLoad<T>(
  load: (() => Promise<T>) | Read<T>,
  keys: unknown[],
  onSignedOut?: () => void,
  options: { live?: Live; fresh?: boolean } = {},
): Loaded<T> & { reload: () => void; refresh: () => void } {
  const read = typeof load === "function" ? undefined : load;
  const { live, fresh } = options;
  const [state, setState] = useState<Loaded<T>>(() => {
    const kept = read && !fresh ? recall(read.key) : undefined;
    return kept ? { data: kept.data as T, loading: true } : { loading: true };
  });
  const [round, setRound] = useState(0);
  const quiet = useRef(false);
  const [turn] = useState(turns);
  // The same functions for as long as the screen is there, so what's given one isn't drawn again for a new one.
  const [{ again, refresh, reload }] = useState(() => {
    const again = () => {
      quiet.current = true;
      setRound((r) => r + 1);
    };
    const refresh = () => {
      if (turn.arrived()) again();
    };
    return { again, refresh, reload: () => setRound((r) => r + 1) };
  });
  useLive(live, refresh);
  // Before paint, so a kept answer shows in the first frame the screen is drawn in, never after an empty one.
  useLayoutEffect(() => {
    let current = true;
    const quietly = quiet.current;
    quiet.current = false;
    const since = generation;
    turn.began();
    const { result, heard } = listening(read ? () => share(read, round === 0) : (load as () => Promise<T>));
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
      (data) => afterSlide(() => {
        if (!current) return;
        setState({ data, loading: false });
        if (turn.ended()) again();
      }),
      (error) => afterSlide(() => {
        if (!current) return;
        if (turn.ended()) again();
        if (error instanceof SignedOut) {
          clearLoadCache();
          onSignedOut?.();
        } else if (quietly) {
          // A live update's read that failed leaves the screen as it was, and the next one tries again.
          return;
        }
        setState({ problem: describe(error), refused: error instanceof Refused ? error.code : undefined, loading: false });
      }),
    );
    return () => {
      current = false;
    };
    // The keys are what the caller says it depends on.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [...keys, read?.key, round]);
  return { ...state, reload, refresh };
}

/** Reads again every `ms` while `on`, for what no live update tells of. A tab nobody is looking at waits, and reads at
 * once when it's looked at again. */
export function useEvery(ms: number, on: boolean, again: () => void) {
  const latest = useRef(again);
  useLayoutEffect(() => {
    latest.current = again;
  });
  useEffect(() => {
    if (!on) return;
    let missed = false;
    const tick = () => {
      if (document.hidden) missed = true;
      else latest.current();
    };
    const seen = () => {
      if (document.hidden || !missed) return;
      missed = false;
      latest.current();
    };
    const every = window.setInterval(tick, ms);
    document.addEventListener("visibilitychange", seen);
    return () => {
      window.clearInterval(every);
      document.removeEventListener("visibilitychange", seen);
    };
  }, [ms, on]);
}

/** Does what a person asked for, such as saving a form: whether it's going on, and what went wrong with the last try.
 * `failed` hears of a failure once it shows. */
export function useTry(onSignedOut?: () => void) {
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string>();
  const attempt = async (work: () => Promise<unknown>, failed?: () => void) => {
    setBusy(true);
    setProblem(undefined);
    try {
      await work();
    } catch (error) {
      if (error instanceof SignedOut) onSignedOut?.();
      setProblem(describe(error));
      failed?.();
    } finally {
      setBusy(false);
    }
  };
  return { busy, problem, setProblem, attempt };
}

export function describe(error: unknown): string {
  // A fix that names a tool is advice for an agent, and means nothing to a person.
  if (error instanceof Refused) return error.fix && !error.fix.includes("`") ? `${error.message} ${error.fix}` : error.message;
  if (error instanceof SignedOut) return t("Your sign-in has ended.");
  return t("Sepia can't be reached right now.");
}
