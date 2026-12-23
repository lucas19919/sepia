// Live updates: one stream from `GET /api/events` for the whole app, whatever screens are open. Its notices
// hold no data, only a kind of change and sometimes a type's name, so a screen that cares reads its view again through
// the guard. The stream reconnects with backoff, pauses while the tab is hidden, and closes on sign-out.

import { useEffect, useRef, useState } from "react";

export type Kind = "records" | "decisions" | "notes" | "runs" | "apps" | "work";
export type Notice = { kind: Kind; type?: string };
/** What a view follows: kinds of change, and, if given, only notices about these types (or about no type). */
export type Live = { kinds: Kind[]; types?: string[] };

const KINDS: Kind[] = ["records", "decisions", "notes", "runs", "apps", "work"];

/** How long notices gather before views read again, so a burst is one read. */
export const QUIET_MS = 300;
/** The longest a steady stream of notices holds a read back. */
export const MOST_WAIT_MS = 2000;
/** How long to wait before reconnecting: doubling from the first, up to the last. */
export const FIRST_RETRY_MS = 1000;
export const LAST_RETRY_MS = 30000;

type Listener = (notices: Notice[]) => void;

const listeners = new Set<Listener>();
const watchers = new Set<(live: boolean) => void>();
let wanted = false;
let source: EventSource | undefined;
let connected = false;
let retries = 0;
let retryTimer: number | undefined;
let pending: Notice[] = [];
let quietTimer: number | undefined;
let firstPending = 0;
// Whether notices may have been missed, while hidden or disconnected, so views read again when it's back.
let missed = false;

/** A notice from the stream, only if it's one: a known kind and, at most, a type's name. */
export function parseNotice(data: string): Notice | undefined {
  try {
    const value = JSON.parse(data) as { kind?: unknown; type?: unknown };
    if (typeof value !== "object" || value === null || !KINDS.includes(value.kind as Kind)) return undefined;
    if (value.type !== undefined && typeof value.type !== "string") return undefined;
    return value.type === undefined ? { kind: value.kind as Kind } : { kind: value.kind as Kind, type: value.type };
  } catch {
    return undefined;
  }
}

/** Whether a view following `live` cares about any of these notices. */
export function matches(live: Live, notices: Notice[]): boolean {
  return notices.some((n) => live.kinds.includes(n.kind) && (n.type === undefined || !live.types?.length || live.types.includes(n.type)));
}

/** The wait before the next reconnect, after `retries` failures in a row, with a little jitter. */
export function backoff(retries: number, random = Math.random): number {
  const base = Math.min(LAST_RETRY_MS, FIRST_RETRY_MS * 2 ** Math.min(retries, 10));
  return Math.round(base * (0.8 + 0.4 * random()));
}

function setConnected(now: boolean) {
  if (connected === now) return;
  connected = now;
  for (const watch of watchers) watch(now);
}

function flush() {
  quietTimer = undefined;
  const notices = pending;
  pending = [];
  if (notices.length === 0) return;
  for (const listener of [...listeners]) listener(notices);
}

function deliver(notices: Notice[]) {
  if (pending.length === 0) firstPending = Date.now();
  pending.push(...notices);
  if (quietTimer !== undefined) window.clearTimeout(quietTimer);
  // Quiet for a moment, or held back long enough: either way, views read again now.
  const wait = Date.now() - firstPending >= MOST_WAIT_MS ? 0 : QUIET_MS;
  quietTimer = window.setTimeout(flush, wait);
}

/** Everything may have changed while notices couldn't arrive, so every view following any kind reads again once. */
function catchUp() {
  if (!missed) return;
  missed = false;
  deliver(KINDS.map((kind) => ({ kind })));
}

function close() {
  if (retryTimer !== undefined) window.clearTimeout(retryTimer);
  retryTimer = undefined;
  if (source) {
    source.onopen = source.onmessage = source.onerror = null;
    source.close();
    source = undefined;
    // Anything sent from now until the next stream opens is missed.
    missed = true;
  }
  setConnected(false);
}

function connect() {
  if (!wanted || source || typeof EventSource === "undefined" || document.visibilityState === "hidden") return;
  const opened = new EventSource("/api/events");
  source = opened;
  opened.onopen = () => {
    retries = 0;
    setConnected(true);
    catchUp();
  };
  opened.onmessage = (event: MessageEvent<string>) => {
    const notice = parseNotice(event.data);
    if (notice) deliver([notice]);
  };
  // A newer tab of the same person's took this one's place: it waits until it's looked at again.
  opened.addEventListener("replaced", () => close());
  // The browser's own retry stops on an error status, so every failure is retried here, waiting longer each time.
  opened.onerror = () => {
    close();
    const wait = backoff(retries++);
    retryTimer = window.setTimeout(() => {
      retryTimer = undefined;
      connect();
    }, wait);
  };
}

function onVisibility() {
  if (document.visibilityState === "hidden") close();
  else connect();
}

/** Opens the stream for whoever is signed in now. Called again for someone else, it starts over as them. */
export function startEvents() {
  stopEvents();
  wanted = true;
  missed = false;
  document.addEventListener("visibilitychange", onVisibility);
  connect();
}

/** Closes the stream, as on sign-out, and forgets anything waiting. */
export function stopEvents() {
  wanted = false;
  document.removeEventListener("visibilitychange", onVisibility);
  close();
  retries = 0;
  missed = false;
  pending = [];
  if (quietTimer !== undefined) window.clearTimeout(quietTimer);
  quietTimer = undefined;
}

/** Calls `listener` with each gathered set of notices, until the returned function is called. */
export function onNotices(listener: Listener): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

/** Whether the stream is open now. */
export function isLive(): boolean {
  return connected;
}

/** Calls `onChange` when notices `live` follows arrive. Nothing follows when `live` is undefined. */
export function useLive(live: Live | undefined, onChange: () => void) {
  const latest = useRef(onChange);
  latest.current = onChange;
  const key = live ? `${live.kinds.join(",")}|${(live.types ?? []).join(",")}` : "";
  useEffect(() => {
    if (!live) return;
    return onNotices((notices) => {
      if (matches(live, notices)) latest.current();
    });
    // `key` says everything `live` holds.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key]);
}

/** Whether the stream is open, for a screen that polls only when it isn't. */
export function useIsLive(): boolean {
  const [live, setLive] = useState(connected);
  useEffect(() => {
    const watch = (now: boolean) => setLive(now);
    watchers.add(watch);
    setLive(connected);
    return () => {
      watchers.delete(watch);
    };
  }, []);
  return live;
}
