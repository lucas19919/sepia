// Erasing a customer their order system still holds: the preview says what goes from Sepia, what else names them, and
// that their values are erased in that system first. Whoever asks can't approve it.
// With E2E_SHOTS set to a folder, it keeps a screenshot of each view there, for the PR.

import { expect, test, type Page } from "@playwright/test";
import { recordPath, signIn } from "./helpers";

const SEPIA = { "X-Sepia": "1" };

async function shot(page: Page, name: string) {
  if (process.env.E2E_SHOTS) await page.screenshot({ path: `${process.env.E2E_SHOTS}/erasure-${name}.png` });
}

test("an erasure says what goes from Sepia, and what to erase in the systems that hold the customer", async ({ page }) => {
  await signIn(page);
  const call = async (name: string, args: Record<string, unknown>) => (await page.request.post(`/tools/${name}`, { headers: SEPIA, data: args })).json();
  const customer: string = (await call("query", { type: "Customer", limit: 9 })).records[7].object;
  expect((await call("comment", { object: customer, text: "They moved to a new address." })).error).toBeUndefined();
  await page.goto(recordPath(customer));
  await page.getByRole("button", { name: "More", exact: true }).click();
  await page.getByRole("menuitem", { name: "Erase personal data" }).click();
  const sheet = page.locator(`[data-erase-sheet="${customer}"]`);
  await expect(sheet.locator('[data-group="delete"]')).toContainText("1 note");
  await expect(sheet.locator('[data-group="elsewhere"]')).toBeVisible();
  await shot(page, "preview");
  await sheet.locator("[data-ask-erasure]").click();
  await expect(sheet).toHaveCount(0);
  // Whoever asked sees it on the record, but it's another manager's to decide, so there's no way to Decisions for them.
  await expect(page.locator("[data-erasure-asked]")).toContainText("waiting for another manager");
  await expect(page.locator("[data-erasure-asked]").getByRole("link")).toHaveCount(0);
  const decision = page.locator("[data-erasure-decision]");
  await expect(decision.locator('[data-group="delete"]')).toContainText("1 note");
  await expect(decision.locator("[data-approve-erasure]")).toBeDisabled();
  await decision.scrollIntoViewIfNeeded();
  await shot(page, "asked");
});
