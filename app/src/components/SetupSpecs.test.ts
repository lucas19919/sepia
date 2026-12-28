import { expect, test } from "vitest";
import { SPECS } from "./SetupSpecs";

const files = Object.keys(import.meta.glob("../logos/*.svg")).map((path) => path.split("/").pop()!.replace(".svg", ""));

test("every AI provider has its logo, and every logo a setup names is there", () => {
  const specs = Object.values(SPECS);
  // Any other API is nobody's in particular.
  expect(specs.filter((s) => s.where === "ai" && s.id !== "other" && !s.logo).map((s) => s.id)).toEqual([]);
  expect(specs.filter((s) => s.logo && !files.includes(s.logo)).map((s) => s.id)).toEqual([]);
});
