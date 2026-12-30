// Build's Sources: a tile signs in first, the login is checked, sealed and never shown again, then what to read appears.
// Someone who isn't cleared for everything can't connect, through the API either.

import { expect, test, type APIRequestContext } from "@playwright/test";
import { abandon, me, signIn } from "./helpers";

const SEPIA = { "X-Sepia": "1" };
const shots = process.env.E2E_SHOTS;
const PASSWORD = () => process.env.E2E_PASSWORD ?? "";

/** The samples' ERP, as samples.sh serves it: a login typed in the sheet here, whose password must never come back. */
const ERP = { host: process.env.E2E_ERP_HOST ?? "127.0.0.1:55441", user: "erp", password: "erp-dev" };

/** Someone whose role gives them Build, at the model's second level, so a source isn't theirs to add. */
async function makeLowerDataManager(request: APIRequestContext) {
  const levels: string[] = (await me(request)).levels;
  const change = (body: Record<string, unknown>) => request.post("/api/settings", { headers: SEPIA, data: body }).then((r) => r.json());
  await change({ do: "add_role", id: "e2e_modeller", name: "Modeller", spaces: ["decisions", "explore", "build"] });
  await change({ do: "add_person", id: "e2e_modeller", level: levels[Math.min(1, levels.length - 1)], compartments: [], password: PASSWORD() });
  const given = await change({ do: "change_account", id: "e2e_modeller", role: "e2e_modeller", password: PASSWORD() });
  expect(given.changed, JSON.stringify(given)).toBe("e2e_modeller");
}

