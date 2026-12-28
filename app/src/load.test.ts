// The one cache of what screens read: keyed by each read's name and arguments, bounded, wiped at once, and
// never keeping an answer read before it was wiped. Reads started ahead are taken by the screen once, as its own.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { requestKey, tool } from "./api";
import { cacheSize, clearLoadCache, MOST, prefetch, recall, share, turns } from "./load";

type Pending = { path: string; body: unknown; answer: (value: unknown) => void };

let pending: Pending[] = [];
const fetched = vi.fn();

/** A fetch that answers when the test says, with what it was asked. */
function stubFetch(answerAtOnce: boolean) {
  pending = [];
  fetched.mockReset();
  vi.stubGlobal(
    "fetch",
    (path: string, init: { body?: string }) =>
      new Promise((resolve) => {
        const body = init.body === undefined ? undefined : JSON.parse(init.body);
        fetched(path, body);
        const answer = (value: unknown) => resolve({ status: 200, json: async () => value });
        if (answerAtOnce) answer({ path, body });
        else pending.push({ path, body, answer });
      }),
  );
}

const settle = () => new Promise((resolve) => setTimeout(resolve, 0));

beforeEach(() => {
  clearLoadCache();
  stubFetch(true);
});

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("the cache of reads", () => {
  it("keys a read by its name and arguments, whatever order they were given in", async () => {
    prefetch(() => tool("query", { type: "Invoice", limit: 1 }));
    await settle();
    expect(recall(requestKey("/tools/query", { limit: 1, type: "Invoice" }))?.data).toEqual({ path: "/tools/query", body: { type: "Invoice", limit: 1 } });
    expect(recall(requestKey("/tools/query", { type: "Customer", limit: 1 }))).toBeUndefined();
    expect(recall(requestKey("/tools/search", { type: "Invoice", limit: 1 }))).toBeUndefined();
    // What's undefined isn't sent, so it isn't part of the key either.
    expect(requestKey("/tools/query", { type: "Invoice", sort: undefined })).toBe(requestKey("/tools/query", { type: "Invoice" }));
  });

  it("doesn't read ahead what was read a moment ago, but does once it's older", async () => {
    vi.useFakeTimers({ toFake: ["Date"] });
    try {
      const load = vi.fn(async () => 1);
      prefetch({ key: "waiting", load });
      await vi.waitFor(() => expect(recall("waiting")).toEqual({ data: 1 }));
      prefetch({ key: "waiting", load });
      expect(load).toHaveBeenCalledTimes(1);
      vi.setSystemTime(Date.now() + 11_000);
      prefetch({ key: "waiting", load });
      expect(load).toHaveBeenCalledTimes(2);
    } finally {
      vi.useRealTimers();
    }
  });

  it("keeps a read that puts several requests together under its own key", async () => {
    prefetch({ key: "counts Invoice,Customer", load: async () => ({ both: 2 }) });
    await settle();
    expect(recall("counts Invoice,Customer")?.data).toEqual({ both: 2 });
  });

  it("asks once for what two screens show, and again for what comes after", async () => {
    let asked = 0;
    const answers: ((n: number) => void)[] = [];
    const read = { key: "what waits", load: () => new Promise<number>((resolve) => { asked += 1; answers.push(resolve); }) };
    const rail = share(read, true);
    expect(share(read, true)).toBe(rail);
    expect(asked).toBe(1);
    answers[0](3);
    expect(await rail).toBe(3);
    await settle();
    void share(read, true);
    expect(asked).toBe(2);
    // One that began before a person's change is never taken for what they see after it.
    vi.useFakeTimers({ now: Date.now() + 1000 });
    void share(read, false);
    vi.useRealTimers();
    expect(asked).toBe(3);
  });

  it("holds at most MOST answers, and lets the least recently used go first", async () => {
    for (let i = 0; i < MOST; i++) prefetch(() => tool("read", { object: `Invoice/${i}` }));
    await settle();
    expect(cacheSize()).toBe(MOST);
    // Using the first makes it the newest, so the second is the one to go.
    expect(recall(requestKey("/tools/read", { object: "Invoice/0" }))).toBeDefined();
    prefetch(() => tool("read", { object: "Invoice/new" }));
    await settle();
    expect(cacheSize()).toBe(MOST);
    expect(recall(requestKey("/tools/read", { object: "Invoice/0" }))).toBeDefined();
    expect(recall(requestKey("/tools/read", { object: "Invoice/1" }))).toBeUndefined();
    expect(recall(requestKey("/tools/read", { object: "Invoice/new" }))).toBeDefined();
  });

  it("is wiped at once, and an answer that comes back after never lands in it", async () => {
    prefetch(() => tool("read", { object: "Invoice/1" }));
    await settle();
    expect(cacheSize()).toBe(1);
    clearLoadCache();
    expect(cacheSize()).toBe(0);

    // A read for the last person still on its way when the cache is wiped is dropped when it arrives.
    stubFetch(false);
    prefetch(() => tool("read", { object: "Invoice/2" }));
    expect(pending).toHaveLength(1);
    clearLoadCache();
    pending[0].answer({ title: "the last person's" });
    await settle();
    expect(cacheSize()).toBe(0);
    expect(recall(requestKey("/tools/read", { object: "Invoice/2" }))).toBeUndefined();
  });

  it("gives a read started ahead to the screen that makes it once, and never after it's wiped", async () => {
    prefetch(() => tool("read", { object: "Invoice/1" }));
    expect(fetched).toHaveBeenCalledTimes(1);
    // Pointed at twice, it's still one request.
    prefetch(() => tool("read", { object: "Invoice/1" }));
    expect(fetched).toHaveBeenCalledTimes(1);
    // The screen takes it as its own fresh read.
    await tool("read", { object: "Invoice/1" });
    expect(fetched).toHaveBeenCalledTimes(1);
    // The next screen to make it reads again.
    await tool("read", { object: "Invoice/1" });
    expect(fetched).toHaveBeenCalledTimes(2);

    prefetch(() => tool("read", { object: "Invoice/2" }));
    clearLoadCache();
    await tool("read", { object: "Invoice/2" });
    expect(fetched).toHaveBeenCalledTimes(4);
  });
});

describe("updates that come faster than answers", () => {
  it("wait for the answer on its way, and are one read after it, however many there were", () => {
    const turn = turns();
    expect(turn.arrived()).toBe(true);
    turn.began();
    // None of these starts a read, which would drop the answer of the one that's going on.
    expect([turn.arrived(), turn.arrived(), turn.arrived()]).toEqual([false, false, false]);
    expect(turn.ended()).toBe(true);
    turn.began();
    expect(turn.ended()).toBe(false);
    expect(turn.arrived()).toBe(true);
  });

  it("forget what waited when something else is read, which has it already", () => {
    const turn = turns();
    turn.began();
    expect(turn.arrived()).toBe(false);
    turn.began();
    expect(turn.ended()).toBe(false);
  });
});
