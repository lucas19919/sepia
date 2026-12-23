// Core shell, spaces, Home briefing, Ctrl+K search, Copilot panel, and German switch, at manager and clerk clearances.

import { expect, test, type Page } from "@playwright/test";
import { makeClerk, signIn } from "./helpers";

async function nothingRaw(page: Page) {
  const text = await page.locator("main").innerText();
  expect(text).not.toContain('"withheld"');
  expect(text).not.toContain("untrusted_text");
  expect(text).not.toContain("[object Object]");
}

test("Home briefing, rail spaces by role, Ctrl+K search, and Copilot panel", async ({ page, browser, baseURL }) => {
  await signIn(page);
  await page.goto("/");
  await expect(page.getByRole("region", { name: "Needs you" })).toBeVisible();
  await expect(page.getByRole("region", { name: "What changed" })).toBeVisible();
  await expect(page.getByRole("region", { name: "Records", exact: true })).toBeVisible();
  await nothingRaw(page);

  // Manager sees all four spaces in the rail.
  const rail = page.getByRole("navigation", { name: "Spaces" });
  for (const name of ["Home", "Decisions", "Explore", "Build"]) {
    await expect(rail.getByRole("link", { name: new RegExp(`^${name}`) })).toBeVisible();
  }

  // Ctrl+K search opens and closes cleanly.
  await page.keyboard.press("Control+k");
  await expect(page.getByRole("dialog")).toBeVisible();
  await page.keyboard.press("Escape");

  // Ctrl+J opens the Copilot panel beside the page.
  await page.keyboard.press("Control+j");
  await expect(page.locator(".copilot-panel")).toBeVisible();
  await page.keyboard.press("Escape");

  // Clerk sees only their role's spaces (no Build).
  await makeClerk(page.request);
  const ctx = await browser.newContext({ baseURL });
  const clerk = await ctx.newPage();
  try {
    await signIn(clerk, "e2e_clerk");
    await clerk.goto("/");
    const clerkRail = clerk.getByRole("navigation", { name: "Spaces" });
    await expect(clerkRail.getByRole("link", { name: /^Home/ })).toBeVisible();
    await expect(clerkRail.getByRole("link", { name: /^Explore/ })).toBeVisible();
    await expect(clerkRail.getByRole("link", { name: /^Build/ })).toHaveCount(0);
    await clerk.goto("/build/model");
    await expect(clerk.locator("[data-restricted]")).toBeVisible();
  } finally {
    await ctx.close();
  }
});

test("Home's tiles resize, move and come off, and stay as they were left", async ({ page }) => {
  await signIn(page);
  await page.goto("/");
  const tiles = page.locator(".hb-tile[data-tile]");
  await expect(tiles.first()).toHaveAttribute("data-tile", "needs");
  const change = async (tile: string, what: string) => {
    const saved = page.waitForResponse((r) => r.url().endsWith("/tools/home_layout") && r.request().postData()?.includes("tiles") === true);
    await page.locator(`[data-tile="${tile}"]`).hover();
    await page.locator(`[data-tile="${tile}"] .hb-menu`).click();
    await page.getByRole("menuitem", { name: what, exact: true }).click();
    expect((await (await saved).json()).error).toBeUndefined();
  };
  await change("needs", "Move later");
  await change("changed", "Small");
  await change("records", "Take off Home");
  await page.reload();
  await expect(tiles.first()).toHaveAttribute("data-tile", "needs");
  await expect(page.locator('[data-tile="changed"]')).toHaveAttribute("data-size", "s");
  await expect(page.locator('[data-tile="records"]')).toHaveCount(0);
  // Dragged by its head past another, it takes that one's place.
  await page.locator('[data-tile="changed"] h2').dragTo(page.locator('[data-tile="needs"] .hb-body'));
  await expect(tiles.first()).toHaveAttribute("data-tile", "changed");
  await page.getByRole("button", { name: "Tiles" }).click();
  await page.getByRole("menuitem", { name: "Reset layout" }).click();
  await expect(tiles.nth(1)).toHaveAttribute("data-tile", "records");
});

test("German language switch translates the frame and restores cleanly", async ({ page, browser, baseURL }, info) => {
  test.skip(info.project.name !== "unseen", "language check runs once on unseen");
  await signIn(page);
  // Dedicated account so parallel workers never see German mid-test.
  const levels: string[] = (await (await page.request.get("/api/me")).json()).levels;
  await page.request.post("/api/settings", {
    headers: { "X-Sepia": "1" },
    data: { do: "add_person", id: "e2e_de", level: levels[Math.min(1, levels.length - 1)], compartments: [], password: process.env.E2E_PASSWORD ?? "" },
  });
  const ctx = await browser.newContext({ baseURL });
  const user = await ctx.newPage();
  try {
    await signIn(user, "e2e_de");
    await user.goto("/settings");
    const lang = user.getByRole("radiogroup", { name: /Language|Sprache/i });
    await expect(lang).toBeVisible();
    await lang.getByRole("radio", { name: "Deutsch" }).click();
    await expect(user.getByRole("navigation", { name: "Bereiche" })).toBeVisible();
    await lang.getByRole("radio", { name: "English" }).click();
    await expect(user.getByRole("navigation", { name: "Spaces" })).toBeVisible();
  } finally {
    await ctx.close();
  }
});

test("Setup never slides sideways, at any width", async ({ browser, baseURL }, info) => {
  test.skip(info.project.name !== "unseen", "setup is the same on every sample");
  const ctx = await browser.newContext({ baseURL });
  const page = await ctx.newPage();
  try {
    // The samples have their admin already, so the page is told there's none.
    await page.route("**/api/first-run", (route) => route.fulfill({ json: { first_admin: true, setup: true } }));
    for (const width of [1440, 1024, 390]) {
      await page.setViewportSize({ width, height: 700 });
      await page.goto("/");
      await page.getByRole("textbox").fill("Ida Berg");
      await page.keyboard.press("Enter");
      await expect(page.getByLabel("Username")).toHaveValue("ida");
      const slid = await page.evaluate(() => {
        const frames = [document.scrollingElement!, document.querySelector(".wz")!, document.querySelector(".wz-main")!];
        return frames.map((el) => { el.scrollLeft = 500; return el.scrollLeft; });
      });
      expect(slid, `${width} px wide`).toEqual([0, 0, 0]);
    }
  } finally {
    await ctx.close();
  }
});
