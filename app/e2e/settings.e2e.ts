// Settings: Me for everyone, admin tabs (Access, Spend, Channels) restricted to managers.

import { expect, test } from "@playwright/test";
import { makeClerk, signIn } from "./helpers";

test("Settings tabs and channel tiles open for managers; clerks see only Me", async ({ page, browser, baseURL }) => {
  await signIn(page);
  await page.goto("/settings");
  await expect(page.getByRole("heading", { level: 1, name: "Firm" })).toBeVisible();

  for (const tab of ["Access", "Spend", "Channels"]) {
    await page.getByRole("navigation", { name: "Settings" }).getByRole("link", { name: tab }).click();
    await expect(page.getByRole("heading", { level: 1, name: tab })).toBeVisible();
  }

  // Channel tiles open their setup sheet.
  await page.locator(".bento-tile").first().click();
  await expect(page.locator("aside.sheet")).toBeVisible();
  await page.keyboard.press("Escape");

  // A person is a row, and everything about them unfolds under it, which the address keeps.
  await makeClerk(page.request);
  await page.goto("/settings?tab=access");
  await page.locator('[data-account="e2e_clerk"]').click();
  await expect(page).toHaveURL(/sheet=person%3Ae2e_clerk/);
  const form = page.locator("[data-unfolded]");
  await form.getByLabel("Name").fill("Kim Clerk");
  await form.getByRole("button", { name: "Save" }).click();
  await expect(form).toHaveCount(0);
  await expect(page.locator('[data-account="e2e_clerk"]')).toContainText("Kim Clerk");
  await page.locator('[data-account="e2e_clerk"]').click();
  await form.getByLabel("Name").fill("");
  await form.getByRole("button", { name: "Save" }).click();
  await expect(page.locator('[data-account="e2e_clerk"]')).toContainText("e2e_clerk");

  // A part of the firm's profile saves on its own, and its row says what's in it.
  await page.goto("/settings?tab=firm");
  await page.locator('[data-setting="bank"]').click();
  await form.getByLabel("Bank").fill("Example Bank");
  await form.getByRole("button", { name: "Save" }).click();
  await expect(page.locator('[data-setting="bank"]')).toContainText("Example Bank");
  await page.locator('[data-setting="bank"]').click();
  await form.getByLabel("Bank").fill("");
  await form.getByRole("button", { name: "Save" }).click();
  await expect(page.locator('[data-setting="bank"]')).toContainText("Not filled in");

  // Clerk sees only Me (no admin sidebar).
  const ctx = await browser.newContext({ baseURL });
  const clerk = await ctx.newPage();
  try {
    await signIn(clerk, "e2e_clerk");
    await clerk.goto("/settings");
    await expect(clerk.getByRole("heading", { level: 1, name: "Settings" })).toBeVisible();
    await expect(clerk.getByRole("navigation", { name: "Settings" })).toHaveCount(0);
  } finally {
    await ctx.close();
  }
});

test("making an agent goes a step at a time, each done one saying what was chosen", async ({ page }) => {
  await signIn(page);
  await page.goto("/build/agents/new");
  const sheet = page.locator("aside.setup-sheet");
  const step = (n: number) => sheet.locator(`[data-step="${n}"]`);
  await expect(step(1)).toHaveAttribute("data-state", "now");
  await expect(step(2)).toHaveAttribute("data-state", "later");
  await step(1).getByRole("radio", { name: "Goal scan" }).click();
  await step(1).getByRole("button", { name: "Next" }).click();
  await expect(step(1)).toContainText("Goal scan · Every day");
  await expect(step(2).getByRole("button", { name: "Next" })).toBeDisabled();
  await step(2).getByLabel("Instructions").fill("Look for records nobody has touched in a month.");
  await step(2).getByRole("button", { name: "Next" }).click();
  await expect(step(2)).toContainText("Look for records");
  await expect(sheet.getByRole("button", { name: "Create agent" })).toBeDisabled();
  await step(1).getByRole("button", { name: "Change" }).click();
  await expect(step(1)).toHaveAttribute("data-state", "now");
  await page.keyboard.press("Escape");
  await expect(sheet).toHaveCount(0);
  await expect(page).toHaveURL(/\/build\/agents$/);
});
