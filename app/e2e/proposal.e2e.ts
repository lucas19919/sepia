// The proposal: what one person asks for and what's asked next are one change, drawn as the model it will be, with what
// changes in colour. A type opens beside it to be approved, and one button approves the rest and publishes. A stand-in
// model drafts it from a script, and the change is read, tried and published by Sepia itself, on the sample's own ERP.

import { expect, test, type APIRequestContext, type Page } from "@playwright/test";
import { catalog, me, signIn } from "./helpers";

const SEPIA = { "X-Sepia": "1" };
const shots = process.env.E2E_SHOTS;

const call = (name: string, args: Record<string, unknown>) => ({ name, args });
const edit = (file: string, before: string, text: string) => call("replace_in_draft", { file, find: before, replace: `${text}${before}` });
const drafts = (edits: unknown[], summary: string, guesses: string[] = []) => [{ calls: edits }, { calls: [call("try_draft", {})] }, { calls: [call("finish", { summary, guesses })] }];

const SHIPMENT = `  Shipment:
    meaning: "What left our warehouse for an order, and who carried it."
    title: tracking_number
    properties:
      tracking_number: { type: string, required: true, meaning: "The carrier's number for it." }
      shipped_on: { type: date, meaning: "The day it left." }
      carrier: { type: string, meaning: "Who carried it." }
    links:
      order: { to: Order, cardinality: one, inverse: shipments, inverse_cardinality: many, meaning: "The order it's for." }
    security:
      read: { level: internal }

`;
const VAT = `      vat_id: { type: string, meaning: "Its VAT number." }
`;
const LINES = `  Product:
    meaning: "Something we sell."
    title: name
    properties:
      name: { type: string, required: true, meaning: "What it's called." }
      product_number: { type: string, required: true, meaning: "The order system's number for it." }
      list_price: { type: money, meaning: "What one costs before any discount." }
      own_make: { type: boolean, meaning: "Whether we make it ourselves." }
    security:
      read: { level: internal }

  OrderLine:
    meaning: "One product on an order, how many of it and at what price."
    title: line
    properties:
      line: { type: string, required: true, meaning: "Its order and its place on it." }
      quantity: { type: integer, meaning: "How many were ordered." }
      unit_price: { type: money, meaning: "What one costs on this order." }
    links:
      order: { to: Order, cardinality: one, inverse: lines, inverse_cardinality: many, meaning: "The order it's on." }
      product: { to: Product, cardinality: one, inverse: lines, inverse_cardinality: many, meaning: "What was ordered." }
    functions:
      line_value:
        returns: money
        expression: "unit_price * quantity"
        meaning: "What the line comes to."
    rules:
      large_quantity:
        kind: flag
        when: "quantity > 35"
        severity: low
        meaning: "More than we usually keep of one product."
    security:
      read: { level: internal }

`;
const BINDS_SHIPMENT = `  - object_type: Shipment
    from: erp.public.lief_k
    source_key: liefnr
    columns:
      tracking_number: trk
      shipped_on: vers_dat
      carrier: crr
    links:
      order: { column: belnr }

`;
const BINDS_LINES = `  - object_type: Product
    from: erp.public.art_st
    source_key: artnr
    columns:
      name: bez
      product_number: artnr
      list_price: { sql: "vk_ct / 100.0", currency: EUR }
      own_make: { sql: "ekz = 'J'" }

  - object_type: OrderLine
    from: erp.public.auf_p
    source_key: [belnr, pos]
    columns:
      line: { sql: "CAST(belnr AS VARCHAR) || ' / ' || CAST(pos AS VARCHAR)" }
      quantity: mng
      unit_price: { sql: "pr_ct / 100.0", currency: EUR }
    links:
      order: { column: belnr }
      product: { column: artnr }

`;

/** The change as Sepia reads it, once `ready` says so. */
async function changeWhen(request: APIRequestContext, name: string, ready: (c: any) => boolean) {
  let change: any;
  await expect
    .poll(async () => {
      change = await (await request.post("/tools/change", { headers: SEPIA, data: { name } })).json();
      if (change.failed) throw new Error(JSON.stringify(change.failed));
      return ready(change);
    }, { timeout: 240_000, intervals: [1_000] })
    .toBe(true);
  return change;
}

async function ask(page: Page, words: string) {
  await page.goto("/build/changes");
  await page.getByRole("button", { name: "Prompt a change" }).click();
  await page.getByRole("dialog").getByRole("textbox", { name: "The change, in words" }).fill(words);
  await page.getByRole("dialog").getByRole("button", { name: "Draft it" }).click();
  await page.waitForURL(/\/build\/changes\/[a-z0-9_]+$/, { timeout: 240_000 });
  return decodeURIComponent(new URL(page.url()).pathname.split("/").pop()!);
}