test("the board connects a system with a login that's sealed and never shown again", async ({ page, browser, baseURL }, info) => {
  test.setTimeout(240_000);
  await signIn(page);
  await makeLowerDataManager(page.request);
  await page.setViewportSize({ width: 1440, height: 900 });

  // Build's tabs with Sources on, and the board: logos and names of the live systems, and the ones to come.
  await page.goto("/build/connect");
  const board = page.locator("[data-sources]");
  await expect(board).toBeVisible();
  const tabs = page.getByRole("navigation", { name: "Build" });
  await expect(tabs.getByRole("link")).toHaveText([/^Data/, /^Ontology/, /^Apps/, /^Agents/]);
  await expect(tabs.locator('[aria-current="page"]')).toHaveAttribute("data-nav", "data");
  for (const live of ["postgres", "mysql", "sqlserver", "stripe", "salesforce", "hubspot", "files", "rest", "opensanctions", "s3", "webdav", "sftp", "google_drive", "onedrive", "sheets", "excel", "mailbox", "gmail", "m365", "webhook"]) await expect(board.locator(`[data-tile="${live}"]`)).toHaveAttribute("data-state", "live");
  // Chat channels and SSO sign-in are Settings', so they have no tiles here.
  for (const gone of ["slack", "teams", "discord", "email", "workos", "okta", "entra"]) await expect(page.locator(`[data-tile="${gone}"]`)).toHaveCount(0);
  await page.getByRole("combobox", { name: "Kinds of system" }).click();
  await expect(page.getByRole("option")).toHaveText(["All kinds", "CRM", "Billing", "Finance", "ERP", "Warehouses", "Databases", "Files", "Mail", "Services", "Backups"]);
  await page.keyboard.press("Escape");
  await expect(board.locator('[data-tile="sap"]')).toHaveAttribute("data-state", "soon");
  // A tile says it's connected when a live source reads it: its connector, and for OpenSanctions, its ready table.
  const live = (await (await page.request.post("/tools/sources", { headers: SEPIA, data: {} })).json()).sources as { connector: string; tables: { table: string | null }[] }[];
  const sanctions = (s: (typeof live)[number]) => s.tables.some((t) => t.table === "sanctions.targets_simple");
  const lit: Record<string, boolean> = {
    postgres: live.some((s) => s.connector === "postgres"),
    files: live.some((s) => s.connector === "files" && !sanctions(s)),
    opensanctions: live.some((s) => s.connector === "files" && sanctions(s)),
  };
  for (const [tile, on] of Object.entries(lit)) {
    const t = board.locator(`[data-tile="${tile}"]`);
    if (on) await expect(t).toHaveAttribute("data-connected", "");
    else await expect(t).not.toHaveAttribute("data-connected", "");
  }
  if (shots) await page.screenshot({ path: `${shots}/connect-board-${info.project.name}.png`, fullPage: true });

  // Search and the kinds narrow the board.
  await page.getByLabel("Search systems").fill("stripe");
  await expect(board.locator("[data-tile]")).toHaveCount(1);
  await page.getByLabel("Search systems").fill("");
  await page.getByRole("combobox", { name: "Kinds of system" }).click();
  await page.getByRole("option", { name: "Databases" }).click();
  await expect(board.locator('[data-tile="salesforce"]')).toHaveCount(0);
  await expect(board.locator('[data-tile="postgres"]')).toBeVisible();
  await page.getByRole("combobox", { name: "Kinds of system" }).click();
  await page.getByRole("option", { name: "All kinds" }).click();

  // A system that's coming soon says so in a few words, and one that isn't on the board can be asked for.
  await board.locator('[data-tile="sap"]').click();
  await expect(page.locator('[data-sheet="sap"]')).toContainText("Coming soon.");
  await page.keyboard.press("Escape");
  await board.locator('[data-tile="other"]').click();
  const soon = page.locator('[data-sheet="other"]');
  await soon.getByLabel("Which system?").fill("SAP");
  await soon.getByRole("button", { name: "Ask for it" }).click();
  await expect(soon).toContainText("Asked");
  await page.keyboard.press("Escape");
  await expect(page).toHaveURL(/\/build\/data$/);

  // S3 and IMAP/JMAP sign in for Drive's file store and Email's mailbox: optional fields may be left empty, and
  // there's nothing to choose, since installing the app reads it. A login the store doesn't take says so,
  // and never what was typed.
  await board.locator('[data-tile="s3"]').click();
  const bucket = page.locator('[data-sheet="s3"]');
  for (const field of ["Address", "Bucket", "Folder", "Access key", "Secret key"]) await expect(bucket.getByLabel(field, { exact: true })).toBeVisible();
  await bucket.getByLabel("Address", { exact: true }).fill("127.0.0.1:9");
  await bucket.getByLabel("Bucket", { exact: true }).fill("e2e-bucket");
  await bucket.getByLabel("Access key", { exact: true }).fill("AKIAE2E");
  await expect(bucket.getByRole("button", { name: "Connect", exact: true })).toBeDisabled();
  await bucket.getByLabel("Secret key", { exact: true }).fill("secret-e2e-never-shown");
  if (shots) await page.screenshot({ path: `${shots}/connect-s3-${info.project.name}.png` });
  const tried = page.waitForResponse((r) => r.url().endsWith("/api/manager/sources/login"));
  await bucket.getByRole("button", { name: "Connect", exact: true }).click();
  expect(await (await tried).text()).not.toContain("e2e-never-shown");
  await expect(bucket.getByRole("alert")).toBeVisible({ timeout: 60_000 });
  expect(await page.locator("body").innerText()).not.toContain("e2e-never-shown");
  await page.keyboard.press("Escape");
  await expect(page).toHaveURL(/\/build\/data$/);

  // SFTP, beside the other file stores, from the connector registry: a NAS's host, folder, user and host key,
  // and its password. A host key that isn't one is refused before anything is sent, and the password is never shown.
  await board.locator('[data-tile="sftp"]').click();
  const nas = page.locator('[data-sheet="sftp"]');
  for (const field of ["Host", "Folder", "User", "Host key", "Password"]) await expect(nas.getByLabel(field, { exact: true })).toBeVisible();
  await nas.getByLabel("Host", { exact: true }).fill("nas.example.com");
  await nas.getByLabel("User", { exact: true }).fill("rosa");
  await nas.getByLabel("Host key", { exact: true }).fill("MD5:aa:bb");
  await nas.getByLabel("Password", { exact: true }).fill("nas-e2e-never-shown");
  if (shots) await page.screenshot({ path: `${shots}/connect-sftp-${info.project.name}.png` });
  const nasTried = page.waitForResponse((r) => r.url().endsWith("/api/manager/sources/login"));
  await nas.getByRole("button", { name: "Connect", exact: true }).click();
  expect(await (await nasTried).text()).not.toContain("e2e-never-shown");
  await expect(nas.getByRole("alert")).toContainText("Host key");
  expect(await page.locator("body").innerText()).not.toContain("e2e-never-shown");
  await page.keyboard.press("Escape");
  await expect(page).toHaveURL(/\/build\/data$/);

  // Stripe signs in for Subscriptions' billing system with a test key. A webhook signs in for an outside service that
  // actions call: its address, how calls are signed, and a token. An address that points inside, here a cloud's
  // metadata service, is refused before anything is sealed or sent, and the token is never shown.
  await board.locator('[data-tile="stripe"]').click();
  await expect(page.locator('[data-sheet="stripe"]').getByLabel("Test key", { exact: true })).toBeVisible();
  await page.keyboard.press("Escape");
  await board.locator('[data-tile="webhook"]').click();
  const hook = page.locator('[data-sheet="webhook"]');
  for (const field of ["Address", "Token"]) await expect(hook.getByLabel(field, { exact: true })).toBeVisible();
  await expect(hook.getByRole("radiogroup", { name: "Signing" }).getByRole("radio")).toHaveText(["Bearer token", "HMAC signature"]);
  await hook.getByLabel("Address", { exact: true }).fill("https://169.254.169.254/latest");
  await hook.getByRole("radiogroup", { name: "Signing" }).getByRole("radio", { name: "HMAC signature" }).click();
  await hook.getByLabel("Token", { exact: true }).fill("whk-e2e-never-shown");
  if (shots) await page.screenshot({ path: `${shots}/connect-webhook-${info.project.name}.png` });
  const hooked = page.waitForResponse((r) => r.url().endsWith("/api/manager/sources/login"));
  await hook.getByRole("button", { name: "Connect", exact: true }).click();
  expect(await (await hooked).text()).not.toContain("e2e-never-shown");
  await expect(hook.getByRole("alert")).toContainText("metadata service");
  expect(await page.locator("body").innerText()).not.toContain("e2e-never-shown");
  await page.keyboard.press("Escape");
  await expect(page).toHaveURL(/\/build\/data$/);

  // Screenshots wait for the sheet to finish sliding in, so the shot isn't half see-through.
  const settled = () => page.evaluate(() => Promise.all(document.getAnimations().filter((a) => a.effect?.getTiming().iterations !== Infinity).map((a) => a.finished)));

  // HubSpot signs in with a private app's token alone, which only ever goes to api.hubapi.com. MySQL and SQL Server sign
  // in as PostgreSQL does. A database host that's a cloud's metadata service is refused before anything is sealed or
  // sent, and the password is never shown.
  await board.locator('[data-tile="hubspot"]').click();
  const hubspot = page.locator('[data-sheet="hubspot"]');
  await expect(hubspot.getByLabel("Access token", { exact: true })).toBeVisible();
  await expect(hubspot.getByLabel("Address", { exact: true })).toHaveCount(0);
  if (shots) {
    await settled();
    await page.screenshot({ path: `${shots}/connect-hubspot-${info.project.name}.png` });
  }
  await page.keyboard.press("Escape");
  // Excel in OneDrive asks for the folder its files are in, and nothing is checked until it's given. Microsoft's app isn't
  // set here, so it takes a pasted token, and says what would let it sign in with Microsoft instead.
  for (const [tile, asked] of [["excel", ["Folder", "Drive ID"]]] as const) {
    await board.locator(`[data-tile="${tile}"]`).click();
    const kept = page.locator(`[data-sheet="${tile}"]`);
    await expect(kept).toContainText("SEPIA_KEY_MICROSOFT_CLIENT_ID");
    await expect(kept.getByRole("button", { name: "Sign in with Microsoft" })).toHaveCount(0);
    for (const field of [...asked, "Access token"]) await expect(kept.getByLabel(field, { exact: false }).first()).toBeVisible();
    await kept.getByLabel("Access token", { exact: true }).fill("sheet-e2e-never-shown");
    await expect(kept.getByRole("button", { name: "Connect", exact: true })).toBeDisabled();
    await kept.getByLabel(asked[0], { exact: true }).fill("prices");
    await expect(kept.getByRole("button", { name: "Connect", exact: true })).toBeEnabled();
    if (shots) {
      await settled();
      await page.screenshot({ path: `${shots}/connect-${tile}-${info.project.name}.png` });
    }
    expect(await page.locator("body").innerText()).not.toContain("e2e-never-shown");
    await page.keyboard.press("Escape");
    await expect(page).toHaveURL(/\/build\/data$/);
  }
  for (const db of ["mysql", "sqlserver"]) {
    await board.locator(`[data-tile="${db}"]`).click();
    const sheet = page.locator(`[data-sheet="${db}"]`);
    for (const field of ["Host", "Database", "User", "Password"]) await expect(sheet.getByLabel(field, { exact: true })).toBeVisible();
    await sheet.getByLabel("Host", { exact: true }).fill("169.254.169.254");
    await sheet.getByLabel("Database", { exact: true }).fill("shop");
    await sheet.getByLabel("User", { exact: true }).fill("reader");
    await sheet.getByLabel("Password", { exact: true }).fill("db-e2e-never-shown");
    const tried = page.waitForResponse((r) => r.url().endsWith("/api/manager/sources/login"));
    await sheet.getByRole("button", { name: "Connect", exact: true }).click();
    expect(await (await tried).text()).not.toContain("e2e-never-shown");
    await expect(sheet.getByRole("alert")).toContainText("metadata service");
    if (shots) await page.screenshot({ path: `${shots}/connect-${db}-${info.project.name}.png` });
    expect(await page.locator("body").innerText()).not.toContain("e2e-never-shown");
    await page.keyboard.press("Escape");
    await expect(page).toHaveURL(/\/build\/data$/);
  }

  // PostgreSQL: the sheet signs in and goes straight on. The login typed there is checked and sealed, and isn't shown
  // again.
  // Connected already, its tile's sheet holds its sources, and connects another from there.
  await board.locator('[data-tile="postgres"]').click();
  const sheet = page.locator('[data-sheet="postgres"]');
  if (lit.postgres) {
    await expect(sheet.locator('[data-part="source"]').first()).toBeVisible();
    await sheet.getByRole("button", { name: "Connect another" }).click();
  }
  await expect(sheet.getByRole("button", { name: "Connect", exact: true })).toBeDisabled();
  const database = info.project.name === "maritime" ? "maritime" : "unseen";
  await sheet.getByLabel("Host").fill(ERP.host);
  await sheet.getByLabel("Database").fill(database);
  await sheet.getByLabel("User").fill(ERP.user);
  await sheet.getByLabel("Password").fill(ERP.password);
  if (shots) await page.screenshot({ path: `${shots}/connect-sign-in-${info.project.name}.png` });
  const given = page.waitForResponse((r) => r.url().endsWith("/api/manager/sources/login"));
  await sheet.getByRole("button", { name: "Connect", exact: true }).click();
  const began = page.waitForResponse((r) => r.url().endsWith("/api/manager/onboardings") && r.request().method() === "POST", { timeout: 60_000 });
  const reply = await (await given).text();
  expect(reply).not.toContain(ERP.password);
  // One with a great many tables asks which to read first.
  if (JSON.parse(reply).names.length > 30) {
    await expect(sheet.locator('[data-signed="sealed"]')).toBeVisible();
    await expect(sheet.getByRole("checkbox").first()).toBeChecked();
    if (shots) await page.screenshot({ path: `${shots}/connect-signed-in-${info.project.name}.png` });
    await sheet.getByRole("button", { name: "Connect", exact: true }).click();
  }

  // It starts the change that reads it, and what's found shows in the same sheet, with the way to review it.
  const change = (await (await began).json()).name as string;
  await expect(sheet.getByLabel("Password")).toHaveCount(0);
  await expect(sheet.getByRole("link", { name: "Review the change" })).toHaveAttribute("href", `/build/changes/${change}`, { timeout: 90_000 });
  if (shots) await page.screenshot({ path: `${shots}/connect-found-${info.project.name}.png` });

  // Nothing shows the login: not the page, not the sources' lines, which only say it's sealed.
  expect(await page.locator("body").innerText()).not.toContain(ERP.password);
  const sources = await (await page.request.post("/tools/sources", { headers: SEPIA, data: {} })).text();
  expect(sources).not.toContain(ERP.password);
  expect(sources).toContain('"sealing":true');
  await abandon(page.request, change);

  // Someone who looks after the model but isn't cleared for everything is told Connect isn't theirs, as every Build tab
  // tells them, and the API refuses them too.
  const other = await browser.newContext({ baseURL, viewport: { width: 1440, height: 900 } });
  try {
    const view = await other.newPage();
    await signIn(view, "e2e_modeller");
    await view.goto("/build/connect");
    await expect(view.getByRole("heading", { name: "Access restricted" })).toBeVisible();
    await expect(view.locator("[data-tile]")).toHaveCount(0);
    if (shots) await view.screenshot({ path: `${shots}/connect-e2e_modeller-${info.project.name}.png`, fullPage: true });
    const login = { host: ERP.host, database, user: ERP.user, password: ERP.password };
    const refused = await (await view.request.post("/api/manager/sources/login", { headers: SEPIA, data: { name: "e2e_vault", connector: "postgres", login } })).json();
    expect(refused.error).toBe("not_a_data_manager");
    expect(JSON.stringify(refused)).not.toContain(ERP.password);
    const signing = await (await view.request.post("/api/manager/sources/sign-in", { headers: SEPIA, data: { name: "e2e_crm", connector: "salesforce", origin: baseURL } })).json();
    expect(signing.error).toBe("not_a_data_manager");
  } finally {
    await other.close();
  }
});

