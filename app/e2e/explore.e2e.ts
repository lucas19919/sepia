// Explore front page, lists, spreads/filters, link following, side sheet, dossier provenance & clearance.

import { expect, test, type Page } from "@playwright/test";
import { catalog, listCount, listTool, listTotal, makeClerk, me, openHead, recordPath, signIn, type TypeInfo } from "./helpers";

const SEPIA = { "X-Sepia": "1" };
const call = async (page: Page, tool: string, args: Record<string, unknown>) => (await page.request.post(`/tools/${tool}`, { headers: SEPIA, data: args })).json();

function narrowable(types: TypeInfo[]): { type: TypeInfo; by: string } | undefined {
  for (const type of types) {
    const by = type.members.find((m) => m.kind === "property" && m.type === "enum");
    if (by) return { type, by: by.name };
  }
  return undefined;
}

test("Explore front page, type search, spreads filter, follow link, and side sheet", async ({ page }) => {
  await signIn(page);
  const types = await catalog(page);
  await page.goto("/explore");
  await expect(page.getByRole("heading", { level: 1, name: "Explore" })).toBeVisible();
  // The firm's own, which the page lists before Sepia's.
  const rows = page.getByRole("main").locator(types.map((ty) => `[data-type="${ty.name}"]`).join(", "));
  await expect(rows.first()).toBeVisible();
  // Those without a record are folded away under a heading of their own.
  const { types: counts } = (await (await page.request.post("/tools/counts", { headers: SEPIA, data: {} })).json()) as { types: Record<string, number> };
  const empty = page.getByRole("main").getByRole("region", { name: "Types" }).getByRole("button", { name: /^Empty/ });
  if (Object.values(counts).includes(0)) {
    await expect(rows).toHaveCount(types.filter((ty) => counts[ty.name]).length);
    await empty.click();
  }
  await expect(rows).toHaveCount(types.length);

  // Every signal open on a type's records leads to those records.
  const signal = rows.locator(".tag").first();
  if (await signal.count()) {
    const said = Number((await signal.locator(".num").innerText()).replace(/\D/g, ""));
    await signal.click();
    await expect.poll(() => listTotal(page)).toBe(said);
    await page.goBack();
    if (Object.values(counts).includes(0)) await empty.click();
  }

  // Instant type filter works.
  await page.getByRole("textbox", { name: "Find a type or a record" }).fill("zzqx-none");
  await expect(rows).toHaveCount(0);
  await page.getByRole("textbox", { name: "Find a type or a record" }).fill("");
  await expect(rows).toHaveCount(types.length);

  // Open a narrowable type, pick a value from its column's head, verify chip & count, then clear.
  const found = narrowable(types);
  if (found) {
    await page.goto(`/explore/${found.type.name}?q=${encodeURIComponent(JSON.stringify({ columns: [found.by] }))}`);
    const all = await listTotal(page);
    await openHead(page, found.by.replaceAll("_", " ").replace(/^./, (c) => c.toUpperCase()));
    const value = page.getByRole("menuitemcheckbox").first();
    const expected = Number((await value.locator("b").innerText()).replace(/\D/g, ""));
    await value.click();
    await expect(page.locator(".list-find .ui-chip")).toHaveCount(1);
    await expect.poll(() => listTotal(page)).toBe(expected);
    await page.keyboard.press("Escape");
    await page.locator(".list-find .ui-chip").getByRole("button", { name: /^Remove/ }).click();
    await expect.poll(() => listTotal(page)).toBe(all);

    // The filter button offers the same values, to tick instead of type.
    await page.getByRole("button", { name: "Add filter", exact: true }).click();
    await page.getByRole("textbox", { name: "Find a field" }).fill(found.by.replaceAll("_", " "));
    await page.getByRole("option").first().click();
    const tick = page.locator(".filter-popover .head-value").first();
    await tick.click();
    await expect(tick).toHaveAttribute("aria-pressed", "true");
    await expect.poll(() => listTotal(page)).toBe(expected);
    await page.keyboard.press("Escape");
    await page.locator(".list-find .ui-chip").getByRole("button", { name: /^Remove/ }).click();
    await expect.poll(() => listTotal(page)).toBe(all);

    // In groups, each line opens its rows in place, and together they hold them all.
    await openHead(page, found.by.replaceAll("_", " ").replace(/^./, (c) => c.toUpperCase()));
    await page.getByRole("menuitem", { name: "Group" }).click();
    const groups = page.locator(".list-grid tr.group[data-group]");
    await expect(groups.first()).toBeVisible();
    const held = await groups.locator(".title + td").allInnerTexts();
    expect(held.reduce((sum, n) => sum + Number(n.replace(/\D/g, "")), 0)).toBe(all);
    await groups.first().click();
    await expect(page.locator(".group-rows tr.clickable").first()).toBeVisible();
  }

  // Follow a link from a type with links.
  const linked = types.find((t) => t.members.some((m) => m.kind === "link" && types.some((x) => x.name === m.to)));
  if (linked) {
    await page.goto(`/explore/${linked.name}`);
    await expect(listCount(page)).toBeVisible();
    await listTool(page, "Follow link");
    await page.locator(".follow-links a").first().click();
    await expect(page).toHaveURL(/\/explore\/\w+\?q=/);
    await expect(listCount(page)).toBeVisible();
  }

  // Clicking a row opens the side sheet; closing restores URL; opening full page opens the dossier.
  await page.goto(`/explore/${types[0].name}`);
  await page.locator("tbody tr").first().locator("td").nth(1).click({ position: { x: 4, y: 4 } });
  await expect(page.locator("aside.sheet")).toBeVisible();
  await expect(page).toHaveURL(/\?open=/);
  await page.locator("aside.sheet").getByRole("button", { name: "Open record" }).click();
  await expect(page).toHaveURL(/\/explore\/\w+\/[^/?]+$/);
  await expect(page.locator("[data-dossier] .record-head")).toBeVisible();
});

