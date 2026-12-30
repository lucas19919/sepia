import { describe, expect, it, vi } from "vitest";
import { turnsPage } from "./places";
import { wayBetween } from "./slide";

// The router reads the address as it loads, which only a browser has.
vi.mock("./router", () => ({ onMove: () => undefined }));

const TABS = ["", "decisions", "explore", "build"];

describe("the way a phone's page moves", () => {
  it("goes the way its tab lies", () => {
    expect(wayBetween("/", "/explore", TABS)).toBe(1);
    expect(wayBetween("/build/data", "/decisions", TABS)).toBe(-1);
  });

  it("goes right when it's further into a space, and left on the way out", () => {
    expect(wayBetween("/explore", "/explore/Part", TABS)).toBe(1);
    expect(wayBetween("/explore/Part/erp:1", "/explore/Part", TABS)).toBe(-1);
    expect(wayBetween("/explore/Part", "/explore/Part?open=Part%2Ferp%3A1", TABS)).toBe(1);
  });

  it("stays where it is between two pages as deep as each other", () => {
    expect(wayBetween("/build/data", "/build/agents", TABS)).toBe(0);
    expect(wayBetween("/explore/Part?where=a", "/explore/Part?where=b", TABS)).toBe(0);
    expect(wayBetween("/apps/crm", "/apps/crm/leads", TABS)).toBe(0);
    expect(wayBetween("/apps/crm/leads", "/apps/crm/leads?open=Lead%2Fcrm%3A1", TABS)).toBe(1);
  });

  it("puts what has no tab past the last one, under More", () => {
    expect(wayBetween("/build", "/settings", TABS)).toBe(1);
    expect(wayBetween("/settings", "/", TABS)).toBe(-1);
  });
});

describe("whether a wide window's page turns", () => {
  it("does for another page, or another view of one", () => {
    expect(turnsPage("/", "/explore")).toBe(true);
    expect(turnsPage("/build/agents", "/build/agents?view=models")).toBe(true);
  });

  it("doesn't when the same page is filtered, or something opens beside it", () => {
    expect(turnsPage("/explore/Part", "/explore/Part?where=a")).toBe(false);
    expect(turnsPage("/explore/Part", "/explore/Part?open=Part%2Ferp%3A1")).toBe(false);
  });
});