test("Google signs the person in itself, and its sheets are read straight away", async ({ page }, info) => {
  test.setTimeout(180_000);
  await signIn(page);
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto("/build/connect/sheets");
  const sheet = page.locator('[data-sheet="sheets"]');
  const button = sheet.getByRole("button", { name: "Sign in with Google" });
  await expect(button).toBeDisabled();
  await expect(sheet.getByLabel("Access token")).toHaveCount(0);
  await sheet.getByLabel("Folder ID").fill("gd_1");
  await expect(button).toBeEnabled();
  if (shots) await page.screenshot({ path: `${shots}/connect-google-${info.project.name}.png` });

  // To Google's stand-in, on another site as Google is, and back to the same sheet, signed in, with what there is to read.
  await button.click();
  await expect(page).toHaveURL(/^http:\/\/localhost:/);
  await page.getByRole("link", { name: "Allow" }).click();
  const review = sheet.getByRole("link", { name: "Review the change" });
  await expect(review).toBeVisible({ timeout: 90_000 });
  await expect(page).toHaveURL(/\/build\/connect\/sheets\?source=sheets$/);
  const change = (await review.getAttribute("href"))!.split("/").pop()!;
  if (shots) await page.screenshot({ path: `${shots}/connect-google-back-${info.project.name}.png` });
  const answer = await (await page.request.post("/tools/sources", { headers: SEPIA, data: {} })).text();
  expect(answer).toContain('"source":"sheets"');
  for (const secret of ["gd-client-secret", "gd-refresh-secret", "desk-code-"]) expect(answer).not.toContain(secret);

  // Closed before it's added, it's still there when the system is opened again.
  await page.goto("/build/connect/sheets");
  await expect(sheet.getByRole("link", { name: "Review the change" })).toHaveAttribute("href", `/build/changes/${change}`, { timeout: 30_000 });
  await abandon(page.request, change);
  // The way back alone connects nothing: it's only signed in, and Connect is pressed.
  await page.goto("/build/connect/sheets?signed_in=sheets");
  await expect(sheet.locator("[data-signed]")).toContainText("Signed in", { timeout: 60_000 });
  await expect(sheet.getByRole("button", { name: "Connect", exact: true })).toBeEnabled();

  // One that didn't work says why, in the sheet it was started from.
  await page.goto("/build/connect/sheets?sign_in_problem=Google%20said%20no%3A%20access_denied.&source=sheets");
  await expect(sheet.getByRole("alert")).toContainText("Google said no: access_denied.");
  await expect(button).toBeVisible();
  // An app's login is only sealed here. Installing the app is what reads it.
  await page.goto("/build/connect/google_drive?signed_in=lake");
  const drive = page.locator('[data-sheet="google_drive"]');
  await expect(drive.locator("[data-sealed]")).toContainText("Login sealed");
  await expect(drive.getByRole("link", { name: "Install Drive" })).toBeVisible();
});

