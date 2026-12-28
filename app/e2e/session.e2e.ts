// Who's signed in, as the app holds it: a store that doesn't answer asks the person to try again rather than to sign
// in, and the next person to sign in never sees the last one's name, rail or types, even if reading them fails.

import { expect, test, type Page, type Route } from "@playwright/test";
import { catalog, makeClerk, recordPath, signIn } from "./helpers";

const unavailable = (route: Route) =>
  route.fulfill({ status: 503, contentType: "application/json", body: JSON.stringify({ error: "store_unavailable", message: "Sepia can't reach its store just now.", fix: "Try again in a minute." }) });

/** The rail's links, once the frame is drawn: the spaces, then Settings for someone who may manage the workspace.
 * Everyone's own account is the menu at the bar's end. */
async function railNames(page: Page) {
  const rail = page.getByRole("navigation", { name: "Spaces" });
  await expect(page.getByRole("banner").getByRole("button", { name: "Your account" })).toBeVisible();
  return rail.getByRole("link").evaluateAll((links) => links.map((l) => l.getAttribute("aria-label")?.split(",")[0]));
}

test("a store that doesn't answer asks a signed-in person to try again, not to sign in", async ({ page }) => {
  await signIn(page);
  await page.route("**/api/me", unavailable);
  await page.goto("/");
  await expect(page.getByRole("heading", { name: "Sepia can't be reached" })).toBeVisible();
  await expect(page.getByRole("button", { name: "Sign in" })).toHaveCount(0);
  await page.unroute("**/api/me");
  await page.getByRole("button", { name: "Try again" }).click();
  expect(await railNames(page)).toContain("Build");
});

test("after one person signs out, the next never sees them, even when reading who's signed in fails", async ({ page }) => {
  await signIn(page);
  await makeClerk(page.request);
  await page.goto("/settings?tab=me");
  expect(await railNames(page)).toContain("Build");
  await page.getByRole("button", { name: "Sign out" }).click();
  await expect(page.getByRole("button", { name: "Sign in" })).toBeVisible();

  // The clerk signs in on Settings, the one screen that names who's signed in, and the first read of who they are
  // fails. Shown the last answer instead, it would say "Signed in as e2e".
  await page.evaluate(() => {
    window.history.pushState(null, "", "/settings?tab=me");
    window.dispatchEvent(new PopStateEvent("popstate"));
  });
  await page.route("**/api/me", unavailable);
  await page.getByRole("textbox", { name: "Username" }).fill("e2e_clerk");
  await page.getByLabel("Password").fill(process.env.E2E_PASSWORD ?? "");
  await page.getByRole("button", { name: "Sign in" }).click();
  await expect(page.getByRole("heading", { name: "Sepia can't be reached" })).toBeVisible();
  await expect(page.getByRole("navigation", { name: "Spaces" })).toHaveCount(0);
  await expect(page.getByText("Signed in as e2e", { exact: true })).toHaveCount(0);
  await expect(page).toHaveURL(/\/settings\?tab=me$/);

  // Once it answers, it's the clerk's own rail.
  await page.unroute("**/api/me");
  await page.getByRole("button", { name: "Try again" }).click();
  expect(await railNames(page)).toEqual(["Home", "Decisions", "Explore"]);
  await expect(page.getByText("Signed in as e2e_clerk", { exact: true })).toBeVisible();
});

test("when another tab signs in as someone else, this one follows as soon as it's looked at again", async ({ page }) => {
  await signIn(page);
  await makeClerk(page.request);
  await page.goto("/settings?tab=me");
  expect(await railNames(page)).toContain("Build");
  await expect(page.getByText("Signed in as e2e", { exact: true })).toBeVisible();
  // Another tab shares this one's cookies, so signing in there signs this tab in as the clerk too.
  const other = await page.context().newPage();
  await signIn(other, "e2e_clerk");
  await other.close();
  await page.evaluate(() => window.dispatchEvent(new Event("focus")));
  await expect(page.getByText("Signed in as e2e_clerk", { exact: true })).toBeVisible();
  expect(await railNames(page)).toEqual(["Home", "Decisions", "Explore"]);
});

// What screens read is kept, so moving back to one shows it at once. It's kept only for whoever is signed in:
// a marked answer read for the first person must never be drawn for the next, not even for one frame. The marker is
// put into the first person's own replies, so it can only reach the screen from what was kept.
const MARKER = "kept-for-the-last-person";

