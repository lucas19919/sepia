// Walking every view for the checks that read each one: contrast, the visual system's tokens and the five words. The
// walk makes what the pages one click in need, in a fixture with a request context and a time budget of its own. What it
// made is tidied when the test ends, even if it failed: the list is forgotten, the change is abandoned once its run
// has finished (Build still lists it, as abandoned), and the agent is kept, paused, for the next walk. Setup and tidying
// share the fixture's budget, so if setup runs out of time, the next walk's sweep tidies what it left.

import { test as base, expect, type APIRequestContext, type Page } from "@playwright/test";
import { catalog, listTool, me, openFilters, recordPath, signIn, type TypeInfo } from "./helpers";

const SEPIA = { "X-Sepia": "1" };
const PASSWORD = () => process.env.E2E_PASSWORD ?? "";

/** The list, agent and change made for the walk, and what each shows, so the walk can tell its page loaded. */
export type Made = {
  list?: { id: number; title: string; type: string };
  agent?: { id: string; task: string };
  change?: { name: string; goal: string };
};

const LIST = "Checked by e2e";
const AGENT = { id: "e2e_checked", task: "Look for records that need a person, and open work with the evidence." };
const GOAL = "Checked by the browser tests: what the model could add next.";

const json = async (r: Promise<import("@playwright/test").APIResponse>) => (await r).json().catch(() => ({}));

/** Waits for a change's run, such as profiling its sources, to finish, so it can be abandoned without leaving rows. A
 * read that fails says nothing about the run, so it counts as not finished yet. */
async function settled(request: APIRequestContext, name: string) {
  const path = `/api/manager/onboardings/${encodeURIComponent(name)}`;
  await expect
    .poll(async () => {
      const reply = await request.get(path).catch(() => undefined);
      // A change that's gone has nothing left to wait for.
      if (reply?.status() === 404) return true;
      if (!reply?.ok()) return false;
      // The engine answers most refusals with 200 and an `error`, which says nothing about the run.
      const change = await reply.json().catch(() => undefined);
      return Boolean(change) && !change.error && (!change.run || Boolean(change.run.finished_at));
    }, { timeout: 300_000, intervals: [2_000] })
    .toBe(true);
}

/** Abandons a change once its run has finished. Build still lists it, as abandoned. One that's gone is done already. */
async function abandon(request: APIRequestContext, name: string) {
  await settled(request, name);
  const reply = await request.post(`/api/manager/onboardings/${encodeURIComponent(name)}`, { headers: SEPIA, data: { do: "abandon" } });
  if (reply.status() === 404) return;
  await answered(Promise.resolve(reply), `abandon ${name}`);
}

/** Throws unless a reply is a success without an `error`, so a tidying step that didn't happen says so. */
async function answered(reply: Promise<import("@playwright/test").APIResponse>, what: string) {
  const r = await reply;
  const body = await r.json().catch(() => ({}));
  if (!r.ok() || body.error) throw new Error(`Couldn't ${what}: ${r.status()} ${JSON.stringify(body).slice(0, 200)}`);
}

/** Takes away what an earlier walk left, if it stopped before it could: its list, and its open changes whose run
 * has finished. One still running is left for a later sweep, rather than waited on out of this walk's budget. */
async function sweep(request: APIRequestContext) {
  const lists = await json(request.post("/tools/lists", { headers: SEPIA, data: {} }));
  for (const list of lists.lists ?? []) {
    if (list.mine && list.title === LIST) await answered(request.post("/tools/forget", { headers: SEPIA, data: { list: list.id } }), `forget an earlier walk's list ${list.id}`);
  }
  const model = await json(request.get("/api/manager/ontology"));
  for (const change of model.onboardings ?? []) {
    if (change.goal !== GOAL || ["abandoned", "published"].includes(change.state)) continue;
    const now = await json(request.get(`/api/manager/onboardings/${encodeURIComponent(change.name)}`));
    if (!now.error && (!now.run || now.run.finished_at)) await abandon(request, change.name);
  }
}

