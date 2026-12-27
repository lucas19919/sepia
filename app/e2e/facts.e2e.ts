// What a document says about a record, against what the record holds, through the real worker reading it.
// On unseen, a contract gives other payment terms than billing. Nothing in the model sets those, so Decisions says where
// to change them, the record says what the contract says, and a clerk below the contract sees none of it.
// On AdventureWorks, a supplier's letter gives a date for a line that has none, and a later one gives another: each is put
// on the line through the model's own action, and the value keeps where it was read.
// With E2E_SHOTS set to a folder, it keeps a screenshot of each view there, for the PR.

import { expect, test, type Page } from "@playwright/test";
import { makeClerk, me, recordPath, signIn } from "./helpers";

const SEPIA = { "X-Sepia": "1" };
const stamp = Date.now().toString(36);

async function shot(page: Page, name: string) {
  if (process.env.E2E_SHOTS) await page.screenshot({ path: `${process.env.E2E_SHOTS}/facts-${name}.png` });
}

const caller = (page: Page) => async (name: string, args: Record<string, unknown>) => (await page.request.post(`/tools/${name}`, { headers: SEPIA, data: args })).json();

/** The choice a document gives rise to, once the worker has read it. */
async function waitingOn(page: Page, kind: string, document: string): Promise<string> {
  const call = caller(page);
  let key = "";
  await expect
    .poll(
      async () => {
        const queue = await call("decisions", { kind, limit: 200 });
        key = (queue.choices ?? []).find((c: { document?: { id: string } }) => c.document?.id === document)?.key ?? "";
        return key;
      },
      { timeout: 90_000, intervals: [2000] },
    )
    .not.toBe("");
  return key;
}

test("a contract that says other terms than billing is decided in Decisions, and hidden below it", async ({ page, browser, baseURL }) => {
  test.setTimeout(150_000);
  await signIn(page);
  const who = await me(page.request);
  test.skip(!who.catalog.types.some((t: { name: string; members: { name: string }[] }) => t.name === "Customer" && t.members.some((m) => m.name === "payment_terms_days")), "unseen's customers and their payment terms");
  const call = caller(page);
  const customers = await call("query", { type: "Customer", fields: ["payment_terms_days"], limit: 40 });
  const found = customers.records.find((r: { object: string; values?: Record<string, unknown>; payment_terms_days?: unknown }) => (r.values ?? r).payment_terms_days !== 21);
  const customer: string = found.object;
  const contract = `e2e-contract-${stamp}`;
  const kept = await call("ingest_document", {
    id: contract,
    source: "files",
    filename: `Framework contract ${stamp}.pdf`,
    mime_type: "application/pdf",
    level: "confidential",
    links: [{ object: customer }],
    chunks: [
      { chunk_index: 0, page: 1, text: "Framework contract\nDate: 12 January 2026" },
      { chunk_index: 1, page: 4, text: "§ 5 Payment\n(1) The supplier invoices each delivery on the day it leaves the works.\n(2) Invoices are payable within 21 days of the invoice date, without deduction.\n(3) Late payments bear interest at nine points above the base rate." },
    ],
  });
  expect(kept.error, JSON.stringify(kept)).toBeUndefined();
  const key = await waitingOn(page, "differs", contract);

  await page.goto(`/decisions?choice=${encodeURIComponent(key)}`);
  const view = page.locator("[data-fact]");
  await expect(view.getByRole("heading", { name: "Payment terms" })).toBeVisible();
  await expect(view.locator("[data-says]")).toContainText("21 days");
  await expect(view.locator("[data-says]")).toContainText("Page 4");
  await expect(view.locator("mark[data-quote]")).toHaveText("payable within 21 days");
  // Nothing in the model sets it, so it says where to.
  await expect(view.getByRole("button", { name: "Use 21 days" })).toHaveCount(0);
  await expect(view).toContainText("Change it in");
  await shot(page, "differs");

  // The record and the document say so too, and lead there.
  await page.goto(recordPath(customer));
  const says = page.locator('[data-value="payment_terms_days"] .says');
  await expect(says).toContainText("says 21 days");
  await shot(page, "record");
  await page.goto(recordPath(`Document/${contract}`));
  await expect(page.locator('[data-says-value="payment_terms_days"]')).toContainText("21 days");
  await shot(page, "document");
  await page.locator('[data-says-value="payment_terms_days"] .says').click();
  await expect(view.locator("[data-says]")).toContainText("21 days");

  // A clerk below the contract sees nothing of it, on the record or in the queue.
  await makeClerk(page.request);
  const context = await browser.newContext({ baseURL });
  const clerk = await context.newPage();
  await signIn(clerk, "e2e_clerk");
  expect((await me(clerk.request)).level).toBe(who.levels[1]);
  await clerk.goto(recordPath(customer));
  await expect(clerk.locator('[data-value="payment_terms_days"]')).toBeVisible();
  await expect(clerk.locator(".says")).toHaveCount(0);
  await shot(clerk, "record-below");
  const theirs = await caller(clerk)("decisions", { kind: "differs", limit: 200 });
  expect(JSON.stringify(theirs)).not.toContain(contract);
  await context.close();

  // Keeping the record's is a decision, and it doesn't come back.
  await page.keyboard.press("d");
  await expect(page.locator(`[data-choice="${key}"]`)).toHaveCount(0);
  await page.goto(recordPath(customer));
  await expect(page.locator('[data-value="payment_terms_days"]')).toBeVisible();
  await expect(says).toHaveCount(0);
});

