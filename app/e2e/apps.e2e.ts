// Apps (teardown on unseen): install CRM from Build -> Apps, publish its change, use its rail place, tabs, Overview,
// quick edit, and clerk clearance, then roll back so the sample stays clean.

import { expect, test, type APIRequestContext } from "@playwright/test";
import { makeClerk, signIn } from "./helpers";

const SEPIA = { "X-Sepia": "1" };
const APP = "crm";
const call = async (request: APIRequestContext, tool: string, args: unknown) => (await request.post(`/tools/${tool}`, { headers: SEPIA, data: args })).json();
const step = (request: APIRequestContext, name: string, body: Record<string, unknown>) => request.post(`/api/manager/onboardings/${encodeURIComponent(name)}`, { headers: SEPIA, data: body }).then((r) => r.json());
const store = async (request: APIRequestContext): Promise<{ app: string; installed: unknown; in_review: string | null }[]> =>
  (await (await request.get("/api/manager/apps", { headers: SEPIA })).json()).apps;

async function latest(request: APIRequestContext): Promise<number> {
  const versions: { number: number; latest: boolean }[] = (await call(request, "changes", {})).versions ?? [];
  return versions.find((v) => v.latest)?.number ?? 0;
}

async function approveAndPublish(request: APIRequestContext, name: string) {
  expect((await step(request, name, { do: "approve" })).error).toBeUndefined();
  expect((await step(request, name, { do: "publish" })).error).toBeUndefined();
}

async function uninstall(request: APIRequestContext, id = APP) {
  const app = (await store(request)).find((a) => a.app === id);
  if (app?.in_review) await step(request, app.in_review, { do: "abandon" });
  if (!app?.installed) return;
  const started = await (await request.post("/api/manager/onboardings", { headers: SEPIA, data: { uninstall_app: id } })).json();
  await approveAndPublish(request, started.name);
}

async function rollBack(request: APIRequestContext, to: number) {
  const started = await (await request.post("/api/manager/onboardings", { headers: SEPIA, data: { roll_back: to, reason: "e2e rollback" } })).json();
  if (!started.published || started.published.error) await approveAndPublish(request, started.name);
}