test("what's asked for next joins the open proposal, which is drawn, approved and published from its page", async ({ page, baseURL }) => {
  test.setTimeout(600_000);
  await signIn(page);
  const settings = (body: Record<string, unknown>) => page.request.post("/api/settings", { headers: SEPIA, data: body }).then((r) => r.json());
  // The sample's stand-in model listens nine ports above the sample, as `samples.sh` starts it.
  const model = `http://127.0.0.1:${Number(new URL(baseURL!).port) + 9}`;
  const script = async (steps: unknown[]) => expect((await page.request.post(`${model}/_script`, { data: steps })).ok()).toBe(true);
  // The sample's model was written by someone who saw values, so only a model cleared for everything may carry on with it.
  const { levels, compartments } = await me(page.request);
  await settings({ do: "add_endpoint", id: "e2e_drafts", url: `${model}/v1`, model: "fake-model", runs: "inside", highest_level: levels.at(-1), compartments });
  const set = await settings({ do: "assign", id: "e2e_drafts", job: "modelling" });
  expect(set.endpoint, JSON.stringify(set)).toBe("e2e_drafts");
  try {
    // The first ask starts a proposal.
    await script(drafts([edit("ontology", "  Order:\n", SHIPMENT), edit("ontology", "      payment_terms_days:\n", VAT), edit("bindings", "  # Soft-deleted orders are kept", BINDS_SHIPMENT), edit("bindings", "      payment_terms_days: zk\n", "      vat_id: ust_id\n")], "Shipments are in, and a customer has its VAT number.", ["The tracking number is unique across carriers."]));
    const name = await ask(page, "What was shipped for each order, and each customer's VAT number.");
    await changeWhen(page.request, name, (c) => c.state === "drafted" && !c.working);

    // The second goes into the same one, and is drafted on top of it.
    await script(drafts([edit("ontology", "  Shipment:\n", LINES), edit("bindings", "  - object_type: Shipment\n", BINDS_LINES)], "Each order has its lines."));
    expect(await ask(page, "What each order is made of.")).toBe(name);
    const change = await changeWhen(page.request, name, (c) => c.state === "drafted" && !c.working && c.joined.every((j: { open: boolean }) => !j.open));
    expect(change.described).toBe("What was shipped for each order, and each customer's VAT number.\nWhat each order is made of.");
    await page.goto("/build/changes");
    await expect(page.locator("[data-change]")).toHaveCount(1);

    // What it changes is a table of each thing before and after, and each tab beside it has the rest: what to check and the whole model.
    await page.goto(`/build/changes/${name}`);
    const tab = (named: RegExp) => page.getByRole("tab", { name: named });
    await expect(page.locator("[data-part]")).toHaveCount(4);
    await expect(page.getByRole("row", { name: /^Order lines, Who can read$/ })).toBeVisible();
    await expect(page.getByRole("region", { name: "History" })).toContainText("You asked for more in it.");
    if (shots) await page.screenshot({ path: `${shots}/proposal-changes.png` });
    await tab(/^To check/).click();
    await expect(page.getByText("The tracking number is unique across carriers.")).toBeVisible();
    if (shots) await page.screenshot({ path: `${shots}/proposal-check.png` });

    // The whole model is drawn: what's new in colour, what grows with how, and the rest in grey.
    await tab(/^Map/).click();
    const map = page.getByRole("group", { name: "The model with this change" });
    await expect(map.getByRole("button", { name: /^Order lines, New · [\d,]+$/ })).toBeVisible();
    await expect(map.getByRole("button", { name: "Customers, +1 property" })).toBeVisible();
    await expect(map.locator(".quiet-node")).toHaveCount((await catalog(page)).length - 1);
    if (shots) await page.screenshot({ path: `${shots}/proposal-model.png` });

    // A type opens beside it, with what it holds, and is approved there.
    await map.getByRole("button", { name: /^Order lines,/ }).click();
    const sheet = page.getByRole("complementary", { name: "Order lines" });
    await expect(sheet.getByRole("region", { name: "Properties" }).getByRole("listitem")).toHaveCount(4);
    await expect(sheet.getByRole("region", { name: "Links" })).toContainText("Orders");
    await expect(sheet.getByRole("region", { name: "Rules" })).toContainText("Large quantity");
    if (shots) await page.screenshot({ path: `${shots}/proposal-type.png` });
    await sheet.getByRole("button", { name: "Approve" }).click();
    await expect(sheet.getByText("Approved by you")).toBeVisible();
    // Back closes it, as on every screen.
    await page.goBack();
    await expect(sheet).toHaveCount(0);

    // One not touched says so.
    await map.getByRole("button", { name: /^Invoices/ }).click();
    await expect(page.getByRole("complementary", { name: "Invoices" })).toContainText("Stays as it is");
    await page.keyboard.press("Escape");

    // On a phone the same page fits, and the sheet leaves the bar in view.
    if (shots) {
      await page.setViewportSize({ width: 390, height: 844 });
      await page.goto(`/build/changes/${name}`);
      await expect(page.locator("[data-part]").first()).toBeVisible();
      await page.screenshot({ path: `${shots}/proposal-phone.png` });
      await page.goto(`/build/changes/${name}?type=OrderLine`);
      await expect(page.getByRole("complementary", { name: "Order lines" })).toBeVisible();
      await page.screenshot({ path: `${shots}/proposal-phone-type.png` });
      await page.setViewportSize({ width: 1280, height: 720 });
    }

    // One button approves what's left and publishes it.
    await page.goto(`/build/changes/${name}`);
    await page.getByRole("button", { name: "Approve and publish" }).click();
    await expect(page.getByRole("status").filter({ hasText: "Published." })).toBeVisible({ timeout: 60_000 });
    await expect.poll(async () => (await catalog(page)).map((ty) => ty.name), { timeout: 60_000 }).toEqual(expect.arrayContaining(["Shipment", "Product", "OrderLine"]));
    if (shots) await page.screenshot({ path: `${shots}/proposal-published.png` });

    // It goes back to how it was, so the sample's other tests find it as it is.
    await page.getByRole("button", { name: /^Roll back to v\d+$/ }).click();
    await page.getByRole("dialog").getByRole("button", { name: "Roll back" }).click();
    // Its sync follows the one publishing started, so this can take two.
    await expect.poll(async () => (await catalog(page)).some((ty) => ty.name === "OrderLine"), { timeout: 180_000 }).toBe(false);
  } finally {
    await settings({ do: "unassign", job: "modelling" });
    await page.request.post("/api/setups", { headers: SEPIA, data: { do: "disconnect", name: "e2e_drafts" } });
    await script([]);
  }
});
