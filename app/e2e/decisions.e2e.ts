// Decisions: what waits, by what to do, with clearance, records acted on together, Decision view + keyboard flow, Decided view, CRM duplicates, maritime matches.

import { expect, test, type APIRequestContext, type Page } from "@playwright/test";
import { listTotal, makeClerk, me, openHead, recordPath, signIn } from "./helpers";

const SEPIA = { "X-Sepia": "1" };
const shot = async (page: Page, name: string) => { if (process.env.E2E_SHOTS) await page.screenshot({ path: `${process.env.E2E_SHOTS}/decisions-${name}.png` }); };
const PASSWORD = () => process.env.E2E_PASSWORD ?? "";
const call = async (request: APIRequestContext, tool: string, args: unknown) => (await request.post(`/tools/${tool}`, { headers: SEPIA, data: args })).json();

type Choice = { key: string; kind: string; object?: string; title?: unknown; records?: { object: string; title: unknown }[]; opens: { work?: number; duplicate?: number; match?: number } };

test("Queue ordering, kind filter, and clerk clearance hold", async ({ page, browser, baseURL }) => {
  await signIn(page);
  await makeClerk(page.request);

  // Ordering check via engine.
  const queue = await call(page.request, "decisions", { limit: 200 });
  const rank: Record<string, number> = { high: 3, medium: 2, low: 1 };
  const choices: { late: boolean; stake: { severity?: string } }[] = queue.choices;
  for (let i = 1; i < choices.length; i++) {
    const [a, b] = [choices[i - 1], choices[i]];
    if (a.late !== b.late) { expect(a.late).toBe(true); continue; }
    expect(rank[a.stake.severity ?? ""] ?? 0).toBeGreaterThanOrEqual(rank[b.stake.severity ?? ""] ?? 0);
  }

  const ctx = await browser.newContext({ baseURL, viewport: { width: 1440, height: 900 } });
  const clerk = await ctx.newPage();
  await signIn(clerk, "e2e_clerk");
  const theirs: { name: string }[] = (await me(clerk.request)).catalog.types;
  let object: string | undefined;
  for (const type of theirs) {
    object = (await call(clerk.request, "query", { type: type.name, limit: 1 })).records?.[0]?.object;
    if (object) break;
  }
  if (!object) { await ctx.close(); test.skip(true, "clerk has no readable record"); return; }

  const title = `e2e: handle ${Date.now() % 100000}`;
  const secretTitle = `e2e: manager note ${Date.now() % 100000}`;
  const own = await call(clerk.request, "open_work", { object, title, due_days: 0 });
  const handed = await call(page.request, "open_work", { object, title: secretTitle, owner_kind: "person", owner: "e2e_clerk", due_days: 3 });
  const asked = await call(clerk.request, "ask_access", { object, why: "e2e: access check" });
  try {
    const clerks = await call(clerk.request, "decisions", { limit: 200 });
    expect(JSON.stringify(clerks)).not.toContain(secretTitle);
    expect(clerks.kinds.grant).toBe(0);

    await clerk.goto("/decisions/do/tasks");
    const row = clerk.locator("tbody tr").filter({ hasText: title });
    await expect(row).toHaveCount(1);
    await row.click();
    await expect(clerk.locator(".decision-panel h1")).toContainText(title);
    // By what to do, the queue counts the same, and still names nothing the clerk may not read.
    const grouped = await call(clerk.request, "decisions", { groups: true });
    expect(grouped.kinds).toEqual(clerks.kinds);
    expect(JSON.stringify(grouped)).not.toContain(secretTitle);

    await page.goto("/decisions");
    await expect(page.locator("[data-group]").first()).toBeVisible();
    await page.goto("/decisions/decided");
    await expect(page.getByRole("heading", { level: 1 })).toBeVisible();
  } finally {
    await call(page.request, "close_work", { id: own.work, outcome: "done" });
    await call(page.request, "close_work", { id: handed.work, outcome: "done" });
    await call(page.request, "close_work", { id: asked.work, outcome: "done", dropped: true });
    await ctx.close();
  }
});

