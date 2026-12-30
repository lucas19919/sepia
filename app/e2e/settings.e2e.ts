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

  // A person is a row that opens their own page, where Edit changes what's set.
  await makeClerk(page.request);
  await page.goto("/settings?tab=access");
  const row = page.locator('[data-account="e2e_clerk"]');
  await row.click();
  await expect(page).toHaveURL(/sheet=person%3Ae2e_clerk/);
  const title = page.getByRole("heading", { level: 1 });
  const form = page.locator("[data-editing]");
  for (const name of ["Kim Clerk", ""]) {
    await page.getByRole("button", { name: "Edit", exact: true }).click();
    await form.getByLabel("Name").fill(name);
    await form.getByRole("button", { name: "Save" }).click();
    await expect(form).toHaveCount(0);
    await expect(title).toHaveText(name || "e2e_clerk");
  }

  // A line of the firm's profile is changed where it stands, and saved with Enter.
  await page.goto("/settings?tab=firm");
  const bank = page.locator('[data-setting="bank_name"]');
  for (const [name, said] of [["Example Bank", "Example Bank"], ["", "Add"]]) {
    await bank.click();
    await bank.getByRole("textbox").fill(name);
    await bank.getByRole("textbox").press("Enter");
    await expect(bank.getByRole("textbox")).toHaveCount(0);
    await expect(bank).toContainText(said);
  }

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

test("an agent is one sentence, and every line of what it'll be can be changed", async ({ page }) => {
  await signIn(page);
  await page.goto("/build/agents/new");
  const sheet = page.locator("aside.side-sheet");
  await expect(sheet.getByRole("button", { name: "Next" })).toBeDisabled();
  await sheet.getByLabel("What should it do?").fill("Look for records nobody has touched in a month.");
  await sheet.getByRole("button", { name: "Next" }).click();
  const line = (name: string) => sheet.locator(".agent-line", { hasText: name });
  await expect(line("When")).toContainText("Every day");
  await expect(line("Does")).toContainText("Look for records nobody has touched");
  await expect(line("Does")).toContainText("Asks you first");
  await line("When").click();
  await sheet.getByRole("radio", { name: "Record change" }).click();
  await expect(line("When")).toContainText("change");
  await page.keyboard.press("Escape");
  await expect(sheet).toHaveCount(0);
  await expect(page).toHaveURL(/\/build\/agents$/);
});