test("what's found in a system is added where it was connected, unless something has to be checked first", async ({ page }) => {
  // The system and its draft are made up, so nothing is added to the sample.
  const type = (name: string, records: number) => ({ part: name, hash: `h-${name}`, name, kind: "type", type: name, change: "new", review: { state: "not_reviewed" }, widens: false, needs: "internal", lines: [{ mark: "+", text: "Name", field: { name: "name", kind: "string", values: 0 } }], written: {}, tried: { records } });
  const drafted = { name: "grow_1", title: "HubSpot", kind: "grow", how: "source", state: "drafted", started: { at: new Date().toISOString() }, starts_from: {}, added_sources: [{ name: "hubspot", connector: "hubspot" }], joined: [], drafted: { for_everything: false, saw_values: false }, parts: [type("Deal", 268), type("Contact", 1930)], reviewed: 0, to_review: 2, map: { types: [], links: [] }, history: [], top: "restricted", may_let_values_through: false };
  let change: Record<string, unknown> = { ...drafted, state: "started", parts: [], working: { step: "draft", by: "", since: "" } };
  let names = Array.from({ length: 31 }, (_, i) => `crm.table_${i}`);
  const sent: Record<string, unknown>[] = [];
  await page.route("**/tools/change", (route) => route.fulfill({ json: change }));
  await page.route("**/api/manager/sources/login", (route) => route.fulfill({ json: { ok: true, sealed: true, read_only: true, tables: names.length, names } }));
  await page.route("**/api/manager/onboardings", (route) => { sent.push(route.request().postDataJSON()); return route.fulfill({ json: { name: "grow_1" } }); });
  await page.route("**/api/manager/onboardings/grow_1", (route) => { sent.push(route.request().postDataJSON()); return route.fulfill({ json: { sync: { started: true } } }); });
  await signIn(page);
  await page.setViewportSize({ width: 1440, height: 900 });
  const sheet = page.locator('[data-sheet="hubspot"]');
  const connect = async () => {
    await page.goto("/build/connect/hubspot?new");
    await sheet.getByLabel("Access token").fill("made-up");
    await sheet.getByRole("button", { name: "Connect", exact: true }).click();
  };

  // With a great many tables it asks which, and reads the ones left ticked.
  await connect();
  await expect(sheet.getByRole("checkbox")).toHaveCount(31);
  await sheet.getByRole("checkbox").first().click();
  await sheet.getByRole("button", { name: "Connect", exact: true }).click();
  await expect(sheet.getByRole("status")).toContainText("Drafting the model");
  expect((sent[0].sources as { tables: string[] }[])[0].tables).toEqual(names.slice(1));

  // Otherwise it reads all of it. Something more people would see is approved on the change's own page first.
  names = names.slice(0, 2);
  change = { ...drafted, parts: [{ ...drafted.parts[0], widens: true }, drafted.parts[1]] };
  await connect();
  await expect(sheet.getByRole("link", { name: "Check 1 first" })).toHaveAttribute("href", "/build/changes/grow_1?view=check");
  await expect(sheet.getByRole("button", { name: "Add 2 types" })).toHaveCount(0);
  expect(sent[1].sources).toEqual([{ name: "hubspot", connector: "hubspot", every_minutes: 60 }]);

  // What's added is what was shown, as it was shown.
  change = drafted;
  await connect();
  await expect(sheet.locator("[data-found]")).toContainText("1,930");
  await sheet.getByRole("button", { name: "Add 2 types" }).click();
  await expect(sheet).toHaveCount(0);
  expect(sent.slice(3)).toEqual([{ do: "approve", parts: ["Deal", "Contact"], hashes: { Deal: "h-Deal", Contact: "h-Contact" } }, { do: "publish" }]);
});

