// The engine's values as every screen reads them: one that's withheld, an outsider's words, an amount of money.

/** Whether the engine withheld a value from this reader. */
export const isWithheld = (v: unknown): boolean => typeof v === "object" && v !== null && (v as { withheld?: unknown }).withheld === true;

/** A value's own words, without the mark that says someone outside wrote them. A value that has none gives nothing. */
export function plainText(v: unknown): string {
  if (v === null || v === undefined) return "";
  if (typeof v !== "object") return String(v);
  return "untrusted_text" in v ? plainText(v.untrusted_text) : "";
}

/** A value as a number, for drawing: an amount's amount. */
export function amountOf(v: unknown): number | undefined {
  if (typeof v === "number") return v;
  return v && typeof v === "object" && "amount" in v ? Number(v.amount) : undefined;
}

/** What a chart, a bar or a filter knows a group by. */
export const keyOf = (group: unknown): string => JSON.stringify(group ?? null);

/** A list with `item` taken out if it's there, or put in. */
export const toggled = (list: string[], item: string): string[] => (list.includes(item) ? list.filter((x) => x !== item) : [...list, item]);