test("Records with a signal are searched, narrowed by signal, picked and acted on together", async ({ page }) => {
  await signIn(page);
  const groups: { key: string; type: string; count: number; rules: { rule: string; count: number }[]; records: boolean; action?: string }[] = (await call(page.request, "decisions", { groups: true })).groups;
  const group = groups.find((g) => g.records && g.action && g.count > 1);
  test.skip(!group, "nothing to do on more than one record");
  // Decisions opens on everything that waits. A group's line opens it, and a signal in it the records with that one.
  await page.goto("/decisions");
  const line = page.locator(`[data-group="${group!.key}"]`);
  const table = page.locator(`[data-group-page="${group!.key}"]`);
  await line.locator(".way-signals a").first().click();
  await expect(table).toBeVisible();
  await expect.poll(() => listTotal(page)).toBe(group!.rules[0].count);
  await page.goBack();
  await line.locator(".way-what a").click();
  await expect(table.locator("tbody tr td.title").first()).toBeVisible();
  // The table starts where Explore's does, whatever is open. Measured once its records are in, not their placeholder.
  const top = (await table.locator(".list-grid").boundingBox())!.y;
  await page.goto(`/explore/${group!.type}`);
  await expect(page.locator("tbody tr td.title").first()).toBeVisible();
  expect((await page.locator(".list-grid").boundingBox())!.y).toBe(top);

  await page.goto(`/decisions/${group!.key}`);
  await expect(table.locator("[data-main]")).toBeDisabled();
  for (const n of [0, 1]) await table.locator("tbody tr").nth(n).getByRole("checkbox").click();
  await expect(table.locator("[data-main]")).toContainText("2");
  await table.locator("[data-main]").click();
  await expect(page.getByRole("dialog")).toContainText("Reason");
  await page.keyboard.press("Escape");

  if (group!.rules.length > 1) {
    await openHead(page, "Signals");
    const first = page.getByRole("menuitemcheckbox").first();
    const count = await first.locator("b").innerText();
    await first.click();
    await expect(page).toHaveURL(/flagged/);
    await expect(table.locator(".page-count")).toContainText(count);
    await page.keyboard.press("Escape");
  }
  // A record opens beside the table, with what to do as its first button and the next one a click away.
  await table.locator("tbody tr").first().locator("td.title").click();
  await expect(page.locator("[data-queue-at]")).toBeVisible();
});

test("Decision view approve/decline and keyboard flow with clerk withheld values (unseen)", async ({ page, browser, baseURL }, info) => {
  test.skip(info.project.name !== "unseen", "unseen-specific reminder flow");
  await signIn(page);
  const levels: string[] = (await me(page.request)).levels;
  const change = (body: Record<string, unknown>) => page.request.post("/api/settings", { headers: SEPIA, data: body }).then((r) => r.json());
  await change({ do: "add_role", id: "e2e_finance", name: "Finance clerk", spaces: ["decisions", "explore"] });
  await change({ do: "add_person", id: "e2e_finance", level: levels[1], compartments: ["finance"], password: PASSWORD() });
  await change({ do: "change_account", id: "e2e_finance", role: "e2e_finance", password: PASSWORD() });

  const found = await call(page.request, "query", {
    type: "Invoice",
    filter: "reminder_due && currency == 'EUR' && outstanding >= money(5000, 'EUR') && customer.contact_email != null && customer.segment != 'key_accounts'",
    fields: ["invoice_number", "customer.contact_email"],
    limit: 12,
  });
  const free: { object: string; number: string; address: string }[] = [];
  for (const r of found.records ?? []) {
    if (free.length < 4 && (await call(page.request, "prepare_action", { object: r.object, action: "send_reminder" })).in_progress === undefined) {
      free.push({ object: r.object, number: r.fields.invoice_number, address: r.fields["customer.contact_email"] });
    }
  }
  test.skip(free.length < 4, "fewer than 4 overdue invoices available");

  const ctx = await browser.newContext({ baseURL, viewport: { width: 1440, height: 900 } });
  const clerk = await ctx.newPage();
  await signIn(clerk, "e2e_finance");
  const fromClerk = (await call(clerk.request, "run_action", { object: free[0].object, action: "send_reminder", params: {}, reason: "e2e: overdue", key: `e2e-d1-${Date.now()}` })).run;
  const fromManager = (await call(page.request, "run_action", { object: free[1].object, action: "send_reminder", params: {}, reason: "e2e: secret manager note", key: `e2e-d2-${Date.now()}` })).run;
  try {
    // Two more are approved together, from their own table.
    const more = [];
    for (const f of free.slice(2)) more.push((await call(clerk.request, "run_action", { object: f.object, action: "send_reminder", params: {}, reason: "e2e: overdue", key: `e2e-d3-${f.number}-${Date.now()}` })).run);
    await page.goto("/decisions/approve/Invoice.send_reminder");
    const rows = page.locator("tbody tr");
    await expect(rows.first()).toBeVisible();
    await shot(page, "approve");
    await page.getByRole("checkbox", { name: "Select all shown" }).click();
    await expect(page.locator("[data-main]")).toBeDisabled();
    for (const run of more) await page.locator(`[data-choice="run:${run}"]`).getByRole("checkbox").click();
    await expect(page.locator("[data-main]")).toHaveText("Approve 2");
    await page.locator("[data-main]").click();
    for (const run of more) await expect(page.locator(`[data-choice="run:${run}"]`)).toHaveCount(0);

    await page.goto(`/decisions?kind=approve&choice=run:${fromClerk}`);
    const detail = page.locator(".decision-view");
    await expect(detail).toHaveAttribute("data-decision", `Decision/${fromClerk}`);
    await shot(page, "one");
    await detail.getByRole("button", { name: "Approve" }).click();
    await expect(page.locator(`[data-decision="Decision/${fromClerk}"]`)).toHaveCount(0);

    // Clerk sees manager's note & protected email withheld, then declines via keyboard.
    await clerk.goto(`/decisions?kind=approve&choice=run:${fromManager}`);
    await expect(clerk.locator(".decision-view")).toContainText("Withheld");
    await expect(clerk.locator("body")).not.toContainText("secret manager note");
    await clerk.keyboard.press("d");
    await clerk.getByRole("textbox", { name: "Reason for declining" }).fill("e2e: promised Friday");
    await clerk.keyboard.press("Enter");
    await expect(clerk.locator(`[data-decision="Decision/${fromManager}"]`)).toHaveCount(0);
    await page.goto("/decisions/decided");
    await expect(rows.first()).toBeVisible();
    await shot(page, "decided");
    await page.goto("/");
    await expect(page.locator("[data-loaded]")).toBeVisible();
    await shot(page, "home");
  } finally {
    await ctx.close();
  }
});

