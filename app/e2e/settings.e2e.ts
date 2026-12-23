// Settings: Me for everyone, admin tabs (Access, AI & Spend, Channels) restricted to managers.

import { expect, test } from "@playwright/test";
import { makeClerk, signIn } from "./helpers";

test("Settings tabs and channel tiles open for managers; clerks see only Me", async ({ page, browser, baseURL }) => {
  await signIn(page);
  await page.goto("/settings");
  await expect(page.getByRole("heading", { level: 1 })).toBeVisible();

  for (const tab of ["Access", "AI & Spend", "Channels"]) {
    await page.getByRole("navigation", { name: "Settings" }).getByRole("link", { name: tab }).click();
    await expect(page.getByRole("heading", { level: 1, name: tab })).toBeVisible();
  }

  // Channel tiles open their setup sheet.
  await page.locator(".bento-tile").first().click();
  await expect(page.locator("aside.sheet")).toBeVisible();
  await page.keyboard.press("Escape");

  // Clerk sees only Me (no admin sidebar).
  await makeClerk(page.request);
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
