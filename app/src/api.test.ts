import { afterEach, expect, test, vi } from "vitest";
import { Refused, request } from "./api";

const MOVED = { error: "model_mismatch", message: "The store was loaded with a different model." };

/** Answers each request with the next of these, and the last one from then on. */
function answering(...replies: unknown[]) {
  const asked = vi.fn(async () => ({ status: 200, json: async () => (replies.length > 1 ? replies.shift() : replies[0]) }));
  vi.stubGlobal("fetch", asked);
  return asked;
}

afterEach(() => vi.unstubAllGlobals());

test("a call that a published change got in the way of is made again, and answered by the new model", async () => {
  const asked = answering(MOVED, { records: [] });
  await expect(request("/tools/query", { type: "Order" })).resolves.toEqual({ records: [] });
  expect(asked).toHaveBeenCalledTimes(2);
});

test("a store that stays on another model is said, and so is any other refusal, at once", async () => {
  const always = answering(MOVED);
  await expect(request("/api/me")).rejects.toThrow(Refused);
  expect(always).toHaveBeenCalledTimes(4);
  const refused = answering({ error: "not_found", message: "There's no such record." });
  await expect(request("/tools/record", { object: "Order/1" })).rejects.toThrow("There's no such record.");
  expect(refused).toHaveBeenCalledTimes(1);
});