test("Google signs the person in from the first setup in a tab of its own, and setup carries on", async ({ page }, info) => {
  test.setTimeout(150_000);
  await signIn(page);
  await page.setViewportSize({ width: 1440, height: 900 });
  // The samples are set up already, so the page is told it's at setup's data step. The sign-in itself is real.
  await page.route("**/api/me", async (route) => {
    const answer = await route.fetch();
    await route.fulfill({ response: answer, json: { ...(await answer.json()), setup: { open: true, card: false, left: ["data", "apps"] } } });
  });
  await page.route("**/api/setup", (route) =>
    route.fulfill({ json: { done: ["account", "workspace", "model"], left: ["data", "apps"], skipped: false, language: "en", firm: "Unseen", sealing: true, how_to_seal: "", models: [], levels: ["public"], compartments: [], invite_days: 7 } }),
  );
  await page.goto("/");
  await page.getByLabel("Search systems").fill("google sheets");
  await page.getByRole("group", { name: "Systems" }).getByRole("button", { name: "Google Sheets" }).click();
  await page.getByRole("button", { name: "Continue" }).click();
  const card = page.locator('[data-system="sheets"]');
  await card.getByLabel("Folder ID").fill("gd_1");
  if (shots) await page.screenshot({ path: `${shots}/setup-google-${info.project.name}.png` });

  // Saying no first: that tab is closed with nothing done, and the button is still there.
  const button = page.getByRole("button", { name: "Sign in with Google" });
  const first = page.waitForEvent("popup");
  await button.click();
  await (await first).getByRole("link", { name: "Allow" }).waitFor();
  await (await first).close();
  await expect(card.getByRole("status")).toContainText("Finish signing in in the other tab.");
  // And again, agreeing this time: the tab closes itself, and setup, never left, goes on, since that was the last one.
  const second = page.waitForEvent("popup");
  await button.click();
  const tab = await second;
  const closed = tab.waitForEvent("close", { timeout: 60_000 });
  await tab.getByRole("link", { name: "Allow" }).click();
  await closed;
  await expect(page.getByRole("heading", { name: "Apps and systems" })).toBeVisible({ timeout: 60_000 });
  await page.getByRole("button", { name: "Back", exact: true }).click();
  await expect(page.locator('[data-line="connected"]')).toContainText(/Signed in: [1-9]/);
  if (shots) await page.screenshot({ path: `${shots}/setup-google-back-${info.project.name}.png` });

  // A sign-in that didn't work stays open in its tab and says why.
  const failed = await page.context().newPage();
  await failed.goto("/signed-in?sign_in_problem=Google%20said%20no%3A%20access_denied.&source=sheets");
  await expect(failed.getByText("Google said no: access_denied.")).toBeVisible();
  if (shots) await failed.screenshot({ path: `${shots}/setup-google-no-${info.project.name}.png` });
});