test("A record's page has each thing once: what needs someone, its details, its links as tabs with a map, and its activity", async ({ page }) => {
  await signIn(page);
  // The record of any type with the most records behind one of its links.
  let best = { object: "", link: "", count: 0 };
  for (const type of await catalog(page)) {
    const first = (await call(page, "query", { type: type.name, limit: 1, fields: [] })).records?.[0]?.object;
    const links: { link: string; cardinality: string; count: number }[] = first ? ((await call(page, "read", { object: first, parts: ["links"] })).links?.links ?? []) : [];
    for (const l of links) if (l.cardinality === "many" && l.count > best.count) best = { object: first, link: l.link, count: l.count };
  }
  expect(best.count, "a record with links").toBeGreaterThan(0);
  await page.goto(`/explore/${best.object}`);
  const linked = page.getByRole("region", { name: "Linked" });
  await linked.locator(`[data-link="${best.link}"]`).click();
  await expect(linked.locator("tbody tr").first()).toBeVisible();
  expect(await linked.locator("tbody tr").count()).toBeLessThanOrEqual(50);
  // However much there is, the page ends where the window does, and what it leads to and what happened are both in view.
  expect(await page.locator("main.scroll").evaluate((el) => el.scrollHeight - el.clientHeight)).toBeLessThanOrEqual(1);
  await expect(page.getByRole("region", { name: "Activity" })).toBeInViewport({ ratio: 0.9 });
  await linked.getByRole("tab", { name: "Map" }).click();
  await expect(linked.getByRole("region", { name: "What it's linked to" }).locator(".graph-node.focus")).toHaveCount(1);

  // A signal raised by hand is a line at the top until it's closed, and what's written is the newest of the activity.
  const said = `Checked by phone ${Date.now().toString(36)}`;
  await page.getByRole("button", { name: "More", exact: true }).click();
  await page.getByRole("menuitem", { name: "Raise a signal" }).click();
  await page.getByLabel("Reason").fill(said);
  await page.getByRole("dialog").getByRole("button", { name: "Raise a signal" }).click();
  const line = page.locator(".record-attention .row").filter({ hasText: said });
  await expect(line).toHaveCount(1);
  await line.getByRole("button", { name: "Close" }).click();
  await expect(line).toHaveCount(0);
  const activity = page.getByRole("region", { name: "Activity" });
  await activity.getByLabel("Note", { exact: true }).fill(said);
  await activity.getByRole("button", { name: "Post" }).click();
  await expect(activity.locator("li").first()).toContainText(said);
});

