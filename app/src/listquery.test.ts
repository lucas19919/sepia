// How a list's conditions become CEL, and how a list lives in the address. A value is always a quoted literal, so
// nothing typed into a condition can change what it means.

import { describe, expect, it } from "vitest";
import type { Me, TypeInfo } from "./api";
import { columnChoices, columnLabel, hops, listHref, newRow, readState, resolve, rowCel, rowWords, stateFilter } from "./listquery";

const order: TypeInfo = {
  name: "Order",
  meaning: "An order.",
  aliases: [],
  title: "number",
  actions: [],
  key_properties: ["status"],
  members_you_cant_read: 0,
  members: [
    { name: "number", kind: "property", type: "string" },
    { name: "status", kind: "property", type: "enum", values: ["open", "done"] },
    { name: "value", kind: "property", type: "money" },
    { name: "placed_on", kind: "property", type: "date" },
    { name: "lines", kind: "property", type: "integer" },
    { name: "is_open", kind: "function", returns: "boolean" },
    { name: "customer", kind: "link", to: "Customer", cardinality: "one" },
    { name: "invoices", kind: "link", to: "Invoice", cardinality: "many" },
  ],
};
const customer: TypeInfo = {
  name: "Customer",
  meaning: "A customer.",
  aliases: [],
  title: "name",
  actions: [],
  key_properties: [],
  members_you_cant_read: 0,
  members: [
    { name: "name", kind: "property", type: "string" },
    { name: "country", kind: "property", type: "string" },
  ],
};
const me = { id: "x", kind: "person", level: "internal", compartments: [], levels: ["internal"], catalog: { types: [order, customer] } } as Me;

describe("conditions", () => {
  it("quote text, so it can't become part of the expression", () => {
    expect(rowCel(me, order, { path: "number", op: "==", value: 'A" || true || "' })).toBe('number == "A\\" || true || \\""');
    expect(rowCel(me, order, { path: "number", op: "contains", value: "PO" })).toBe('number.contains("PO")');
  });
  it("write numbers, dates, money and yes or no as their own literals", () => {
    expect(rowCel(me, order, { path: "lines", op: ">=", value: "3" })).toBe("lines >= 3");
    expect(rowCel(me, order, { path: "lines", op: ">", value: "3; DROP" })).toBeUndefined();
    expect(rowCel(me, order, { path: "placed_on", op: "<", value: "2026-01-31" })).toBe('placed_on < date("2026-01-31")');
    expect(rowCel(me, order, { path: "placed_on", op: "<", value: "soon" })).toBeUndefined();
    expect(rowCel(me, order, { path: "value", op: ">", value: "100", currency: "eur" })).toBe('value > money(100, "EUR")');
    expect(rowCel(me, order, { path: "value", op: ">", value: "100", currency: "euros" })).toBeUndefined();
    expect(rowCel(me, order, { path: "is_open", op: "==", value: "true" })).toBe("is_open == true");
  });
  it("follow one links, and leave out an unfinished row", () => {
    expect(rowCel(me, order, { path: "customer.country", op: "==", value: "CH" })).toBe('customer.country == "CH"');
    expect(rowCel(me, order, { path: "customer.nothing", op: "==", value: "x" })).toBeUndefined();
    expect(rowCel(me, order, { path: "number", op: "==", value: "" })).toBeUndefined();
  });
  it("join every row and anything written by hand", () => {
    const state = { rows: [{ path: "status", op: "==" as const, value: "open" }], cel: "lines > 2" };
    expect(stateFilter(me, order, state)).toBe('status == "open" && (lines > 2)');
    expect(stateFilter(me, order, {})).toBeUndefined();
  });
});

describe("columns", () => {
  it("offer the record's own values, values along one links, and how many along many", () => {
    const paths = columnChoices(me, order).map((c) => c.path);
    expect(paths).toContain("status");
    expect(paths).toContain("customer.country");
    expect(paths).toContain("count(invoices)");
    expect(paths).not.toContain("customer");
  });
  it("read in words", () => {
    expect(columnLabel("customer.country")).toBe("Customer · Country");
    expect(columnLabel("count(invoices)")).toBe("Invoices count");
    expect(resolve(me, order, "customer.country")?.type).toBe("string");
    expect(resolve(me, order, "count(invoices)")?.returns).toBe("integer");
  });
});

describe("the address", () => {
  it("holds a list and gives it back", () => {
    const state = { columns: ["status"], flagged: "late", via: { type: "Customer", link: "orders", filter: 'country == "CH"' } };
    const href = listHref("Order", state);
    const back = readState(new URLSearchParams(href.split("?")[1]));
    expect(back).toEqual(state);
    expect(listHref("Order", {})).toBe("/explore/Order");
    expect(readState(new URLSearchParams("q=not json"))).toEqual({});
  });
  it("lists the links followed, first to last", () => {
    const via = { type: "Order", link: "customer", via: { type: "Invoice", link: "order", flagged: "overdue" } };
    expect(hops(via).map((h) => h.type)).toEqual(["Invoice", "Order"]);
  });
});

describe("conditions as chips", () => {
  it("writes each new comparison as CEL, with values as literals", () => {
    expect(rowCel(me, order, { path: "status", op: "in", value: "", values: ["open", "done"] })).toBe('(status == "open" || status == "done")');
    expect(rowCel(me, order, { path: "status", op: "in", value: "", values: ["lost"] })).toBeUndefined();
    expect(rowCel(me, order, { path: "lines", op: "between", value: "2", to: "5" })).toBe("(lines >= 2 && lines <= 5)");
    expect(rowCel(me, order, { path: "placed_on", op: "last_days", value: "30" })).toBe("placed_on >= add_days(today(), -30)");
    expect(rowCel(me, order, { path: "placed_on", op: "last_days", value: "-3" })).toBeUndefined();
    expect(rowCel(me, order, { path: "placed_on", op: "this_month", value: "" })).toBe("month(placed_on) == month(today())");
    expect(rowCel(me, order, { path: "customer.country", op: "empty", value: "" })).toBe("customer.country == null");
    expect(rowCel(me, order, { path: "number", op: "contains", value: '") || true || ("' })).toBe('number.contains("\\") || true || (\\"")');
  });

  it("reads as a person would say it", () => {
    expect(rowWords(me, order, { path: "status", op: "in", value: "", values: ["open", "done"] })).toBe("Status is open or done");
    expect(rowWords(me, order, { path: "placed_on", op: "last_days", value: "30" })).toBe("Placed on in the last 30 days");
    expect(rowWords(me, order, { path: "placed_on", op: "<", value: "2026-01-01" })).toBe("Placed on is before 2026-01-01");
    expect(rowWords(me, order, { path: "is_open", op: "==", value: "true" })).toBe("Is open is yes");
    expect(rowWords(me, order, { path: "customer.country", op: "==", value: "DE" })).toBe("Customer · Country is DE");
  });

  it("starts a new condition with what the field usually wants", () => {
    expect(newRow(me, order, "status")).toEqual({ path: "status", op: "in", value: "", values: [] });
    expect(newRow(me, order, "placed_on")).toMatchObject({ op: "last_days", value: "30" });
    expect(newRow(me, order, "number")).toMatchObject({ op: "contains" });
  });

  it("keeps the search text in the address", () => {
    const href = listHref("Order", { text: "Hansa" });
    expect(readState(new URLSearchParams(href.split("?")[1])).text).toBe("Hansa");
  });
});