/**
 * Makes what the pages one click in need, so they're checked on a fresh store too: a kept list, an agent, and a change
 * to the model, each noted in `made` as soon as it exists, so it's tidied even if a later step throws. A
 * conversation with the copilot needs a model, which the samples haven't got, so the panel is checked without one.
 */
async function prepare(request: APIRequestContext, made: Made) {
  // Home's starter board is made on the first visit, which takes a while on a large sample, so it's made here first.
  await request.get("/api/dashboards/home", { timeout: 180_000 });
  const mine = await json(request.get("/api/me"));
  const agent = await json(
    request.post("/api/agents", {
      headers: SEPIA,
      data: { id: AGENT.id, task: AGENT.task, level: mine.level, compartments: mine.compartments, trigger: { goal: true, every_minutes: 1440, most_per_day: 1 } },
    }),
  );
  if ((agent.made || agent.error === "taken") && (await request.get(`/api/agents/${AGENT.id}`)).ok()) {
    made.agent = AGENT;
    // It's there to be looked at, not to work, so it's paused.
    await request.post(`/api/agents/${AGENT.id}`, { headers: SEPIA, data: { enabled: false } });
  }
  const change = await json(request.post("/api/manager/onboardings", { headers: SEPIA, data: { grow: GOAL } }));
  if (change.name) made.change = { name: change.name, goal: GOAL };
  // A kept list, to check a list opened by its id, its menu and its share dialog.
  const first = (mine.catalog?.types ?? [])[0];
  if (first) {
    const kept = await json(request.post("/tools/keep", { headers: SEPIA, data: { title: LIST, query: { type: first.name } } }));
    if (kept.id) made.list = { id: kept.id, title: LIST, type: first.name };
  }
}

/** Takes away what `prepare` made that shouldn't build up from run to run: the list, and the change, abandoned. Each
 * step runs even if the one before it failed. */
async function tidy(request: APIRequestContext, made: Made) {
  const steps = [
    async () => made.change && (await abandon(request, made.change.name)),
    async () => made.list && (await answered(request.post("/tools/forget", { headers: SEPIA, data: { list: made.list.id } }), `forget list ${made.list.id}`)),
  ];
  const failed: string[] = [];
  for (const step of steps) await step().catch((error) => failed.push(String(error)));
  if (failed.length) throw new Error(`Tidying after the walk failed: ${failed.join("; ")}`);
}

/** The checks' own test, with what the walk needs made before and taken away after, whatever happens in between. The
 * fixture has a budget of its own, since making Home's first board and abandoning a change take minutes on a large
 * sample, longer than a test's usual time. */
export const test = base.extend<{ made: Made }>({
  made: [
    async ({ playwright, baseURL }, use) => {
      const request = await playwright.request.newContext({ baseURL });
      const made: Made = {};
      let first: unknown;
      try {
        const signed = await request.post("/api/sign-in", { data: { name: "e2e", password: PASSWORD() }, headers: { "X-Sepia": "1" } });
        expect(signed.ok(), "sign in as e2e, with E2E_PASSWORD").toBeTruthy();
        await sweep(request);
        await prepare(request, made);
        await use(made);
      } catch (error) {
        first = error;
      }
      // Tidying always runs, and if the test already failed, that failure is the one reported, with tidying's after it.
      try {
        await tidy(request, made);
      } catch (error) {
        first = first ?? error;
        if (first !== error) console.log(`[${base.info().project.name}] ${String(error)}`);
      } finally {
        await request.post("/api/sign-out", { headers: SEPIA, data: {} }).catch(() => undefined);
        await request.dispose().catch(() => undefined);
      }
      if (first) throw first;
    },
    { timeout: 900_000 },
  ],
});

/** Notes a page that wasn't checked, and why, in the report and in the run's output, so a skip is never silent. */
export function notChecked(page: string, why: string) {
  const description = `${page}: ${why}`;
  base.info().annotations.push({ type: "not checked", description });
  console.log(`[${base.info().project.name}] not checked: ${description}`);
}

type View = { path: string; shows?: string; rows?: boolean; expected?: RegExp; landmark?: string };