test("Possible duplicates merge & undo (crm)", async ({ page }, info) => {
  test.skip(info.project.name !== "crm", "crm-specific duplicates");
  await signIn(page);
  const queue = await call(page.request, "decisions", { kind: "duplicate", limit: 100 });
  const nordkamm = (queue.choices as Choice[]).find((c) => JSON.stringify(c.records ?? []).includes("Nordkamm"));
  expect(nordkamm).toBeTruthy();
  const id = nordkamm!.opens.duplicate!;
  const read = await call(page.request, "duplicate", { id });
  await page.goto(`/decisions?kind=duplicate&choice=${encodeURIComponent(nordkamm!.key)}`);
  await page.locator(`[data-choice="${nordkamm!.key}"]`).click();
  const view = page.locator(`[data-duplicate="${id}"]`);
  await view.getByRole("button", { name: "Merge" }).click();
  await expect(page.locator(`[data-choice="${nordkamm!.key}"]`)).toHaveCount(0);

  await page.goto(recordPath(read.merge.keeps));
  const banner = page.locator(`[data-merged="${read.merge.folds}"]`);
  await banner.getByRole("button", { name: "Undo merge" }).click();
  await banner.getByRole("button", { name: "Undo merge" }).click();
  await expect(banner).toHaveCount(0);
});

test("Possible sanctions match confirm (maritime)", async ({ page }, info) => {
  test.skip(info.project.name !== "maritime", "maritime-specific matches");
  await signIn(page);
  const all = (await call(page.request, "decisions", { kind: "match", limit: 50 })).choices as Choice[];
  const noor = all.find((c) => JSON.stringify(c.records ?? []).includes("AL-NOOR"));
  expect(noor).toBeTruthy();
  await page.goto(`/decisions?kind=match&choice=${encodeURIComponent(noor!.key)}`);
  await page.locator(`[data-choice="${noor!.key}"]`).click();
  const view = page.locator(`[data-match="${noor!.opens.match}"]`);
  // The two are side by side, with what matched marked.
  await expect(view.locator("[data-line][data-match]").first()).toBeVisible();
  await view.locator(".decision-buttons").getByRole("button", { name: /^Confirm/ }).click();
  await view.getByLabel("Why they're the same").fill("Transliterated name and swapped IMO digits.");
  // The server works out every level and signal again before it answers, which takes a while on a busy machine.
  const answered = page.waitForResponse((r) => r.url().endsWith("/tools/decide_match"), { timeout: 45_000 });
  await view.getByRole("button", { name: "Confirm and link" }).click();
  expect((await answered).ok()).toBe(true);
  await expect(page.locator(`[data-choice="${noor!.key}"]`)).toHaveCount(0);
});