test("a sheet opens beside Sources and drags wider, and the copilot goes full screen and back", async ({ page }) => {
  await signIn(page);
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto("/build/connect");
  const board = page.locator("[data-sources]");
  await expect(board).toBeVisible();

  // The sheet is a column of the card, as the copilot is: the page narrows beside it, rather than lie under it.
  await board.locator('[data-tile="postgres"]').click();
  const sheet = page.locator('aside.side-sheet[data-sheet="postgres"]');
  await expect(sheet).toBeVisible();
  // The board stays, and takes pointers.
  await expect(board).toBeVisible();
  await expect(page.locator("body")).not.toHaveCSS("pointer-events", "none");
  expect(await sheet.evaluate((el) => el.parentElement?.classList.contains("main"))).toBe(true);
  const page_ = await page.locator(".main > .scroll").boundingBox();
  const open = (await sheet.boundingBox())!;
  expect(page_!.x + page_!.width).toBeLessThanOrEqual(open.x + 1);

  // Its left edge drags it wider, and the width is kept for the next sheet.
  const grip = sheet.getByRole("separator", { name: "Drag to resize" });
  const g = (await grip.boundingBox())!;
  await page.mouse.move(g.x + 2, g.y + 200);
  await page.mouse.down();
  await page.mouse.move(g.x - 150, g.y + 200, { steps: 6 });
  await page.mouse.up();
  const wider = (await sheet.boundingBox())!.width;
  expect(wider).toBeGreaterThan(open.width + 100);
  await page.reload();
  await expect(sheet).toBeVisible();
  expect(Math.abs((await sheet.boundingBox())!.width - wider)).toBeLessThan(2);

  await page.evaluate(() => localStorage.removeItem("sepia.dock.sheet"));
  await sheet.getByRole("button", { name: "Close" }).click();

  // The copilot, where there's more to read, also fills the card and goes back to the side.
  await page.keyboard.press("Control+j");
  const copilot = page.locator(".copilot-panel");
  await expect(copilot).toBeVisible();
  const side = (await copilot.boundingBox())!;
  await copilot.getByRole("button", { name: "Full screen" }).click();
  const card = (await page.locator(".main").boundingBox())!;
  await expect.poll(async () => Math.abs((await copilot.boundingBox())!.width - card.width)).toBeLessThan(2);
  await copilot.getByRole("button", { name: "Back to the side" }).click();
  await expect.poll(async () => Math.abs((await copilot.boundingBox())!.width - side.width)).toBeLessThan(2);
});
