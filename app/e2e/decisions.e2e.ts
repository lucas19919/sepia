// Decisions: one queue grouped by what is asked, with the same signal folded, clearance, Decision view + keyboard flow, Decided view, CRM duplicates, maritime matches.

import { expect, test, type APIRequestContext } from "@playwright/test";
import { makeClerk, me, recordPath, signIn } from "./helpers";

const SEPIA = { "X-Sepia": "1" };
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

    await clerk.goto("/decisions");
    await expect(clerk.locator(".queue .row").filter({ hasText: title })).toHaveCount(1);
    await clerk.locator(".queue .row").filter({ hasText: title }).click();
    await expect(clerk.locator(".choice-head .title")).toContainText(title);
    // Folded, the queue counts the same, and still names nothing the clerk may not read.
    const folded = await call(clerk.request, "decisions", { limit: 200, fold: true });
    expect(folded.kinds).toEqual(clerks.kinds);
    expect(JSON.stringify(folded)).not.toContain(secretTitle);

    await page.goto("/decisions");
    await expect(page.locator(".queue .row").first()).toBeVisible();
    await page.goto("/decisions/decided");
    await expect(page.getByRole("heading", { level: 1 })).toBeVisible();
  } finally {
    await call(page.request, "close_work", { id: own.work, outcome: "done" });
    await call(page.request, "close_work", { id: handed.work, outcome: "done" });
    await call(page.request, "close_work", { id: asked.work, outcome: "done", dropped: true });
    await ctx.close();
  }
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
    if (free.length < 2 && (await call(page.request, "prepare_action", { object: r.object, action: "send_reminder" })).in_progress === undefined) {
      free.push({ object: r.object, number: r.fields.invoice_number, address: r.fields["customer.contact_email"] });
    }
  }
  test.skip(free.length < 2, "fewer than 2 overdue invoices available");

  const ctx = await browser.newContext({ baseURL, viewport: { width: 1440, height: 900 } });
  const clerk = await ctx.newPage();
  await signIn(clerk, "e2e_finance");
  const fromClerk = (await call(clerk.request, "run_action", { object: free[0].object, action: "send_reminder", params: {}, reason: "e2e: overdue", key: `e2e-d1-${Date.now()}` })).run;
  const fromManager = (await call(page.request, "run_action", { object: free[1].object, action: "send_reminder", params: {}, reason: "e2e: secret manager note", key: `e2e-d2-${Date.now()}` })).run;
  try {
    await page.goto(`/decisions?kind=approve&choice=run:${fromClerk}`);
    const detail = page.locator(".decision-view");
    await expect(detail).toHaveAttribute("data-decision", `Decision/${fromClerk}`);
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
  await expect(view.getByRole("region", { name: "What matches" })).toBeVisible();
  await view.locator(".decision-buttons").getByRole("button", { name: /^Confirm/ }).click();
  await view.getByLabel("Why they're the same").fill("Transliterated name and swapped IMO digits.");
  await view.getByRole("button", { name: "Confirm and link" }).click();
  await expect(page.locator(`[data-choice="${noor!.key}"]`)).toHaveCount(0);
});
