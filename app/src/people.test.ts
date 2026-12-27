// Names are only ever the signed-in person's: what the last one could see is forgotten, and an answer still on its way
// to them is dropped.

import { createElement } from "react";
import { renderToString } from "react-dom/server";
import { beforeEach, expect, it, vi } from "vitest";
import { forgetNames, rememberNames, useNames } from "./people";

let answers: ((people: Record<string, string>) => void)[] = [];
vi.mock("./api", () => ({ tool: () => new Promise((resolve) => answers.push((people) => resolve({ people }))) }));

const shown = (id: string) => renderToString(createElement(() => useNames()(id)));
const settle = () => new Promise((resolve) => setTimeout(resolve, 0));

beforeEach(() => {
  forgetNames();
  answers = [];
});

it("asks for a name once, and shows the sign-in name until it's known", async () => {
  expect(shown("ida")).toBe("ida");
  shown("ida");
  await settle();
  expect(answers).toHaveLength(1);
  answers[0]({ ida: "Ida Berg" });
  await settle();
  expect(shown("ida")).toBe("Ida Berg");
});

it("forgets every name when someone else signs in", () => {
  rememberNames({ ida: "Ida Berg" });
  expect(shown("ida")).toBe("Ida Berg");
  forgetNames();
  expect(shown("ida")).toBe("ida");
});

it("drops an answer the last person asked for", async () => {
  shown("ida");
  await settle();
  forgetNames();
  answers[0]({ ida: "Ida Berg" });
  await settle();
  expect(shown("ida")).toBe("ida");
});