/** Puts the marker in place of every record's title in the replies of reads and lists, until `unmark`. */
async function mark(page: Page) {
  const marked = async (route: Route) => {
    const response = await route.fetch();
    const body = await response.json();
    if (body?.identity) body.identity.title = MARKER;
    for (const record of body?.records ?? []) record.title = MARKER;
    await route.fulfill({ response, json: body });
  };
  await page.route("**/tools/read", marked);
  await page.route("**/tools/query", marked);
  // A read still on its way when the marking stops is let through as it is.
  return () => page.unrouteAll({ behavior: "ignoreErrors" });
}

/** Notes whether the marker is ever in the page, from now on, as each change is made and before it's painted. */
async function watch(page: Page) {
  await page.evaluate((marker) => {
    const w = window as unknown as { markerSeen: boolean };
    w.markerSeen = document.body.textContent?.includes(marker) ?? false;
    new MutationObserver(() => {
      if (document.body.textContent?.includes(marker)) w.markerSeen = true;
    }).observe(document.body, { subtree: true, childList: true, characterData: true });
  }, MARKER);
}

const markerSeen = (page: Page) => page.evaluate(() => (window as unknown as { markerSeen: boolean }).markerSeen);

/** Moves to `path` inside the app, as a link does, so what the app keeps stays kept. */
const go = (page: Page, path: string) =>
  page.evaluate((to) => {
    window.history.pushState(null, "", to);
    window.dispatchEvent(new PopStateEvent("popstate"));
  }, path);

/** A record of a type the clerk's role may explore, and its list. */
async function aRecord(page: Page): Promise<{ type: string; object: string }> {
  const types = await catalog(page);
  for (const type of types) {
    const found = await (await page.request.post("/tools/query", { headers: { "X-Sepia": "1" }, data: { type: type.name, limit: 1, fields: [] } })).json();
    const object = found.records?.[0]?.object;
    if (object) return { type: type.name, object };
  }
  throw new Error("The sample has no records to read.");
}

/** Reads a record's dossier and its type's list as the person signed in now, with the marker in what's kept. */
async function readMarked(page: Page, record: { type: string; object: string }) {
  const unmark = await mark(page);
  await page.goto(recordPath(record.object));
  // A busy server, as when every browser test runs at once, can take a while to read the first dossier.
  await expect(page.locator(`[data-dossier="${record.object}"]`).getByText(MARKER).first()).toBeVisible({ timeout: 60_000 });
  await go(page, `/explore/${encodeURIComponent(record.type)}`);
  await expect(page.locator("table.data tbody").getByText(MARKER).first()).toBeVisible();
  await unmark();
}

/** Opens the record's dossier and its list as whoever is signed in now, until each has its answer. */
async function readAgain(page: Page, record: { type: string; object: string }) {
  await go(page, recordPath(record.object));
  await expect(page.locator(`[data-dossier="${record.object}"], [data-dossier-missing="${record.object}"]`)).toBeVisible();
  await go(page, `/explore/${encodeURIComponent(record.type)}`);
  await expect(page.locator("main h1").first()).toBeVisible();
  await expect(page.locator("main .loading")).toHaveCount(0);
}

test("after sign-out, nothing read for the last person shows for the next, not even for a frame", async ({ page }) => {
  await signIn(page);
  await makeClerk(page.request);
  const record = await aRecord(page);
  await readMarked(page, record);

  await go(page, "/settings?tab=me");
  await expect(page.getByText("Signed in as e2e", { exact: true })).toBeVisible();
  await watch(page);
  expect(await markerSeen(page)).toBe(false);
  await page.getByRole("button", { name: "Sign out" }).click();
  await expect(page.getByRole("button", { name: "Sign in" })).toBeVisible();

  // The clerk signs in where the dossier was, in the same page, so anything kept would show the moment they're in.
  await go(page, recordPath(record.object));
  await page.getByRole("textbox", { name: "Username" }).fill("e2e_clerk");
  await page.getByLabel("Password").fill(process.env.E2E_PASSWORD ?? "");
  await page.getByRole("button", { name: "Sign in" }).click();
  await readAgain(page, record);
  expect(await railNames(page)).toEqual(["Home", "Decisions", "Explore"]);
  expect(await markerSeen(page)).toBe(false);
});

test("after another tab signs in as someone else, nothing read for the first person shows, not even for a frame", async ({ page }) => {
  await signIn(page);
  await makeClerk(page.request);
  const record = await aRecord(page);
  await readMarked(page, record);

  await go(page, "/settings?tab=me");
  await expect(page.getByText("Signed in as e2e", { exact: true })).toBeVisible();
  await watch(page);
  const other = await page.context().newPage();
  await signIn(other, "e2e_clerk");
  await other.close();
  await page.evaluate(() => window.dispatchEvent(new Event("focus")));
  await expect(page.getByText("Signed in as e2e_clerk", { exact: true })).toBeVisible();
  await readAgain(page, record);
  expect(await markerSeen(page)).toBe(false);
});