/**
 * Every screen a person reaches from the rail, and the pages one click further in, found from the model and what was
 * made for the walk, so the checks work on any sample. A page the walk made says what it shows, so the walk can tell
 * it loaded rather than failed.
 */
async function screens(page: Page, made: Made): Promise<View[]> {
  const request = page.request;
  const types = await catalog(page);
  const views: View[] = ["/", "/decisions", "/decisions/decided", "/explore"].map((path) => ({ path }));
  // Each of these shows only once the page has read what it shows, so a page that was refused or failed can't pass:
  // the model and data tabs (a refusal shows none), the agents or the empty state, a page that marks itself loaded,
  // and Settings' first section.
  const tabs = 'nav[aria-label="Build"]';
  views.push(
    { path: "/build", landmark: "[data-sources]" },
    { path: "/build/model", landmark: '[aria-label="Types"]' },
    { path: "/build/apps", landmark: ".bento" },
    { path: "/build/changes", landmark: tabs },
    { path: "/build/data", landmark: "[data-sources]" },
    { path: "/build/uploads", landmark: "[data-uploads]" },
    { path: "/build/agents", landmark: ".setup-board, .card.rows" },
    { path: "/build/studio", landmark: '[data-job="reranking"]' },
    { path: "/build/studio?setup=machine", landmark: 'aside[data-setup-sheet]' },
    // Prompting a change is a dialog over Ontology's Changes, and its old address opens it there.
    { path: "/build/grow", landmark: '[data-sheet="describe-change"]' },
    { path: "/build/connect", landmark: "[data-loaded]" },
    { path: "/build/systems", landmark: "[data-loaded]" },
    { path: "/build/systems/mail", landmark: "[data-loaded]" },
    { path: "/settings", landmark: 'h2:text-is("My connected accounts")' },
    { path: "/settings?tab=access", landmark: '[aria-label="People and accounts"]' },
    { path: "/settings?tab=routing", landmark: '[aria-label="Signal routing"]' },
    { path: "/settings?tab=spend", landmark: ".settings-cap-input" },
    { path: "/settings?tab=channels", landmark: ".setup-board" },
    { path: "/settings?tab=channels&setup=slack", landmark: 'aside[data-setup-sheet="slack"]' },
  );
  // Making an agent says to add a model first, which is true on the samples: they have none.
  views.push({ path: "/build/agents/new", expected: /^Add an AI model in Settings/ });
  const type = types.find((t) => t.members.some((m) => m.kind === "link" && types.some((x) => x.name === m.to))) ?? types[0];
  if (type) {
    views.push({ path: `/decisions/signals/${type.name}` }, { path: `/build/data/quarantine/${type.name}`, landmark: "[data-loaded]" });
    const first = (await (await request.post("/tools/query", { headers: SEPIA, data: { type: type.name, limit: 1 } })).json().catch(() => ({}))).records?.[0];
    const object: string | undefined = first?.object;
    // The list shows its rows whenever its type has a record, so a list that failed can't pass for one.
    views.push({ path: `/explore/${type.name}`, rows: Boolean(object) });
    // A record's page shows its title, so a page that failed to load can't pass for it.
    const title = typeof first?.title === "string" ? first.title : first?.title?.untrusted_text;
    if (object) {
      // A record gone from its source, or whose newer data failed a check, says so as a problem: true of the record.
      const stale = /^(Removed from source|Latest update failed validation)/;
      views.push({ path: recordPath(object), shows: typeof title === "string" && title ? title : undefined, expected: stale });
      // Its export as a PDF, which says whose view it is once it's read.
      views.push({ path: `${recordPath(object)}?report`, landmark: "[data-loaded] [data-whose]" });
      const link = type.members.find((m) => m.kind === "link" && types.some((x) => x.name === m.to));
      if (link) views.push({ path: `${recordPath(object)}/${link.name}` });
      else notChecked("the records one record links to", `${type.name} links to no type this person can read`);
    } else notChecked("a record, the records it links to, and the graph from it", `${type.name} has no records this person can read`);
  } else notChecked("a list, its signals, its quarantine, a record and the graph", "this person can read no type");
  // Sepia's own types list and open like a model's, so each one's list, and the dossier of its first record, is checked
  // too, for each the person may read.
  for (const own of ((await me(request)).catalog.types as TypeInfo[]).filter((t) => t.builtin)) {
    const record = (await (await request.post("/tools/query", { headers: SEPIA, data: { type: own.name, limit: 1 } })).json().catch(() => ({}))).records?.[0];
    views.push({ path: `/explore/${own.name}`, rows: Boolean(record?.object) });
    if (record?.object) views.push({ path: recordPath(record.object) });
    else notChecked(`a dossier of Sepia's own ${own.name}`, "there's none on this sample");
  }
  const listPath = (list: NonNullable<Made["list"]>) => `/explore/${list.type}?q=${encodeURIComponent(JSON.stringify({ list: list.id }))}`;
  if (made.list) views.push({ path: listPath(made.list), shows: made.list.title });
  else notChecked("a kept list", "one couldn't be kept");
  if (made.agent) views.push({ path: `/build/agents/${made.agent.id}`, shows: made.agent.task });
  else notChecked("an agent's page", "one couldn't be made");
  if (made.change) views.push({ path: `/build/changes/${encodeURIComponent(made.change.name)}`, shows: made.change.goal });
  else notChecked("a change to the model", "one couldn't be started");
  return views;
}

