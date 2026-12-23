// Live updates: one shared stream, notices gathered so a burst is one read, reconnecting with backoff, paused
// while the tab is hidden, and closed on sign-out.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { FIRST_RETRY_MS, LAST_RETRY_MS, QUIET_MS, backoff, isLive, matches, onNotices, parseNotice, startEvents, stopEvents, type Notice } from "./events";

class FakeSource {
  static made: FakeSource[] = [];
  onopen: (() => void) | null = null;
  onmessage: ((event: { data: string }) => void) | null = null;
  onerror: (() => void) | null = null;
  closed = false;
  named = new Map<string, () => void>();
  constructor(readonly url: string) {
    FakeSource.made.push(this);
  }
  addEventListener(name: string, listener: () => void) {
    this.named.set(name, listener);
  }
  close() {
    this.closed = true;
  }
  open() {
    this.onopen?.();
  }
  send(data: unknown) {
    this.onmessage?.({ data: JSON.stringify(data) });
  }
  fail() {
    this.onerror?.();
  }
}

const page = { visibilityState: "visible", listeners: new Set<() => void>() };
const latest = () => FakeSource.made[FakeSource.made.length - 1];
const open = () => FakeSource.made.filter((s) => !s.closed);

beforeEach(() => {
  vi.useFakeTimers();
  FakeSource.made = [];
  page.visibilityState = "visible";
  page.listeners.clear();
  vi.stubGlobal("window", globalThis);
  vi.stubGlobal("EventSource", FakeSource);
  vi.stubGlobal("document", {
    get visibilityState() {
      return page.visibilityState;
    },
    addEventListener: (_: string, listener: () => void) => page.listeners.add(listener),
    removeEventListener: (_: string, listener: () => void) => page.listeners.delete(listener),
  });
});

afterEach(() => {
  stopEvents();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

const setVisible = (visible: boolean) => {
  page.visibilityState = visible ? "visible" : "hidden";
  for (const listener of [...page.listeners]) listener();
};

describe("a live update", () => {
  it("is only a known kind and, at most, a type's name", () => {
    expect(parseNotice('{"kind":"records","type":"Deal"}')).toEqual({ kind: "records", type: "Deal" });
    expect(parseNotice('{"kind":"apps"}')).toEqual({ kind: "apps" });
    expect(parseNotice('{"kind":"secrets"}')).toBeUndefined();
    expect(parseNotice('{"kind":"records","type":7}')).toBeUndefined();
    expect(parseNotice("not json")).toBeUndefined();
  });

  it("reaches a view only if it follows that kind and, when it names types, that type", () => {
    const board = { kinds: ["records" as const], types: ["Deal"] };
    expect(matches(board, [{ kind: "records", type: "Deal" }])).toBe(true);
    expect(matches(board, [{ kind: "records", type: "Invoice" }])).toBe(false);
    expect(matches(board, [{ kind: "notes", type: "Deal" }])).toBe(false);
    // A notice about no type, such as catching up, reaches every view that follows its kind.
    expect(matches(board, [{ kind: "records" }])).toBe(true);
    expect(matches({ kinds: ["decisions"] }, [{ kind: "decisions", type: "Invoice" }])).toBe(true);
  });

  it("waits longer before each reconnect, up to half a minute", () => {
    const steady = () => 0.5;
    expect(backoff(0, steady)).toBe(FIRST_RETRY_MS);
    expect(backoff(1, steady)).toBe(2 * FIRST_RETRY_MS);
    expect(backoff(3, steady)).toBe(8 * FIRST_RETRY_MS);
    expect(backoff(20, steady)).toBe(LAST_RETRY_MS);
  });
});

describe("the stream", () => {
  it("is one for the whole app, and a burst of notices is one read", () => {
    const heard: Notice[][] = [];
    const off = onNotices((notices) => heard.push(notices));
    startEvents();
    expect(FakeSource.made.map((s) => s.url)).toEqual(["/api/events"]);
    latest().open();
    expect(isLive()).toBe(true);
    for (let i = 0; i < 5; i++) {
      latest().send({ kind: "records", type: "Deal" });
      vi.advanceTimersByTime(QUIET_MS / 3);
    }
    expect(heard).toEqual([]);
    vi.advanceTimersByTime(QUIET_MS);
    expect(heard).toHaveLength(1);
    expect(heard[0]).toHaveLength(5);
    off();
  });

  it("reconnects after a failure, waiting longer each time, and catches up once it's back", () => {
    const heard: Notice[][] = [];
    const off = onNotices((notices) => heard.push(notices));
    startEvents();
    latest().open();
    latest().fail();
    expect(isLive()).toBe(false);
    expect(open()).toHaveLength(0);
    vi.advanceTimersByTime(backoff(0, () => 1.0) + 1);
    expect(FakeSource.made).toHaveLength(2);
    // The second failure in a row waits about twice as long.
    latest().fail();
    vi.advanceTimersByTime(backoff(0, () => 1.0) + 1);
    expect(FakeSource.made).toHaveLength(2);
    vi.advanceTimersByTime(backoff(1, () => 1.0));
    expect(FakeSource.made).toHaveLength(3);
    latest().open();
    vi.advanceTimersByTime(QUIET_MS);
    // What was missed meanwhile is read again: every kind, once.
    expect(heard).toHaveLength(1);
    expect(heard[0].map((n) => n.kind).sort()).toEqual(["apps", "decisions", "notes", "records", "runs", "work"]);
    off();
  });

  it("pauses while the tab is hidden, and opens again when it's looked at", () => {
    startEvents();
    latest().open();
    setVisible(false);
    expect(open()).toHaveLength(0);
    expect(isLive()).toBe(false);
    vi.advanceTimersByTime(LAST_RETRY_MS * 2);
    expect(FakeSource.made).toHaveLength(1);
    setVisible(true);
    expect(open()).toHaveLength(1);
    expect(FakeSource.made).toHaveLength(2);
  });

  it("waits until it's looked at again once a newer tab has taken its place", () => {
    startEvents();
    latest().open();
    latest().named.get("replaced")?.();
    expect(open()).toHaveLength(0);
    vi.advanceTimersByTime(LAST_RETRY_MS * 2);
    expect(FakeSource.made).toHaveLength(1);
    setVisible(false);
    setVisible(true);
    expect(open()).toHaveLength(1);
  });

  it("closes on sign-out, and doesn't reconnect", () => {
    startEvents();
    latest().open();
    stopEvents();
    expect(open()).toHaveLength(0);
    vi.advanceTimersByTime(LAST_RETRY_MS * 2);
    expect(FakeSource.made).toHaveLength(1);
    setVisible(false);
    setVisible(true);
    expect(FakeSource.made).toHaveLength(1);
  });

  it("starts over as whoever signs in next, with one stream", () => {
    startEvents();
    startEvents();
    expect(open()).toHaveLength(1);
  });
});
