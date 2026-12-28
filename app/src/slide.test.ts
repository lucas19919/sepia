import { describe, expect, it, vi } from "vitest";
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
  });

  it("puts what has no tab past the last one, under More", () => {
    expect(wayBetween("/build", "/settings", TABS)).toBe(1);
    expect(wayBetween("/settings", "/", TABS)).toBe(-1);
  });
});
