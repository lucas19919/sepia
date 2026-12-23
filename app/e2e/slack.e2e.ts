// Slack in Settings: a manager sets it up from its tile's sheet, whose steps open one at a time, with its tokens
// pasted once and never shown again; an on setup opens to what it's set to, with Turn off; and someone cleared for less
// sees only what Slack may show them, in Me, never the setup. Nothing here talks to Slack: the sheet's checks are
// answered by the test, Slack's own site is blocked, and the engine's tests post to a fake of Slack's API.

import { expect, test, type Page } from "@playwright/test";
import { makeClerk, signIn } from "./helpers";

const SEPIA = { "X-Sepia": "1" };
const shots = process.env.E2E_SHOTS;
const PASTED = { bot_token: "xoxb-e2e-not-a-real-token", app_token: "xapp-e2e-not-a-real-token" };

const sheet = (page: Page) => page.locator('aside[data-setup-sheet="slack"]');

test("a manager sets Slack up from its sheet, one step at a time, and the tokens are sent once and never shown", async ({ page, context }, info) => {
  await signIn(page);
  const read = await (await page.request.get("/api/setups")).json();
  test.skip(read.chats.find((c: { id: string }) => c.id === "slack")?.on, "Slack is already set up on this sample, and this test doesn't change a real setup");
  // Slack's own site never opens: the link that creates the app is followed into nothing.
  await context.route(/^https:\/\/([a-z]+\.)?slack\.com\//, (route) => route.abort());
  const sent: Record<string, any>[] = [];
  await page.route("**/api/setups", async (route) => {
    if (route.request().method() !== "POST") return route.fallback();
    const body = route.request().postDataJSON();
    sent.push(body);
    if (body.do === "check") return route.fulfill({ json: { line: "Acme Finance, as @sepia", team: "T1", places: [{ id: "C1", name: "#receivables" }, { id: "C2", name: "#buyers" }], people: { found: 2, of: 3, line: "2 of 3 found by email" } } });
    if (body.do === "turn_on") return route.fulfill({ json: { on: "slack", line: "Acme Finance, as @sepia" } });
    return route.fallback();
  });

  await page.goto("/settings?tab=channels");
  const tile = page.locator('[data-setup="slack"]');
  await expect(tile).toContainText("Not set up");
  await tile.click();
  await expect(page).toHaveURL(/\?tab=channels&setup=slack$/);
  const s = sheet(page);
  await expect(s.getByRole("heading", { name: "Set up Slack" })).toBeVisible();
  // Only the first step is open; the next shows its title; nothing to choose yet, and the foot waits.
  await expect(s.locator('.stp[data-state="now"]')).toHaveAttribute("data-step", "open");
  await expect(s.locator('.stp[data-state="later"]')).toContainText("Paste from Slack");
  await expect(s.locator(".setup-after")).toHaveCount(0);
  await expect(s.getByRole("button", { name: "Turn on Slack" })).toBeDisabled();
  // Ask opens Slack's own questions, and a box to ask the copilot.
  await s.getByRole("button", { name: "Ask", exact: true }).click();
  await expect(s.locator(".setup-ask")).toContainText("Where's the bot token?");
  await expect(s.getByRole("textbox", { name: "Ask about Slack" })).toBeVisible();
  await s.getByRole("button", { name: "Ask", exact: true }).click();
  if (shots) await page.screenshot({ path: `${shots}/setup-slack-first-manager-${info.project.name}.png` });

  // Creating the app is a link, with Sepia's manifest for Socket Mode in it; once followed, the step is a line.
  const create = s.getByRole("link", { name: "Create it in Slack" });
  expect(decodeURIComponent((await create.getAttribute("href")) ?? "")).toContain('"socket_mode_enabled":true');
  const popup = page.waitForEvent("popup");
  await create.click();
  await (await popup).close();
  await expect(s.locator('.stp[data-step="open"]')).toContainText("Created in Slack");

  // The tokens are typed hidden, sent to Sepia to check, and what Sepia found shows as the step's result.
  const bot = s.getByLabel("Bot token");
  await expect(bot).toHaveAttribute("type", "password");
  await bot.fill(PASTED.bot_token);
  await s.getByLabel("App token").fill(PASTED.app_token);
  await s.getByRole("button", { name: "Check" }).click();
  await expect(s.locator('.stp[data-step="paste"]')).toContainText("Acme Finance, as @sepia");
  await expect(s).not.toContainText(PASTED.bot_token);
  expect(sent[0]).toMatchObject({ setup: "slack", do: "check", fields: PASTED });

  // With nothing waiting, the choices show under a rule: what it may show, where it posts, and who was found.
  const after = s.locator(".setup-after");
  await expect(after).toContainText("Slack may show");
  await expect(after).toContainText("2 of 3 found by email");
  await after.getByRole("checkbox", { name: "#receivables" }).click();
  if (shots) await page.screenshot({ path: `${shots}/setup-slack-choices-manager-${info.project.name}.png` });
  await s.getByRole("button", { name: "Turn on Slack" }).click();
  await expect(s.getByRole("heading", { name: "Slack is on" })).toBeVisible();
  const on = sent.find((b) => b.do === "turn_on")!;
  expect(on.fields).toEqual(PASTED);
  expect(on.choices.places).toEqual(["C1"]);
  expect(on.origin).toBe(new URL(page.url()).origin);
  await s.getByRole("button", { name: "Done" }).click();
  await expect(s).toHaveCount(0);
});

