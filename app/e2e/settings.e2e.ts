// Settings: your own pages for everyone, and the firm's and who gets in only for managers.

import { expect, test } from "@playwright/test";
import { makeClerk, signIn } from "./helpers";

test("Settings' pages, search and forms work for managers; clerks see only their own", async ({ page, browser, baseURL }) => {
  await signIn(page);
  await page.goto("/settings");
  await expect(page.getByRole("heading", { level: 1, name: "Company details" })).toBeVisible();
  const nav = page.getByRole("navigation", { name: "Settings" });
  await expect(nav.getByRole("link").first()).toHaveText("Profile");
  for (const tab of ["Profile", "People", "Sign-in", "Audit log", "AI costs", "Chat and email"]) {
    await nav.getByRole("link", { name: tab }).click();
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

  // Search finds a setting by another word for it, and opens its field. Enter saves what's typed, and Escape puts it back.
  await nav.getByPlaceholder("Find a setting").fill("iban");
  await nav.getByRole("link", { name: "Bank" }).click();
  await expect(page.locator('[data-setting="iban"] input')).toBeFocused();
  const bank = page.locator('[data-setting="bank_name"]').getByRole("textbox");
  for (const name of ["Example Bank", ""]) {
    await bank.fill(name);
    const saved = page.waitForResponse((r) => r.url().endsWith("/api/settings") && r.request().method() === "POST");
    await bank.press("Enter");
    await saved;
    await expect(bank).toHaveValue(name);
  }
  await bank.fill("Not this one");
  await bank.press("Escape");
  await expect(bank).toHaveValue("");

  // A clerk has only their own pages.
  const ctx = await browser.newContext({ baseURL });
  const clerk = await ctx.newPage();
  try {
    await signIn(clerk, "e2e_clerk");
    await clerk.goto("/settings");
    await expect(clerk.getByRole("heading", { level: 1, name: "Profile" })).toBeVisible();
    await expect(clerk.getByRole("navigation", { name: "Settings" }).getByRole("link")).toHaveText(["Profile", "Notifications"]);
  } finally {
    await ctx.close();
  }
});

test("someone is added by name and role with a link, and a signal is handed to someone in its line", async ({ page, browser, baseURL }) => {
  await signIn(page);
  // Someone new is a name and a role. They choose their own password, on a link that works once.
  await page.request.post("/api/settings", { headers: { "X-Sepia": "1" }, data: { do: "add_role", id: "e2e_role", name: "E2E role", spaces: ["explore"] } });
  await page.goto("/settings?tab=access&sheet=person");
  const who = `Mara Muster ${Date.now().toString(36)}`;
  await page.getByLabel("Name").fill(who);
  await page.getByRole("combobox", { name: "Role" }).click();
  await page.getByRole("option", { name: "E2E role" }).click();
  await page.getByRole("button", { name: "Add person" }).last().click();
  const link = await page.locator("[data-invite] .token-code").innerText();
  expect(link).toMatch(/\/invite\/[0-9a-f]{64}$/);
  const guest = await browser.newContext({ baseURL });
  try {
    const invited = await guest.newPage();
    await invited.goto(new URL(link).pathname);
    await expect(invited.getByLabel("What's your name?")).toHaveValue(who);
  } finally {
    await guest.close();
  }

  // A signal is handed to someone in its own line.
  await makeClerk(page.request);
  await page.goto("/settings?tab=routing");
  const pick = page.locator("[data-setting]").first().getByRole("combobox").first();
  const before = await pick.innerText();
  await pick.click();
  await page.getByRole("option", { name: /e2e_clerk/ }).click();
  await expect(pick).toContainText("e2e_clerk");
  await pick.click();
  await page.getByRole("option").first().click();
  await expect(pick).toHaveText(before);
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
