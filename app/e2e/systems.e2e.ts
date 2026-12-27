// Build's Systems: the systems Sepia runs beside itself, as tiles with how each is and the one thing to do, for
// whoever may manage sources. The samples run no managed service, so every system there is Not installed. A clerk is
// shown none of it, and the server refuses them every read behind it.

import { expect, test } from "@playwright/test";
import { makeClerk, signIn } from "./helpers";

const shots = process.env.E2E_SHOTS;

test("Systems shows each system's state and one action, opens its sheet, and the old mail address leads to it", async ({ page }, info) => {
  await signIn(page);
  await page.goto("/build/apps?view=systems");
  const tabs = page.getByRole("navigation", { name: "Build" });
  await expect(tabs.locator('[data-tab="apps"]')).toHaveAttribute("aria-current", "page");
  const tiles = page.locator("[data-system]");
  await expect(page.locator('[data-system="mail"]')).toBeVisible();
  await expect(page.locator('[data-system="storage"]')).toBeVisible();
  await expect(page.locator('[data-system="backups"]')).toBeVisible();
  // Every tile has a state once it's read, and the ones still to come don't open. Asking each service whether it
  // answers takes a while where none runs, as on the samples.
  await expect(page.locator("[data-system] .sys-state:not([data-state])")).toHaveCount(0, { timeout: 60_000 });
  for (const id of ["compute", "ai"]) {
    const later = page.locator(`[data-system="${id}"]`);
    await expect(later).toHaveAttribute("data-state", "soon");
    await expect(later.locator("button")).toHaveCount(0);
  }
  expect(await tiles.count()).toBeGreaterThanOrEqual(5);
  // Nothing runs beside the samples, so mail and storage are to install.
  await expect(page.locator('[data-system="mail"]')).toHaveAttribute("data-state", "none");
  await expect(page.locator('[data-system="mail"] .sys-action')).toHaveText("Install");
  if (shots) await page.screenshot({ path: `${shots}/systems-${info.project.name}.png`, fullPage: true });

  // Storage opens its sheet beside the page, which drags wider and goes full screen, and Escape closes it.
  await page.locator('[data-system="storage"]').click();
  await expect(page).toHaveURL(/\/build\/systems\/storage$/);
  const sheet = page.locator("[data-x-sheet]");
  await expect(sheet).toBeVisible();
  await expect(sheet.locator(".dock-grip")).toBeVisible();
  await expect(sheet.locator("[data-storage-on]")).toBeVisible({ timeout: 60_000 });
  await sheet.getByRole("button", { name: "Full screen" }).click();
  await expect(sheet).toHaveClass(/\bfull\b/);
  await page.keyboard.press("Escape");
  await expect(page).toHaveURL(/\/build\/apps\?view=systems$/);
  await expect(sheet).toHaveCount(0);

  // Backups shows its health in a sheet.
  await page.locator('[data-system="backups"]').click();
  await expect(page.locator("[data-x-sheet] [data-backups-health]")).toBeVisible();
  if (shots) await page.screenshot({ path: `${shots}/systems-backups-${info.project.name}.png`, fullPage: true });

  // Mail & Calendar is a page of its own, under Apps, and the address it had under Sources leads there.
  await page.goto("/build/sources/mail");
  await expect(page).toHaveURL(/\/build\/systems\/mail$/);
  await expect(page.locator('section[aria-label="Sepia hosts your mail"]')).toBeVisible();
  await expect(tabs.locator('[data-tab="apps"]')).toHaveAttribute("aria-current", "page");
  // Connect's old tile for storage on this server leads to its sheet here.
  await page.goto("/build/connect/storage_here");
  await expect(page).toHaveURL(/\/build\/systems\/storage$/);
});

test("a clerk is shown no system, and the server refuses them every read behind Systems", async ({ page, browser, baseURL }, info) => {
  await signIn(page);
  await makeClerk(page.request);
  const clerk = await browser.newContext({ baseURL });
  const theirs = await clerk.newPage();
  await signIn(theirs, "e2e_clerk");
  await theirs.goto("/build/apps?view=systems");
  await expect(theirs.locator("[data-restricted]")).toBeVisible();
  await expect(theirs.locator("[data-system]")).toHaveCount(0);
  for (const path of ["/api/manager/managed", "/api/manager/mail", "/api/manager/backups"]) {
    const said = await (await theirs.request.get(path, { headers: { "X-Sepia": "1" } })).json();
    expect(said.error, `${path}: ${JSON.stringify(said)}`).toBeTruthy();
    expect(said.services ?? said.mailboxes ?? said.backups).toBeUndefined();
  }
  await theirs.goto("/build/systems/storage");
  await expect(theirs.locator("[data-x-sheet]")).toHaveCount(0);
  if (shots) await theirs.screenshot({ path: `${shots}/systems-clerk-${info.project.name}.png`, fullPage: true });
  await clerk.close();
});