/**
 * What floats over a screen once something is clicked: the column picker, a filter, following a link and the bar for
 * picked records on any list, the form for an action on picked records where a type has one, the side sheet over a
 * list, and where its record has actions, the menu Act opens and an action's form. Each opens one and leaves it open to
 * be checked.
 */
type Overlay = { name: string; path: string; open: () => Promise<void>; acts?: boolean };

function overlays(page: Page, types: TypeInfo[], made: Made): Overlay[] {
  const out: Overlay[] = [];
  // The copilot and search open over any screen.
  out.push({
    name: "the copilot panel",
    path: "/",
    open: async () => {
      await page.keyboard.press("Control+j");
      await expect(page.getByRole("complementary", { name: "Copilot" })).toBeVisible();
    },
  });
  out.push({
    name: "the copilot's earlier conversations",
    path: "/",
    open: async () => {
      await page.keyboard.press("Control+j");
      await page.getByRole("complementary", { name: "Copilot" }).getByRole("button", { name: "Earlier conversations" }).click();
      await expect(page.getByRole("navigation", { name: "Earlier conversations" })).toBeVisible();
    },
  });
  if (types[0]) {
    out.push({
      name: "search from anywhere",
      path: "/",
      open: async () => {
        await page.keyboard.press("Control+k");
        // Ctrl+K opens search's window with the cursor in it, and what's found is listed under the question.
        await expect(page.getByRole("banner").getByRole("combobox", { name: "Search" })).toBeFocused();
        await page.getByRole("banner").getByRole("combobox", { name: "Search" }).fill(types[0].name.slice(0, 3));
        await expect(page.getByRole("listbox", { name: "Found" }).getByRole("option").first()).toBeVisible();
      },
    });
  }
  const pick = async () => {
    await page.getByRole("checkbox", { name: "Select", exact: true }).first().click();
    await expect(page.locator(".selection-bar")).toBeVisible();
  };
  const type = types[0];
  if (type) {
    out.push({
      name: "the column picker",
      path: `/explore/${type.name}`,
      open: async () => {
        await listTool(page, "Columns");
        await expect(page.locator(".ui-panel .column-groups")).toBeVisible();
      },
    });
    out.push({
      name: "a filter",
      path: `/explore/${type.name}`,
      open: async () => {
        await openFilters(page);
        await page.locator(".ex-rail").getByRole("button", { name: "Condition" }).click();
        await expect(page.getByRole("textbox", { name: "Find a field" })).toBeVisible();
      },
    });
    out.push({
      name: "following a link",
      path: `/explore/${type.name}`,
      open: async () => {
        await listTool(page, "Follow link");
        await expect(page.locator(".follow-links")).toBeVisible();
      },
    });
    if (!type.builtin) {
      out.push({
        name: "keeping a list",
        path: `/explore/${type.name}`,
        open: async () => {
          await page.getByRole("button", { name: "Save list", exact: true }).click();
          await expect(page.getByRole("textbox", { name: "List name" })).toBeVisible();
        },
      });
      out.push({
        name: "a list's graph",
        path: `/explore/${type.name}`,
        open: async () => {
          await listTool(page, "Graph");
          await expect(page.getByRole("dialog").locator(".graph-node.focus")).toHaveCount(1);
        },
      });
    }
    out.push({ name: "the bar for records picked from a list", path: `/explore/${type.name}`, open: pick });
  } else notChecked("the overlays on a list", "this person can read no type");
  // The form opens from an action the bar offers, which is one that acts on records.
  const acting = types.find((t) => (t.actions ?? []).some((a) => a.target !== "none"));
  if (acting) {
    out.push({
      name: "the form for an action on picked records",
      path: `/explore/${acting.name}`,
      acts: true,
      open: async () => {
        await pick();
        await page.locator(".selection-bar").getByRole("button", { name: "Act" }).click();
        await page.getByRole("menu", { name: "Act" }).getByRole("menuitem").first().click();
        await expect(page.locator("form.action-form.bulk")).toBeVisible();
      },
    });
  } else notChecked("the form for an action on picked records", "no type this person can read has an action on its records");
  // The side sheet, opened from a list, and where its record has actions, the menu Act opens and an action's form.
  if (type) {
    const sheet = async () => {
      await page.locator("table.data tbody tr").first().locator("td").nth(1).click({ position: { x: 4, y: 4 } });
      await expect(page.locator("aside.sheet h2")).not.toHaveText(/Loading/);
    };
    out.push({ name: "the side sheet over a list", path: `/explore/${type.name}`, open: sheet });
    if (acting) {
      out.push({
        name: "the actions on a record in the side sheet",
        path: `/explore/${acting.name}`,
        acts: true,
        open: async () => {
          await sheet();
          await page.locator("aside.sheet").getByRole("button", { name: "Act" }).click();
          await expect(page.getByRole("menu", { name: "Act" })).toBeVisible();
        },
      });
      out.push({
        name: "the form for an action in the side sheet",
        path: `/explore/${acting.name}`,
        acts: true,
        open: async () => {
          // A record with an action allowed on it now, since the first in the list may have none, such as a paid
          // invoice on unseen, whose only action is a reminder.
          const headers = { "X-Sepia": "1" };
          const listed = await (await page.request.post("/tools/query", { headers, data: { type: acting.name, limit: 50, fields: [] } })).json();
          let allowed: string | undefined;
          for (const record of listed.records ?? []) {
            const read = await (await page.request.post("/tools/read", { headers, data: { object: record.object, parts: ["actions"] } })).json();
            if ((read.actions?.actions ?? []).some((a: { allowed_now?: unknown; in_progress?: unknown }) => a.allowed_now !== false && !a.in_progress)) {
              allowed = record.object;
              break;
            }
          }
          if (allowed) {
            await page.goto(`/explore?open=${allowed}`);
            await expect(page.locator("aside.sheet h2")).not.toHaveText(/Loading/);
          } else {
            await sheet();
          }
          await page.locator("aside.sheet").getByRole("button", { name: "Act" }).click();
          await page.getByRole("menu", { name: "Act" }).locator("[role=menuitem]:not([data-disabled])").first().click();
          await expect(page.locator("aside.sheet form.action-form")).toBeVisible();
        },
      });
    } else notChecked("the actions on a record in the side sheet", "no type this person can read has an action on its records");
  }
  if (made.list) {
    const path = `/explore/${made.list.type}?q=${encodeURIComponent(JSON.stringify({ list: made.list.id }))}`;
    out.push({
      name: "a list's menu",
      path,
      open: async () => {
        await page.getByRole("button", { name: "More", exact: true }).click();
        await expect(page.getByRole("menu")).toBeVisible();
      },
    });
    out.push({
      name: "the dialog that shares a list",
      path,
      open: async () => {
        await page.getByRole("button", { name: "Share", exact: true }).click();
        await expect(page.getByRole("dialog")).toBeVisible();
      },
    });
  } else notChecked("a list's menu and its share dialog", "a list couldn't be kept");
  return out;
}