test("CRM installs from Build -> Apps, opens on rail with clearance, and rolls back", async ({ page, browser, baseURL }, info) => {
  test.skip(info.project.name !== "unseen apps", "runs once as unseen teardown");
  test.setTimeout(180_000);
  await signIn(page);
  await uninstall(page.request);
  let installed = 0;

  try {
    await page.goto("/build/apps");
    const tile = page.locator(`.bento-tile[data-app="${APP}"]`);
    await expect(tile).toBeVisible();
    await tile.click();
    const sheet = page.locator(`aside[data-sheet="${APP}"]`);
    await expect(sheet).toBeVisible();
    await sheet.getByRole("button", { name: "Review in Changes", exact: true }).click();
    await sheet.getByRole("link", { name: "Review the change" }).click();
    await expect(page).toHaveURL(/\/build\/changes\/[^/]+$/);
    const name = decodeURIComponent(new URL(page.url()).pathname.split("/").pop() ?? "");

    await approveAndPublish(page.request, name);
    installed = await latest(page.request);

    await page.goto("/");
    await page.locator(`[data-rail="app:${APP}"]`).click();
    await expect(page).toHaveURL(/\/apps\/crm/);
    await expect(page.locator('.app-place[data-entry="overview"] .overview')).toBeVisible();
    await expect(page.locator('.app-place .overview [aria-label="Expected margin by client"]')).toBeVisible();

    // Create a lead and quick-edit its stage.
    await page.goto("/apps/crm/leads");
    await page.locator('.page-head [data-action="new"]').click();
    const dialog = page.getByRole("dialog");
    await dialog.getByLabel("Name", { exact: true }).fill("Praxis E2E");
    await dialog.getByLabel("Reason", { exact: true }).fill("Requested quote.");
    await dialog.getByRole("button", { name: "Execute" }).click();
    await expect(dialog).toBeHidden();
    const row = page.locator(".list-grid tr", { has: page.locator('a[data-record^="Lead/"]', { hasText: "Praxis E2E" }) });
    await expect(row).toBeVisible();
    await row.locator('[data-qe="stage"]').click();
    await page.locator('.quick-edit-choices [data-set="contacted"]').click();
    await expect(row.locator('[data-qe="stage"]')).toHaveText(/Contacted/);

    // The board: each column's head counts and sums, a card shows its owner and days, and a move that needs
    // approval proposes at once and leaves its card where it is, marked, with the sheet saying so too.
    const types: Record<string, string> = (await call(page.request, "apps", { app: APP })).apps[0].types;
    const made = async (type: string, params: Record<string, unknown>) => {
      const ran = await call(page.request, "run_action", { type, action: "new", params, reason: "e2e board", key: crypto.randomUUID() });
      expect(ran.state, JSON.stringify(ran)).toBe("done");
      return (ran.changed as { object: string; created?: boolean }[]).find((c) => c.created)!.object;
    };
    // The calendar goes by the reader's own day, which is ahead of UTC's for an hour or two after midnight.
    const today = new Date().toLocaleDateString("sv-SE");
    const client = await made(types.Client, { name: "Nordlicht E2E" });
    const deal = (name: string, amount: number, stage: string) => made(types.Opportunity, { name, client, stage, owner: "Lena Hoff", close_on: today, amount: { amount, currency: "EUR" } });
    const big = await deal("Data platform E2E", 88000, "negotiation");
    await deal("Booking portal E2E", 36000, "qualifying");
    await page.goto("/apps/crm/opportunities");
    const column = (stage: string) => page.locator(`.board-col[data-stage="${stage}"]`);
    await expect(column("negotiation").locator(".board-col-count")).toHaveText("1");
    await expect(column("negotiation").locator(".board-col-sum")).toContainText("88");
    await expect(column("qualifying").locator(".board-col-count")).toHaveText("1");
    await expect(page.getByRole("button", { name: "Closed in the last 30 days", pressed: true })).toBeVisible();
    const card = page.locator(`.board-card[data-record="${big}"]`);
    await expect(card.locator(".owner")).toHaveText("LH");
    // The engine stamps today in UTC, so between midnight and 1 a.m. in Germany the card is a day old.
    await expect(card.locator(".board-card-age")).toHaveText(/^[01] d$/);
    await card.dragTo(column("won"));
    await expect(column("negotiation").locator(".board-card.pending")).toHaveAttribute("data-waiting", "won");
    await expect(card.locator(".board-card-wait")).toContainText(/Won · 0 of 1 approved/);
    await expect(column("won").locator(".board-col-count")).toHaveText("0");
    await card.locator(".board-card-age").click();
    await expect(page.locator(".sheet .sheet-wait")).toContainText(/To Won.*Waiting for approval · 0 of 1/);

    // The calendar keeps Month and Week, and the deal closing today is on its day.
    await page.goto("/apps/crm/closing");
    await expect(page.locator('[data-view="calendar"] .list-filters .ui-segment')).toHaveText(["Month", "Week"]);
    await expect(page.locator(`.calendar-day[data-day="${today}"] .calendar-event`, { hasText: "Data platform E2E" })).toBeVisible();
    await page.locator('[data-view="calendar"] .list-filters .ui-segment', { hasText: "Week" }).click();
    await expect(page.locator(`.calendar-col[data-day="${today}"] .calendar-event`, { hasText: "Data platform E2E" }).locator(".calendar-event-sub")).toContainText("88");

    // Clerk sees CRM without confidential margin widgets, and the board's counts are what they may read.
    await makeClerk(page.request);
    const ctx = await browser.newContext({ baseURL });
    const clerk = await ctx.newPage();
    try {
      await signIn(clerk, "e2e_clerk");
      await clerk.goto("/apps/crm");
      await expect(clerk.locator('.app-place[data-entry="overview"] .overview')).toBeVisible();
      await expect(clerk.locator('[aria-label="Expected margin by client"]')).toHaveCount(0);
      await clerk.goto("/apps/crm/opportunities");
      const theirs = await call(clerk.request, "query", { type: types.Opportunity, filter: 'stage == "negotiation"', limit: 1, fields: [] });
      await expect(clerk.locator('.board-col[data-stage="negotiation"] .board-col-count')).toHaveText(String(theirs.total));
    } finally {
      await ctx.close();
    }
    // The waiting move is taken back, so nothing is left for Decisions once CRM is gone.
    for (const run of (await call(page.request, "proposals", { state: "waiting", type: types.Opportunity })).runs ?? []) {
      await call(page.request, "proposal", { id: run.run, withdraw: true });
    }
  } finally {
    if (installed > 1) await rollBack(page.request, installed - 1);
    else await uninstall(page.request);
  }
});
