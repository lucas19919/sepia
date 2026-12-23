// Exported cells can't run as formulas in a spreadsheet.

import { describe, expect, it } from "vitest";
import { csvCell } from "./csv";

describe("csvCell", () => {
  it("puts a quote mark before a cell a spreadsheet would run as a formula", () => {
    expect(csvCell("=HYPERLINK(\"http://x.example\")")).toBe("\"'=HYPERLINK(\"\"http://x.example\"\")\"");
    expect(csvCell("+cmd|' /C calc'!A0")).toBe("'+cmd|' /C calc'!A0");
    expect(csvCell("-2+3")).toBe("'-2+3");
    expect(csvCell("@SUM(A1)")).toBe("'@SUM(A1)");
    expect(csvCell("\t=1")).toBe("'\t=1");
    expect(csvCell("\r=1")).toBe("\"'\r=1\"");
  });

  it("leaves plain text and plain numbers as they are", () => {
    expect(csvCell("Nordic Star")).toBe("Nordic Star");
    expect(csvCell("-12.5")).toBe("-12.5");
    expect(csvCell("+3")).toBe("+3");
    expect(csvCell("a,b")).toBe("\"a,b\"");
    expect(csvCell("")).toBe("");
  });
});
