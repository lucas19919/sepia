// Dates, times, numbers and money read in the reader's locale, English (en-GB) or German (de-DE), and the model's own
// names read the same in both.

import { afterEach, describe, expect, it, vi } from "vitest";
import { ago, formatAmount, formatDate, formatNumber, formatWhen, label, learnNames, lower, plural, typeLabel, typePlural } from "./format";
import { setLanguage, t } from "./i18n";

afterEach(() => setLanguage("en"));

describe("in English", () => {
  it("formats numbers, money and dates as en-GB", () => {
    expect(formatNumber(1234.567)).toBe("1,234.57");
    expect(formatAmount(1234.5, "EUR")).toBe("1,234.50 EUR");
    expect(formatAmount("75000", "USD")).toBe("75,000.00 USD");
    expect(formatDate("2026-11-02")).toBe("2 Nov 2026");
    expect(formatWhen(new Date("2026-11-02T12:00:00Z"), { weekday: "long", day: "numeric", month: "long", timeZone: "UTC" })).toBe("Monday 2 November");
  });

  it("says how long ago and counts", async () => {
    const now = Date.parse("2026-11-02T12:00:00Z");
    expect(ago("2026-11-02T11:59:40Z", now)).toBe("just now");
    expect(ago("2026-11-02T11:56:00Z", now)).toBe("4 minutes ago");
    expect(ago("2026-11-02T11:00:00Z", now)).toBe("1 hour ago");
    expect(ago("2026-10-31T12:00:00Z", now)).toBe("2 days ago");
    expect(plural(1234, t("record"), t("records"))).toBe("1,234 records");
  });
});

// The app as someone in a zone has it, whatever zone this PC is in. Each zone's formats are made once, so the app is
// loaded afresh for each.
async function readIn(zone: string) {
  vi.stubEnv("TZ", zone);
  vi.resetModules();
  const [format, i18n] = [await import("./format"), await import("./i18n")];
  return { ...format, setLanguage: i18n.setLanguage };
}