test("A long list reads on as it's scrolled, keeps only the rows in sight, and says what its columns come to", async ({ page }) => {
  await signIn(page);
  const types = await catalog(page);
  const totals = await Promise.all(types.map(async (type) => ({ type, total: ((await call(page, "query", { type: type.name, limit: 1, fields: [] })).total ?? 0) as number })));
  const longest = totals.sort((a, b) => b.total - a.total)[0];
  // A sample whose types are all short has nothing to scroll to.
  if (!longest || longest.total <= 300) return;
  await page.goto(`/explore/${longest.type.name}`);
  const grid = page.locator(".list-grid");
  const last = () => grid.locator("tr[data-at]").last().getAttribute("data-at").then(Number);
  await expect(grid.locator("tr[data-at]").first()).toBeVisible();
  await expect(grid.locator("table").first()).toHaveAttribute("aria-rowcount", String(longest.total));
  await expect(grid.locator("tfoot")).toBeVisible();
  for (let i = 0; i < 4; i++) {
    const before = await last();
    await grid.evaluate((el) => el.scrollTo(0, el.scrollHeight));
    await expect.poll(last).toBeGreaterThan(before);
  }
  expect(await last()).toBeGreaterThan(200);
  expect(await grid.locator("tr[data-at]").count()).toBeLessThan(160);
});

test("Carried set and dossier respect clearance, and CRM shows merged sources", async ({ page, browser, baseURL }, info) => {
  await signIn(page);
  await makeClerk(page.request);

  if (info.project.name === "crm") {
    const merged = await call(page, "query", { type: "Customer", text: "Acme", limit: 1 });
    const acme = merged.records?.[0]?.object as string | undefined;
    expect(acme).toBeTruthy();
    await page.goto(recordPath(acme!));
    await expect(page.locator("main")).toContainText(/crm|billing/i);
    return;
  }

  const types = await catalog(page);
  let carried: { path: string; to: string } | undefined;
  for (const type of types) {
    const link = type.members.find((m) => m.kind === "link" && m.cardinality === "many" && types.some((t) => t.name === m.to));
    if (!link) continue;
    const first = (await call(page, "query", { type: type.name, limit: 1, fields: [] })).records?.[0];
    if (!first) continue;
    carried = { path: `/explore/${type.name}/${encodeURIComponent(first.object.slice(first.object.indexOf("/") + 1))}/${link.name}`, to: link.to! };
    break;
  }
  test.skip(!carried, "no record with a many link");

  await page.goto(carried!.path);
  const managerCount = await listTotal(page);
  const ctx = await browser.newContext({ baseURL });
  const clerk = await ctx.newPage();
  try {
    await signIn(clerk, "e2e_clerk");
    const clerkTypes = (await me(clerk.request)).catalog.types.map((t: { name: string }) => t.name);
    await clerk.goto(carried!.path);
    if (clerkTypes.includes(carried!.to)) {
      expect(await listTotal(clerk)).toBeLessThanOrEqual(managerCount);
    } else {
      await expect(clerk.getByRole("heading", { name: "Nothing here" })).toBeVisible();
    }
  } finally {
    await ctx.close();
  }
});

test("A dossier's times are in the reader's zone, and its export's are in UTC and say so", async ({ browser, baseURL }) => {
  const zone = "America/New_York";
  const ctx = await browser.newContext({ baseURL, timezoneId: zone });
  const page = await ctx.newPage();
  try {
    await signIn(page);
    const type = (await catalog(page))[0];
    const object = (await call(page, "query", { type: type.name, limit: 1, fields: [] })).records[0].object as string;
    const at = (await call(page, "export", { object })).history.events[0].at as string;
    // The time as the browser itself writes it in a zone.
    const reads = (timeZone: string) =>
      page.evaluate(([at, timeZone]) => new Intl.DateTimeFormat("en-GB", { day: "numeric", month: "short", year: "numeric", hour: "2-digit", minute: "2-digit", timeZone }).format(new Date(at)), [at, timeZone]);
    const [here, utc] = [await reads(zone), await reads("UTC")];
    expect(here).not.toBe(utc);

    await page.goto(recordPath(object));
    await expect(page.getByRole("region", { name: "Activity" }).locator(".when").filter({ hasText: here }).first()).toBeVisible();
    await expect(page.getByRole("region", { name: "Activity" }).locator(".when").filter({ hasText: utc })).toHaveCount(0);

    await page.goto(`${recordPath(object)}?report`);
    const paper = page.getByRole("article", { name: "Exported record" });
    await expect(paper.locator(".report-when").first()).toHaveText(utc);
    await expect(paper).toContainText("Times are in UTC.");
    await expect(paper.locator("dd").nth(1)).toHaveText(/, \d{2}:\d{2} UTC$/);
  } finally {
    await ctx.close();
  }
});