/** Waits for a screen to settle: its reads answered and its loading shapes gone. */
async function settle(page: Page) {
  await page.waitForLoadState("networkidle", { timeout: 120_000 });
  await expect(page.locator(".skeleton")).toHaveCount(0, { timeout: 30_000 }).catch(() => undefined);
}

/** A screen that failed shows one of these instead of itself, and would pass every check, so none may show: a failure's
 * heading, the two texts the app uses when Sepia can't be reached or its reply can't be read, and a read's problem
 * under the screen's usual heading. A view whose problem is true of the sample, not a failure, names it in `expected`. */
async function loaded(page: Page, where: string, expected?: RegExp) {
  for (const failed of ["Nothing here", "Sepia can't be reached"]) {
    await expect(page.getByRole("heading", { name: failed, exact: true }), `${where} loaded, and isn't "${failed}"`).toHaveCount(0);
  }
  for (const text of ["Sepia can't be reached right now.", "Sepia's reply couldn't be read."]) {
    await expect(page.getByText(text), `${where} reached Sepia`).toHaveCount(0);
  }
  const problems = (await page.locator("main .problem").allInnerTexts()).filter((p) => !expected?.test(p.trim()));
  expect(problems, `${where} read what it shows without a problem`).toEqual([]);
}

/**
 * Opens each screen, then each overlay, then the sign-in page signed out, and runs `check` on what's there. No screen
 * may show a failure's heading, a page with something of its own to show (a record, or what the walk made) has to show
 * it, and each overlay has to show its own panel, so a page or overlay that failed can't pass.
 */
