// What the frame says Sepia is working on: a few words for each job, real progress only, how many when
// there are several, and where each one's result will be.

import { afterEach, describe, expect, it } from "vitest";
import { setLanguage } from "./i18n";
import { detail, frameLabel, isFailed, percent, problem, what, where, type Job } from "./working";

afterEach(() => setLanguage("en"));

const now = Date.UTC(2026, 11, 22, 10, 0, 0);
const importing: Job = { id: "file:1", kind: "import", file: "leads-2026-12-21.csv", type: "Lead", progress: { done: 266, of: 665 }, started: now - 120_000 };
const drafting: Job = { id: "file:2", kind: "file_draft", file: "leads.csv", model: "claude-sonnet-5-5", started: now - 5_000 };
const change: Job = { id: "run:4", kind: "draft", change: "grow_3", title: "Track leads", model: "claude-sonnet-5-5", started: now - 60_000 };

describe("the frame's label", () => {
  it("says the one job in a few words, with its progress when it's known", () => {
    expect(frameLabel([importing])).toBe("Importing 665 leads · 40%");
    expect(frameLabel([drafting])).toBe("Drafting from leads.csv");
    expect(frameLabel([{ ...importing, progress: null }])).toBe("Importing leads-2026-12-21.csv");
  });

  it("says how many when there are several", () => {
    expect(frameLabel([importing, drafting, change])).toBe("3 things in progress");
  });

  // Loading all the German takes a busy machine longer than the usual five seconds.
  it("is German in German", async () => {
    await setLanguage("de");
    expect(frameLabel([drafting])).toBe("Entwurf aus leads.csv");
    expect(frameLabel([importing, change])).toBe("2 Vorgänge laufen");
  }, 30_000);
});

describe("each job", () => {
  it("shows only real progress", () => {
    expect(percent(importing)).toBe(40);
    expect(percent(drafting)).toBeUndefined();
    expect(percent({ ...importing, progress: { done: 0, of: 0 } })).toBeUndefined();
    expect(detail(importing, now)).toBe("40% · Started 2 minutes ago");
  });

  it("links to where its result will be", () => {
    expect(where(importing)).toEqual({ href: "/explore/Lead", label: "Open leads" });
    expect(where(change)).toEqual({ href: "/build/changes/grow_3", label: "Open the change" });
    expect(where({ id: "run:9", kind: "sync", started: now })).toEqual({ href: "/build/data", label: "Open sources" });
    expect(where(drafting)).toBeUndefined();
    // An import whose rows all wait for someone's decision points there.
    expect(where({ ...importing, finished: now, ok: true, outcome: { made: 0, waiting: 12 } })?.href).toBe("/decisions");
  });

  it("says how it ended", () => {
    const done = { ...importing, finished: now - 60_000, ok: true, outcome: { made: 650, waiting: 15 } };
    expect(detail(done, now)).toBe("650 made · 15 wait for a decision · Done 1 minute ago");
    expect(what(done)).toBe("Imported 665 leads");
    const stopped: Job = { ...importing, finished: now, ok: false, outcome: { problem: { message: "Lead has no action that makes one.", fix: "Ask whoever looks after the model." } } };
    expect(isFailed(stopped)).toBe(true);
    expect(problem(stopped)).toBe("Lead has no action that makes one. Ask whoever looks after the model.");
    expect(problem({ ...change, finished: now, ok: false })).toBeUndefined();
    expect(what(change)).toBe("Drafting a change");
  });
});
