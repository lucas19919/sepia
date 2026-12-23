// What the browser tests share: signing in, the model's types, a clerk to look as, and the screens to check.

import { expect, type APIRequestContext, type Page } from "@playwright/test";

export type Member = { name: string; kind: string; type?: string; to?: string; cardinality?: string };
export type TypeInfo = { name: string; title?: string; builtin?: boolean; members: Member[]; rules?: { name: string }[]; key_properties: string[]; actions?: { name: string; target?: string }[] };

const PASSWORD = () => process.env.E2E_PASSWORD ?? "";
const SEPIA = { "X-Sepia": "1" };

/** The data manager: `e2e`, cleared for everything, with no role, so every space shows. */
export async function signIn(page: Page, name = "e2e") {
  const signed = await page.request.post("/api/sign-in", { data: { name, password: PASSWORD() }, headers: { "X-Sepia": "1" } });
  expect(signed.ok(), `sign in as ${name}, with E2E_PASSWORD`).toBeTruthy();
}

/** A list's count in its head: how many it holds, or how many of all its type's records. */
export const listCount = (page: Page) => page.locator(".pv-head .pv-count").first();

/** How many records a list holds, read from its head. */
export async function listTotal(page: Page): Promise<number> {
  await expect(listCount(page)).toHaveText(/^\d/);
  return Number((await listCount(page).innerText()).split(" ")[0].replace(/\D/g, ""));
}

/** One of a list's tools: Columns and Follow link are in its toolbar, Graph and Export CSV under its More. */
export async function listTool(page: Page, name: string) {
  if (name === "Columns" || name === "Follow link") {
    await page.getByRole("button", { name, exact: true }).click();
    return;
  }
  await page.getByRole("button", { name: "More", exact: true }).click();
  await page.getByRole("menuitem", { name }).click();
}

/** Opens a list's Filter rail, how its values spread beside its rows, unless it's open already. */
export async function openFilters(page: Page) {
  const filter = page.getByRole("button", { name: "Filter", exact: true });
  await expect(filter).toBeVisible();
  if ((await filter.getAttribute("aria-pressed")) !== "true") await filter.click();
  await expect(page.locator(".ex-rail")).toBeVisible();
}

export async function me(request: APIRequestContext) {
  return (await request.get("/api/me")).json();
}

/** The model's own types. Sepia's own, such as decisions and agents, are the same on every sample, and `own.e2e.ts`
 * checks them. */
export async function catalog(page: Page): Promise<TypeInfo[]> {
  return (await me(page.request)).catalog.types.filter((t: TypeInfo) => !t.builtin);
}

/**
 * A receivables clerk, made by `e2e` in Settings: a role that sees Home, Decisions and Explore, and a person at the
 * model's second level with no compartments. Making them again finds them already there.
 */
export async function makeClerk(request: APIRequestContext) {
  const levels: string[] = (await me(request)).levels;
  const change = (body: Record<string, unknown>) => request.post("/api/settings", { headers: SEPIA, data: body }).then((r) => r.json());
  await change({ do: "add_role", id: "e2e_clerk", name: "Receivables clerk", spaces: ["decisions", "explore"] });
  // Only create/update password when the clerk doesn't exist yet, so parallel workers never revoke each other's session.
  const added = await change({ do: "add_person", id: "e2e_clerk", level: levels[Math.min(1, levels.length - 1)], compartments: [], password: PASSWORD() });
  if (added.error) return;
  const given = await change({ do: "change_account", id: "e2e_clerk", role: "e2e_clerk" });
  expect(given.changed, `the clerk has their role: ${JSON.stringify(given)}`).toBe("e2e_clerk");
}

/** A record's page, from `Type/id`. */
export const recordPath = (object: string) => `/explore/${object.slice(0, object.indexOf("/"))}/${encodeURIComponent(object.slice(object.indexOf("/") + 1))}`;

/** A record the manager may read and the clerk may not, with the title the manager sees, if the sample has one. */
export async function findAbove(request: import("@playwright/test").APIRequestContext, manager: any, clerk: any): Promise<{ object: string; title?: string } | undefined> {
  const theirs = new Set(clerk.catalog.types.map((t: { name: string }) => t.name));
  const hidden = manager.catalog.types.find((t: TypeInfo) => !t.builtin && !theirs.has(t.name));
  if (!hidden) return undefined;
  const found = await (await request.post("/tools/query", { headers: { "X-Sepia": "1" }, data: { type: hidden.name, limit: 1 } })).json();
  const record = found.records?.[0];
  if (!record?.object) return undefined;
  const title = typeof record.title === "string" ? record.title : record.title?.untrusted_text;
  return { object: record.object, title: typeof title === "string" && title.length >= 3 ? title : undefined };
}