export async function everyView(page: Page, made: Made, check: () => Promise<string[]>, part: Part = "all"): Promise<string[]> {
  base.setTimeout(900_000);
  const found: string[] = [];
  if (part === "actions") {
    // Only what needs a record's actions, for a sample the others can't show it on.
    for (const overlay of overlays(page, await catalog(page), made).filter((o) => o.acts)) await checkOverlay(page, overlay, check, found);
    return found;
  }
  for (const view of await screens(page, made)) {
    await page.goto(view.path);
    await settle(page);
    await loaded(page, view.path, view.expected);
    if (view.shows) await expect(page.getByText(view.shows, { exact: false }).filter({ visible: true }).first(), `${view.path} shows what it is`).toBeVisible();
    if (view.rows) await expect(page.locator("table.data tbody tr").first(), `${view.path} shows its records`).toBeVisible();
    if (view.landmark) await expect(page.locator(view.landmark).first(), `${view.path} shows what it's for`).toBeVisible();
    for (const p of await check()) found.push(`${view.path}: ${p}`);
  }
  for (const overlay of overlays(page, await catalog(page), made)) await checkOverlay(page, overlay, check, found);
  // The sign-in page, as someone who isn't signed in sees it.
  await page.context().clearCookies();
  await page.goto("/");
  await expect(page.getByRole("button", { name: "Sign in" })).toBeVisible();
  for (const p of await check()) found.push(`signed out, /: ${p}`);
  await signIn(page);
  return found;
}

/** Which of the walk to take: all of it, or only the overlays that need a record's actions. */
export type Part = "all" | "actions";

async function checkOverlay(page: Page, overlay: Overlay, check: () => Promise<string[]>, found: string[]) {
  await page.goto(overlay.path);
  await settle(page);
  await loaded(page, overlay.path);
  await overlay.open();
  // An overlay grows in as it opens, so it's measured only once every animation that ends has finished.
  await page.evaluate(() => Promise.all(document.getAnimations().filter((a) => a.effect?.getTiming().iterations !== Infinity).map((a) => a.finished.catch(() => undefined))));
  for (const p of await check()) found.push(`${overlay.path}, with ${overlay.name} open: ${p}`);
}
