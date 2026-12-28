// Click to quote, on AdventureWorks: a line's supplier date read from a confidential PDF carries "Page 1",
// which opens the PDF beside the dossier at the quoted words. A buyer who may read the line but not the PDF sees only
// "Source withheld", and nothing of the PDF reaches their page.
// With E2E_SHOTS set to a folder, it keeps a screenshot of each reader's view there, for the PR.

import { expect, test } from "@playwright/test";
import { me, recordPath, signIn } from "./helpers";

const SEPIA = { "X-Sepia": "1" };
const PDF = "e2e-quote-confirmation";
const NAME = "Order confirmation E2E-7731.pdf";

test("a value read from a document opens its passage, and a reader below the document sees only that it's withheld", async ({ page, browser, baseURL }) => {
  await signIn(page);
  const types: { name: string }[] = (await me(page.request)).catalog.types;
  test.skip(!types.some((t) => t.name === "OrderLine"), "AdventureWorks's order lines and their supplier dates");
  const call = async (name: string, args: Record<string, unknown>) => (await page.request.post(`/tools/${name}`, { headers: SEPIA, data: args })).json();

  // A buyer who may read order lines but not what only finance may.
  const levels: string[] = (await me(page.request)).levels;
  await page.request.post("/api/settings", { headers: SEPIA, data: { do: "add_person", id: "e2e_buyer", level: levels[1], compartments: ["procurement"], password: process.env.E2E_PASSWORD ?? "" } });
  const context = await browser.newContext({ baseURL });
  const buyer = await context.newPage();
  await signIn(buyer, "e2e_buyer");

  // An open line the buyer may read.
  const lines = await (await buyer.request.post("/tools/query", { headers: SEPIA, data: { type: "OrderLine", filter: "is_open", fields: ["due_date"], limit: 1 } })).json();
  const line: string = lines.records[0].object;
  const date = "2031-03-14";

  // First the buyer reads a date from the supplier's email, which needs a second person: it waits, to confirm.
  const mail = await call("ingest_document", {
    id: "e2e-quote-mail",
    source: "mail",
    filename: "Re: your order.eml",
    mime_type: "message/rfc822",
    level: levels[1],
    links: [{ object: line }],
    chunks: [{ chunk_index: 0, page: 1, text: "Sorry for the wait. We can ship on 2031-03-07 at the latest." }],
  });
  expect(mail.error, JSON.stringify(mail)).toBeUndefined();
  const asked = await (await buyer.request.post("/tools/run_action", { headers: SEPIA, data: { object: line, action: "record_supplier_date", params: { new_date: "2031-03-07" }, quotes: { new_date: { cite: "Document/e2e-quote-mail#chunk.0", text: "2031-03-07" } }, reason: "The supplier wrote.", key: `e2e-quote-mail-${line}` } })).json();
  expect(asked.state, JSON.stringify(asked)).toBe("waiting");
  await page.goto(recordPath(line));
  const value = page.locator('[data-value="supplier_date"]');
  await expect(value).toHaveAttribute("data-read", "to_confirm");
  await expect(value.locator("[data-source]")).toHaveText("Email");
  await value.locator("[data-source]").click();
  const sheet = page.locator("[data-quote-sheet]");
  await expect(sheet.locator("mark[data-quote]")).toHaveText("2031-03-07");
  await expect(sheet.locator("[data-reject]")).toBeVisible();
  await value.scrollIntoViewIfNeeded();
  if (process.env.E2E_SHOTS) await page.screenshot({ path: `${process.env.E2E_SHOTS}/quote-to-confirm.png` });
  // Reject declines it, and the value is no longer waiting. Empty again, it's folded away with the other empty ones.
  await sheet.locator("[data-reject]").click();
  await expect(page.locator('[data-value="supplier_date"][data-read="to_confirm"]')).toHaveCount(0);
  await sheet.getByRole("button", { name: "Close" }).click();

  // Then the data manager reads it from the supplier's confirmation, a PDF only finance may read.
  const kept = await call("ingest_document", {
    id: PDF,
    source: "mail",
    filename: NAME,
    mime_type: "application/pdf",
    level: "confidential",
    compartments: ["finance"],
    links: [{ object: line }],
    chunks: [{ chunk_index: 0, page: 1, text: `Order confirmation E2E-7731. Delivery on ${date}, ex works.` }],
  });
  expect(kept.error, JSON.stringify(kept)).toBeUndefined();
  const ran = await call("run_action", { object: line, action: "record_supplier_date", params: { new_date: date }, quotes: { new_date: { cite: `Document/${PDF}#chunk.0`, text: date } }, reason: "The supplier confirmed it.", key: `e2e-quote-${line}` });
  expect(ran.error, JSON.stringify(ran)).toBeUndefined();

  // The value's mark opens the PDF at the words.
  await page.reload();
  await expect(value.locator("[data-source]")).toHaveText("Page 1");
  await value.locator("[data-source]").click();
  await expect(sheet.getByRole("heading", { name: NAME })).toBeVisible();
  await expect(sheet.locator("mark[data-quote]")).toHaveText(date);
  await expect(sheet.locator("[data-extract]")).toContainText("e2e");
  await value.scrollIntoViewIfNeeded();
  if (process.env.E2E_SHOTS) await page.screenshot({ path: `${process.env.E2E_SHOTS}/quote-cleared.png` });

  // The buyer, who may read the line but not the PDF.
  await buyer.goto(recordPath(line));
  const theirs = buyer.locator('[data-value="supplier_date"]');
  await expect(theirs.locator("[data-source-withheld]")).toHaveText("Source withheld");
  await expect(theirs.locator("[data-source]")).toHaveCount(0);
  await theirs.scrollIntoViewIfNeeded();
  const html = await buyer.content();
  for (const trace of [PDF, NAME, "E2E-7731"]) expect(html).not.toContain(trace);
  if (process.env.E2E_SHOTS) await buyer.screenshot({ path: `${process.env.E2E_SHOTS}/quote-withheld.png` });
  await context.close();
});
