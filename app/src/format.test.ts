// Dates, times, numbers and money read in the reader's locale, English (en-GB) or German (de-DE), and the model's own
// names read the same in both.

import { afterEach, describe, expect, it } from "vitest";
import { ago, formatAmount, formatDate, formatNumber, formatStamp, formatWhen, label, learnNames, plural, typeLabel, typePlural } from "./format";
import { setLanguage, t } from "./i18n";

afterEach(() => setLanguage("en"));

describe("in English", () => {
  it("formats numbers, money and dates as en-GB", () => {
    expect(formatNumber(1234.567)).toBe("1,234.57");
    expect(formatAmount(1234.5, "EUR")).toBe("1,234.50 EUR");
    expect(formatAmount("75000", "USD")).toBe("75,000.00 USD");
    expect(formatDate("2026-11-02")).toBe("2 Nov 2026");
    expect(formatStamp("2026-11-02 15:11:20.12+00")).toBe("2 Nov 2026, 15:11");
    expect(formatWhen(new Date("2026-11-02T12:00:00Z"), { weekday: "long", day: "numeric", month: "long", timeZone: "UTC" })).toBe("Monday 2 November");
  });

  it("says how long ago and counts", () => {
    const now = Date.parse("2026-11-02T12:00:00Z");
    expect(ago("2026-11-02T11:59:40Z", now)).toBe("just now");
    expect(ago("2026-11-02T11:56:00Z", now)).toBe("4 minutes ago");
    expect(ago("2026-11-02T11:00:00Z", now)).toBe("1 hour ago");
    expect(ago("2026-10-31T12:00:00Z", now)).toBe("2 days ago");
    expect(plural(1234, t("record"), t("records"))).toBe("1,234 records");
  });
});

describe("names from a file in another script", () => {
  it("are read as the file has them, wherever they're shown", () => {
    learnNames([
      { name: "Patsienty", label: "пациенты", members: [{ name: "imya", kind: "property", label: "Имя" }, { name: "otdelenie", kind: "property", value_labels: { kardiologiya: "Кардиология" } }] },
      { name: "SalesOrder", members: [{ name: "placed_on", kind: "property" }] },
    ]);
    expect([typeLabel("Patsienty"), typePlural("Patsienty"), label("imya"), label("kardiologiya")]).toEqual(["Пациенты", "Пациенты", "Имя", "Кардиология"]);
    expect([typeLabel("SalesOrder"), typePlural("SalesOrder"), label("placed_on")]).toEqual(["Sales order", "Sales orders", "Placed on"]);
    // The next catalog is the one that counts.
    learnNames([]);
    expect(label("imya")).toBe("Imya");
  });
});

describe("in German", () => {
  it("formats numbers, money and dates as de-DE", () => {
    setLanguage("de");
    expect(formatNumber(1234.567)).toBe("1.234,57");
    expect(formatAmount(1234.5, "EUR")).toBe("1.234,50 EUR");
    expect(formatAmount("75000", "USD")).toBe("75.000,00 USD");
    expect(formatDate("2026-11-02")).toBe("2. Nov. 2026");
    expect(formatStamp("2026-11-02 15:11:20.12+00")).toBe("2. Nov. 2026, 15:11");
    expect(formatWhen(new Date("2026-11-02T12:00:00Z"), { weekday: "long", day: "numeric", month: "long", timeZone: "UTC" })).toBe("Montag, 2. November");
  });

  it("says how long ago and counts", () => {
    setLanguage("de");
    const now = Date.parse("2026-11-02T12:00:00Z");
    expect(ago("2026-11-02T11:59:40Z", now)).toBe("gerade eben");
    expect(ago("2026-11-02T11:56:00Z", now)).toBe("vor 4 Minuten");
    expect(ago("2026-11-02T11:00:00Z", now)).toBe("vor 1 Stunde");
    expect(ago("2026-10-31T12:00:00Z", now)).toBe("vor 2 Tagen");
    expect(plural(1234, t("record"), t("records"))).toBe("1.234 Datensätze");
  });

  it("leaves the model's own names as the model wrote them", () => {
    setLanguage("de");
    expect(typeLabel("SalesOrder")).toBe("Sales order");
    expect(label("payment_terms_days", "days")).toBe("Payment terms");
  });

  it("fills blanks where German puts them", () => {
    setLanguage("de");
    expect(t("{n} open", { n: formatNumber(1200) })).toBe("1.200 offen");
  });
});