test("a date a supplier's letter gives is added to its line, and a later letter's is used instead", async ({ page }) => {
  test.setTimeout(240_000);
  await signIn(page);
  const types: { name: string }[] = (await me(page.request)).catalog.types;
  test.skip(!types.some((t) => t.name === "OrderLine"), "AdventureWorks's order lines and their supplier dates");
  const call = caller(page);
  // The last of these, since the test of quoting takes the first.
  const lines = await call("query", { type: "OrderLine", filter: "is_open && supplier_date == null", limit: 20 });
  const line: string = lines.records[lines.records.length - 1].object;
  const letter = async (id: string, dated: string, date: string) => {
    const kept = await call("ingest_document", { id, source: "files", filename: `${id}.pdf`, mime_type: "application/pdf", links: [{ object: line }], chunks: [{ chunk_index: 0, page: 1, text: `Your order\nDate: ${dated}\nSupplier date: ${date}` }] });
    expect(kept.error, JSON.stringify(kept)).toBeUndefined();
  };
  const first = `letter-a-${stamp}`;
  await letter(first, "5 January 2026", "14 March 2031");
  await page.goto(`/decisions?choice=${encodeURIComponent(await waitingOn(page, "new_values", first))}`);
  const added = page.locator("[data-new-values]");
  await expect(added.locator('[data-new-value="supplier_date"]')).toContainText("14 Mar 2031");
  await shot(page, "new-values");
  await added.getByRole("button", { name: "Add 1 value" }).click();
  await expect(page.locator(`[data-new-values="${first}"]`)).toHaveCount(0);

  const second = `letter-b-${stamp}`;
  await letter(second, "9 January 2026", "21 March 2031");
  const differs = await waitingOn(page, "differs", second);
  await page.goto(`/decisions?choice=${encodeURIComponent(differs)}`);
  const view = page.locator("[data-fact]");
  await expect(view.locator("[data-holds]")).toContainText("14 Mar 2031");
  await shot(page, "use");
  await view.getByRole("button", { name: "Use 21 Mar 2031" }).click();
  await expect(page.locator(`[data-choice="${differs}"]`)).toHaveCount(0);
  await page.goto(recordPath(line));
  await expect(page.locator('[data-value="supplier_date"]')).toContainText("21 Mar 2031");
  await expect(page.locator('[data-value="supplier_date"] [data-source]')).toHaveText("Page 1");
  await shot(page, "used");
});

test("a customer is found by another name once someone says it's called that", async ({ page }) => {
  await signIn(page);
  test.skip(!(await me(page.request)).catalog.types.some((t: { name: string }) => t.name === "Customer"), "a sample with customers");
  const call = caller(page);
  const customer: string = (await call("query", { type: "Customer", limit: 3 })).records[2].object;
  const name = `Lindenwerk ${stamp}`;
  const found = async () => ((await call("search", { query: name, types: ["Customer"] })).results ?? []).map((r: { object: string }) => r.object);
  await page.goto(recordPath(customer));
  await page.locator('[data-value="name"]').click();
  await page.getByLabel("Also called").fill(name);
  await shot(page, "name");
  await page.getByRole("button", { name: "Add", exact: true }).click();
  await expect(page.locator("[data-other-names]")).toHaveText(`Also ${name}`);
  expect(await found()).toContain(customer);
  await page.keyboard.press("Escape");
  await shot(page, "named");
  await page.locator('[data-value="name"]').click();
  await page.getByRole("button", { name: `Remove ${name}` }).click();
  await expect(page.locator("[data-other-names]")).toHaveCount(0);
  expect(await found()).not.toContain(customer);
});
