// An app's Overview tab: its period, its compared bars, and where its numbers open.

import { describe, expect, it } from "vitest";
import { barFilter, barRows, filterArgs, isPicked, months, pickedOn, setLink, toggled } from "./overview";

const cell = (value: unknown, set: string | null = null) => ({ value, count: 1, set });

describe("an overview", () => {
  it("reads its period in months", () => {
    expect([months("6m"), months("12m"), months("24m"), months("")]).toEqual([6, 12, 24, 12]);
  });

  it("puts each bar beside the same group of the measure it's compared with, and says which are over", () => {
    const logged = [
      { group: "Relaunch", now: cell(118, "name == \"Relaunch\"") },
      { group: "Booking", now: cell(64, "name == \"Booking\"") },
      { group: "Hosting", now: cell(22) },
    ];
    const budget = [
      { group: "Hosting", now: cell(48) },
      { group: "Relaunch", now: cell(120) },
      { group: "Booking", now: cell(40) },
    ];
    const rows = barRows(logged, budget);
    expect(rows.map((r) => [r.group.group, r.plan?.value, r.over])).toEqual([
      ["Relaunch", 120, false],
      ["Booking", 40, true],
      ["Hosting", 48, false],
    ]);
    // The widest of both measures is the whole track.
    expect(rows[0].planWidth).toBe(100);
    expect(Math.round(rows[1].width)).toBe(53);
    expect(rows[0].now.set).toBe('name == "Relaunch"');
  });

  it("draws amounts by their amount, a group with nothing compared alone, and at most as many as asked", () => {
    const won = [1, 2, 3, 4, 5].map((n) => ({ group: `S${n}`, now: cell({ amount: n * 1000, currency: "EUR" }) }));
    const rows = barRows(won, [], 3);
    expect(rows.map((r) => [r.group.group, Math.round(r.width), r.plan, r.over])).toEqual([
      ["S1", 33, undefined, false],
      ["S2", 67, undefined, false],
      ["S3", 100, undefined, false],
    ]);
  });

  it("opens a number's records in Explore as a set it carried there, and the whole type when it has no condition", () => {
    const narrowed = new URL(setLink("Opportunity", "(is_open)"), "http://sepia.test");
    expect(narrowed.pathname).toContain("Opportunity");
    expect(decodeURIComponent(narrowed.search)).toContain("(is_open)");
    expect(decodeURIComponent(narrowed.search)).toContain("apps");
    const whole = new URL(setLink("Lead", null), "http://sepia.test");
    expect(decodeURIComponent(whole.search)).not.toContain("cel");
  });

  it("turns a bar into a filter on its type and breakdown, and none for a group that can't be one", () => {
    expect(barFilter("Lead", "stage", "won", "Stage: Won")).toEqual({ type: "Lead", path: "stage", value: "won", label: "Stage: Won" });
    expect(barFilter("Opportunity", "client", "Client/7", "Kestrel")?.value).toBe("Client/7");
    expect(barFilter("Lead", "stage", null, "Stage: None")?.value).toBeNull();
    expect(barFilter("Lead", "stage", { withheld: true }, "Withheld")).toBeUndefined();
    expect(barFilter("Lead", "amount", { amount: 5, currency: "EUR" }, "5 EUR")).toBeUndefined();
    expect(barFilter("Lead", undefined, "won", "Won")).toBeUndefined();
  });

  it("toggles a filter on and off, keeps the others, and sends the engine only what it checks", () => {
    const won = barFilter("Lead", "stage", "won", "Won")!;
    const lost = barFilter("Lead", "stage", "lost", "Lost")!;
    const kestrel = barFilter("Opportunity", "client", "Client/7", "Kestrel")!;
    const on = toggled(toggled(toggled([], won), lost), kestrel);
    expect(on.map((f) => f.value)).toEqual(["won", "lost", "Client/7"]);
    expect(toggled(on, { ...won, label: "again" }).map((f) => f.value)).toEqual(["lost", "Client/7"]);
    expect(filterArgs(on)[2]).toEqual({ type: "Opportunity", path: "client", value: "Client/7" });
    // The chart a filter was picked on shows its picked bars.
    const picked = pickedOn(on, "Lead", "stage");
    expect(picked.length).toBe(2);
    expect([isPicked(picked, "won"), isPicked(picked, "new")]).toEqual([true, false]);
    expect(pickedOn(on, "Lead", "source")).toEqual([]);
  });
});
