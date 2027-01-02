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
  await expect(page.getByRole("region", { name: "Waiting for you" })).toBeVisible();
  await expect(page.getByRole("region", { name: "Data", exact: true })).toBeVisible();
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

test("Home says what's new since the last visit, and what was opened lately", async ({ page }) => {
  await signIn(page);
  const types = (await (await page.request.get("/api/me")).json()).catalog.types as { name: string; builtin?: boolean }[];
  let record = "";
  for (const type of types.filter((x) => !x.builtin)) {
    const found = await (await page.request.post("/tools/query", { headers: { "X-Sepia": "1" }, data: { type: type.name, limit: 1, fields: [] } })).json();
    if ((record = found.records?.[0]?.object ?? "")) break;
  }
  const [type, id] = [record.slice(0, record.indexOf("/")), record.slice(record.indexOf("/") + 1)];
  await page.goto(`/explore/${type}/${encodeURIComponent(id)}`);
  const name = (await page.locator(".record-head h1").innerText()).trim();
  await page.goto("/");
  const since = page.getByRole("region", { name: "What changed" });
  await expect(since).toContainText(/Since you were last here|In the last day/);
  // It always says something: what's new, or that nothing is.
  await expect(since.locator(".timeline > *, .quiet").first()).toBeVisible();
  const opened = page.getByRole("region", { name: "Recently opened" });
  await expect(opened).toContainText(name);
  await opened.getByRole("link", { name }).first().click();
  await expect(page.locator(`[data-sheet="${record}"]`)).toBeVisible();
  // The page makes room for it once, and what opened is let go of when it closes.
  await page.keyboard.press("Escape");
  await expect(page.locator(".docked")).toHaveCount(0);
});

test("Home leads to what waits, and a pinned chart opens its records and comes off", async ({ page }) => {
  await signIn(page);
  const type = ((await (await page.request.get("/api/me")).json()).catalog.types as { name: string; title: string; builtin?: boolean }[]).find((x) => !x.builtin)!;
  const pinned = await (await page.request.post("/api/dashboards/pin", {
    headers: { "X-Sepia": "1" },
    data: { dashboard: "home", title: "All of one type", kind: "number", source: { tool: "query", args: { type: type.name, limit: 1, fields: [] } } },
  })).json();
  expect(pinned.error, JSON.stringify(pinned)).toBeUndefined();
  await page.goto("/");
  await expect(page.locator("[data-loaded]")).toBeVisible();
  const chart = page.locator(`[data-chart="${pinned.pinned}"]`);
  await expect(chart).toContainText("All of one type");
  const shown = (await chart.locator(".chart-number").innerText()).trim();
  await chart.locator(".chart-number").click();
  await expect(page).toHaveURL(new RegExp(`/explore/${type.name}`));
  await expect(page.locator("main")).toContainText(shown);
  await page.goto("/");
  await chart.hover();
  await chart.getByRole("button", { name: /off Home/ }).click();
  await expect(chart).toHaveCount(0);

  // A bar opens its own group's records, as many as it says.
  const bars = await (await page.request.post("/api/dashboards/pin", {
    headers: { "X-Sepia": "1" },
    data: { dashboard: "home", title: "By name", kind: "bars", source: { tool: "metric", args: { name: `${type.name}.count`, group_by: type.title } } },
  })).json();
  expect(bars.error, JSON.stringify(bars)).toBeUndefined();
  await page.reload();
  const bar = page.locator(`[data-chart="${bars.pinned}"] a.bar-row`).first();
  const many = Number(await bar.locator(".bar-value").innerText());
  await bar.click();
  await expect(page).toHaveURL(new RegExp(`/explore/${type.name}`));
  await expect(page.locator(".list-grid tbody tr")).toHaveCount(many);
  await page.request.post(`/api/charts/${bars.pinned}`, { headers: { "X-Sepia": "1" }, data: { remove: true } });
  await page.goto("/");

  const group = page.getByRole("region", { name: "Waiting for you" }).locator("[data-group]").first();
  const key = await group.getAttribute("data-group");
  await group.click();
  await expect(page).toHaveURL(new RegExp(`/decisions/${key}`));
});

test("A chart over dates is a line that says the day it's on", async ({ page }) => {
  await signIn(page);
  const H = { "X-Sepia": "1" };
  const types = (await (await page.request.get("/api/me")).json()).catalog.types as { name: string; builtin?: boolean; members: { name: string; type?: string; kind: string }[] }[];
  const type = types.find((x) => !x.builtin && x.members.some((m) => m.kind === "property" && m.type === "date"));
  test.skip(!type, "no type here has a date");
  const date = type!.members.find((m) => m.kind === "property" && m.type === "date")!.name;
  const newest = await (await page.request.post("/tools/query", { headers: H, data: { type: type!.name, fields: [date], filter: `${date} != null`, sort: date, descending: true, limit: 1 } })).json();
  const from = new Date(Date.parse(newest.records[0].fields[date]) - 60 * 86_400_000).toISOString().slice(0, 10);
  const pinned = await (await page.request.post("/api/dashboards/pin", {
    headers: H,
    data: { dashboard: "home", title: "By day", kind: "line", source: { tool: "metric", args: { name: `${type!.name}.count`, group_by: date, filter: `${date} >= date("${from}")` } } },
  })).json();
  expect(pinned.error, JSON.stringify(pinned)).toBeUndefined();
  try {
    await page.goto("/");
    const plot = page.locator(`[data-chart="${pinned.pinned}"] .plot`);
    await plot.getByRole("button").focus();
    await plot.getByRole("button").press("ArrowRight");
    await expect(plot.getByRole("status")).toContainText(/\d/);
    if (process.env.E2E_SHOTS) await plot.screenshot({ path: `${process.env.E2E_SHOTS}/line.png` });
  } finally {
    await page.request.post(`/api/charts/${pinned.pinned}`, { headers: H, data: { remove: true } });
  }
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
    await user.goto("/settings?sheet=language");
    const pick = async (name: string) => {
      await user.getByRole("combobox", { name: /^(Language|Sprache)$/ }).click();
      await user.getByRole("option", { name }).click();
    };
    await pick("Deutsch");
    await expect(user.getByRole("navigation", { name: "Bereiche" })).toBeVisible();
    await pick("English");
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
      await page.getByLabel("Your name").fill("Ida Berg");
      await expect(page.getByText("You sign in as ida.")).toBeVisible();
      const slid = await page.evaluate(() => {
        const frames = [document.scrollingElement!, document.querySelector(".front")!, document.querySelector(".front-main")!];
        return frames.map((el) => { el.scrollLeft = 500; return el.scrollLeft; });
      });
      expect(slid, `${width} px wide`).toEqual([0, 0, 0]);
    }
  } finally {
    await ctx.close();
  }
});