describe("in the reader's own time zone", () => {
  afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllEnvs();
    vi.resetModules();
  });

  it("reads a moment the same, long or short, however it's written", async () => {
    vi.useFakeTimers({ now: new Date("2026-12-27T21:00:00Z"), toFake: ["Date"] });
    for (const [zone, clock] of [["Europe/Berlin", "21:49"], ["America/New_York", "15:49"], ["Asia/Kolkata", "02:19"], ["UTC", "20:49"]]) {
      const f = await readIn(zone);
      const day = zone === "Asia/Kolkata" ? "28 Dec 2026" : "27 Dec 2026";
      expect(f.formatStamp("2026-12-27 20:49:20.12+00"), zone).toBe(`${day}, ${clock}`);
      expect(f.whenWords("2026-12-27 20:49:20.12+00"), zone).toBe(clock);
      for (const same of ["2026-12-27T20:49:20Z", "2026-12-27T20:49:20.12+00:00", "2026-12-27T22:49:20+02:00", "2026-12-27 22:49:20+02"]) expect(f.formatDate(same), `${same} in ${zone}`).toBe(`${day}, ${clock}`);
    }
  });

  it("follows the clocks when they change", async () => {
    const { formatStamp } = await readIn("Europe/Berlin");
    expect(formatStamp("2026-07-01 12:00:00+00")).toBe("1 Jul 2026, 14:00");
    expect(formatStamp("2026-11-02 12:00:00+00")).toBe("2 Nov 2026, 13:00");
  });

  it("puts a moment on the reader's day across midnight", async () => {
    const berlin = await readIn("Europe/Berlin");
    expect(berlin.formatStamp("2026-12-31 23:30:00+00")).toBe("1 Jan 2027, 00:30");
    expect(berlin.formatDay("2026-12-31 23:30:00+00")).toBe("1 Jan 2027");
    await berlin.setLanguage("de");
    expect(berlin.formatStamp("2026-12-31 23:30:00+00")).toBe("1. Jan. 2027, 00:30");
    const newYork = await readIn("America/New_York");
    expect(newYork.formatStamp("2026-11-03 03:15:00+00")).toBe("2 Nov 2026, 22:15");
    expect(newYork.formatDay("2026-11-03 03:15:00+00")).toBe("2 Nov 2026");
  });

  it("never moves a plain date, or a time that says no zone", async () => {
    for (const zone of ["Pacific/Honolulu", "Europe/Berlin", "Pacific/Auckland"]) {
      const { formatDate } = await readIn(zone);
      expect(formatDate("2026-11-02"), zone).toBe("2 Nov 2026");
      expect(formatDate("2026-11-02 15:11"), zone).toBe("2 Nov 2026, 15:11");
      expect(formatDate("2026-11-02T15:11:20.5"), zone).toBe("2 Nov 2026, 15:11");
      // An hour Berlin's clocks skip.
      expect(formatDate("2026-03-29 02:30:00"), zone).toBe("29 Mar 2026, 02:30");
    }
  });

  it("keeps an export in UTC", async () => {
    const { formatUtc } = await readIn("America/New_York");
    expect(formatUtc("2026-11-02 01:11:20.12+00")).toBe("2 Nov 2026, 01:11");
    expect(formatUtc("2026-11-02T01:11:20+02:00")).toBe("1 Nov 2026, 23:11");
    expect(formatUtc("2026-11-02 01:11:20")).toBe("2 Nov 2026, 01:11");
    expect(formatUtc("2026-11-02")).toBe("2 Nov 2026");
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
  it("formats numbers, money and dates as de-DE", async () => {
    await setLanguage("de");
    expect(formatNumber(1234.567)).toBe("1.234,57");
    expect(formatAmount(1234.5, "EUR")).toBe("1.234,50 EUR");
    expect(formatAmount("75000", "USD")).toBe("75.000,00 USD");
    expect(formatDate("2026-11-02")).toBe("2. Nov. 2026");
    expect(formatWhen(new Date("2026-11-02T12:00:00Z"), { weekday: "long", day: "numeric", month: "long", timeZone: "UTC" })).toBe("Montag, 2. November");
  });

  it("says how long ago and counts", async () => {
    await setLanguage("de");
    const now = Date.parse("2026-11-02T12:00:00Z");
    expect(ago("2026-11-02T11:59:40Z", now)).toBe("gerade eben");
    expect(ago("2026-11-02T11:56:00Z", now)).toBe("vor 4 Minuten");
    expect(ago("2026-11-02T11:00:00Z", now)).toBe("vor 1 Stunde");
    expect(ago("2026-10-31T12:00:00Z", now)).toBe("vor 2 Tagen");
    expect(plural(1234, t("record"), t("records"))).toBe("1.234 Datensätze");
  });

  it("leaves the model's own names as the model wrote them", async () => {
    await setLanguage("de");
    expect(typeLabel("SalesOrder")).toBe("Sales order");
    expect(label("payment_terms_days", "days")).toBe("Payment terms");
    expect(lower(typePlural("SalesOrder"))).toBe("Sales orders");
  });

  it("reads Sepia's own types in the reader's language, and a firm's of the same name as the firm wrote it", async () => {
    learnNames([{ name: "Decision", members: [], builtin: true }, { name: "Agent", members: [] }]);
    expect([typeLabel("Decision"), typePlural("Decision"), typePlural("Agent")]).toEqual(["Decision", "Decisions", "Agents"]);
    await setLanguage("de");
    expect([typeLabel("Decision"), typePlural("Decision"), typePlural("Agent")]).toEqual(["Entscheidung", "Entscheidungen", "Agents"]);
    learnNames([]);
  });

  it("fills blanks where German puts them", async () => {
    await setLanguage("de");
    expect(t("{n} late", { n: formatNumber(1200) })).toBe("1.200 überfällig");
  });
});
