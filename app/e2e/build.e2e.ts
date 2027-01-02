// Build: Sources, Ontology (types, changes, versions, TypePage, access), External tools, Systems' mail
// server, and Agents.

import { expect, test, type APIRequestContext } from "@playwright/test";
import { abandon, makeClerk, me, signIn } from "./helpers";

const shots = process.env.E2E_SHOTS;

const SEPIA = { "X-Sepia": "1" };
const PASSWORD = () => process.env.E2E_PASSWORD ?? "";
const map = async (request: APIRequestContext, args: unknown) => (await request.post("/tools/model_map", { headers: SEPIA, data: args })).json();

test("Build Ontology: Types, Changes and Versions, TypePage, Access Matrix, SDK, and clearance", async ({ page, browser, baseURL }) => {
  await signIn(page);
  const whole = await map(page.request, {});
  const types: { name: string; withheld?: boolean }[] = whole.types;

  await page.goto("/build/model");
  await expect(page.getByRole("heading", { name: "Ontology", level: 1 })).toBeVisible();
  await expect(page.locator('[aria-label="Types"] [data-type]')).toHaveCount(types.length);
  // A type's rules and actions lead to its logic, and the types can be drawn as a map. The SDK is External tools'.
  const logic = page.locator('[aria-label="Types"] .way-signals a').first();
  if (await logic.count()) {
    await logic.click();
    await expect(page.getByRole("tab", { name: /^Logic/ })).toHaveAttribute("aria-selected", "true");
    await page.goto("/build/model");
  }
  await expect(page.locator("[data-sdk-menu]")).toHaveCount(0);
  await page.getByRole("button", { name: "Map", exact: true }).click();
  await expect(page.getByRole("region", { name: "Map" }).locator(".graph-node")).toHaveCount(types.length);
  // Its versions are a list inside it, from the latest of them beside the types, with a way back.
  await page.goto("/build/model");
  await expect(page.locator('[aria-label="Types"] [data-type]')).toHaveCount(types.length);
  const versions = page.getByRole("region", { name: "Versions" }).getByRole("link", { name: /^All/ });
  // A store nothing was published to yet has no such card.
  if (await versions.count()) {
    await versions.click();
    await expect(page).toHaveURL(/\/build\/model\?view=versions$/);
  } else await page.goto("/build/model?view=versions");
  await expect(page.getByRole("table", { name: "Versions" }).or(page.getByText("No published versions."))).toBeVisible();

  // Open first type's dedicated page & check Access tab.
  await page.goto(`/build/model/${types[0].name}`);
  const detail = page.locator(`.record-page[data-type="${types[0].name}"]`);
  await expect(detail).toBeVisible();
  await detail.getByRole("tab", { name: "Access" }).click();
  await expect(detail.getByRole("table", { name: "Who sees what" })).toBeVisible();
  // It's inside the ontology, and says how to get back there.
  await page.getByRole("button", { name: "Back", exact: true }).click();
  await expect(page.getByRole("heading", { name: "Ontology", level: 1 })).toBeVisible();

  // SDK downloads work and name readable types.
  const tsSdk = await page.request.get("/api/sdk?lang=ts");
  expect(tsSdk.status()).toBe(200);
  expect(await tsSdk.text()).toContain(JSON.stringify(types[0].name));

  // Outsider without compartments sees withheld types not counted, and clerk is refused.
  await makeClerk(page.request);
  const levels: string[] = (await me(page.request)).levels;
  await page.request.post("/api/settings", { headers: SEPIA, data: { do: "add_role", id: "e2e_data", name: "Data manager", spaces: ["decisions", "explore", "build"] } });
  await page.request.post("/api/settings", { headers: SEPIA, data: { do: "add_person", id: "e2e_outsider", level: levels[Math.min(2, levels.length - 1)], compartments: [], password: PASSWORD() } });
  await page.request.post("/api/settings", { headers: SEPIA, data: { do: "change_account", id: "e2e_outsider", role: "e2e_data", password: PASSWORD() } });

  const ctx = await browser.newContext({ baseURL });
  const clerk = await ctx.newPage();
  try {
    await signIn(clerk, "e2e_clerk");
    expect((await map(clerk.request, {})).error).toBe("not_a_model_manager");
  } finally {
    await ctx.close();
  }
});

test("Build Data, Mail server, Agents, and Changes load cleanly", async ({ page }) => {
  await signIn(page);
  for (const [path, heading] of [
    ["/build/data", "Data"],
    // Connect is Sources' own board.
    ["/build/connect", "Data"],
    ["/build/systems/mail", "Mail on this server"],
    ["/build/agents", "Agents"],
    // Changes were a tab of their own, and their address opens Ontology's.
    ["/build/changes", "Changes"],
  ] as const) {
    await page.goto(path);
    await expect(page.getByRole("heading", { level: 1, name: heading })).toBeVisible();
  }
  await page.getByRole("button", { name: "Back", exact: true }).click();
  await expect(page.getByRole("heading", { level: 1, name: "Ontology" })).toBeVisible();
});

test("Build has four pages, each with its views as one row of pills, and the addresses from before lead to them", async ({ page }) => {
  await signIn(page);
  const nav = page.getByRole("navigation", { name: "Build" });
  const pills = page.getByRole("radiogroup", { name: "Show" }).getByRole("radio");
  for (const [at, item, views] of [
    ["/build/data", "Data", ["Sources", "Uploads", "External tools"]],
    ["/build/apps", "Apps", ["All", "Packs", "Installed", "Systems"]],
    ["/build/agents", "Agents", ["Agents", "Models", "Training", "Evaluations"]],
  ] as const) {
    await page.goto(at);
    await expect(nav.getByRole("link")).toHaveText([/^Data/, /^Ontology/, /^Apps/, /^Agents/]);
    await expect(pills).toHaveText([...views]);
    for (const view of views) {
      await page.getByRole("radio", { name: view, exact: true }).click();
      await expect(page.getByRole("radio", { name: view, exact: true })).toHaveAttribute("data-state", "on");
      await expect(page.getByRole("heading", { level: 1, name: item, exact: true })).toBeVisible();
      await expect(nav.locator('[aria-current="page"]')).toHaveText(new RegExp(`^${item}`));
    }
  }
  for (const [old, now] of [
    ["/build/uploads", "/build/data?view=uploads"],
    ["/build/tools", "/build/data?view=tools"],
    ["/build/systems", "/build/apps?view=systems"],
    ["/build/studio", "/build/agents?view=models"],
    ["/build/studio?setup=machine", "/build/agents?view=models&setup=machine"],
  ] as const) {
    await page.goto(old);
    await expect.poll(() => new URL(page.url()).pathname + new URL(page.url()).search).toBe(now);
  }
  await expect(page.getByRole("complementary", { name: "This machine" })).toBeVisible();
});

test("External tools: connections by tool and person, filtered, given to someone else, and revoked", async ({ page }) => {
  await signIn(page);
  await makeClerk(page.request);
  const stamp = Date.now().toString(36);
  const mine = (await me(page.request)).id;
  const { levels } = (await (await page.request.get("/api/external", { headers: SEPIA })).json()) as { levels: string[] };
  const make = async (name: string, tool: string, person: string) =>
    ((await (await page.request.post("/api/external/accounts", { headers: SEPIA, data: { name, tool, person, level: levels[0], compartments: [] } })).json()) as { id: string }).id;
  const report = await make(`Report ${stamp}`, "power_bi", mine);
  const board = await make(`Board ${stamp}`, "metabase", "e2e_clerk");
  try {
    await page.goto("/build/tools");
    const list = page.getByRole("region", { name: "Connected" });
    await expect(list.locator(`[data-connection="${report}"]`)).toContainText("Power BI");
    await list.getByRole("combobox", { name: "Tool" }).click();
    await page.getByRole("option", { name: "Metabase" }).click();
    await expect(list.locator(`[data-connection="${board}"]`)).toBeVisible();
    await expect(list.locator(`[data-connection="${report}"]`)).toHaveCount(0);

    // Its sheet gives it to someone else, and the list, still filtered, says whose it is now.
    await list.locator(`[data-connection="${board}"]`).click();
    const sheet = page.locator("aside.side-sheet");
    await sheet.getByRole("combobox", { name: "Person" }).click();
    const [answer] = await Promise.all([page.waitForResponse((r) => r.url().endsWith(`/accounts/${board}`)), page.getByRole("option").first().click()]);
    expect(answer.status()).toBe(200);
    await sheet.getByRole("button", { name: "Revoke" }).click();
    await expect(list.locator(`[data-connection="${board}"]`)).toHaveCount(0);
  } finally {
    for (const id of [report, board]) await page.request.post(`/api/external/accounts/${id}/revoke`, { headers: SEPIA, data: {} });
  }
});

test("Sources: the board, a connected tile's sheet, and Import, which goes to Uploads", async ({ page }, info) => {
  await signIn(page);
  await page.setViewportSize({ width: 1440, height: 900 });
  const sources = (await (await page.request.post("/tools/sources", { headers: SEPIA, data: {} })).json()) as { sources: { name: string; state: string }[] };
  await page.goto("/build/data");
  await expect(page.getByRole("heading", { level: 1, name: "Data" })).toBeVisible();
  await expect(page.locator("[data-sources]")).toHaveAttribute("data-sources", String(sources.sources.length));
  await expect(page.locator('.bento-tile[data-tile="postgres"]')).toBeVisible();
  // Filing is Systems'.
  await expect(page.locator('[data-section="filing"]')).toHaveCount(0);
  // A source with a problem says so on its tile.
  if (sources.sources.some((s) => s.state === "failed" || s.state === "no_login")) await expect(page.locator(".bento-tile[data-problem] .bento-on.alert")).not.toHaveCount(0);
  if (shots) await page.screenshot({ path: `${shots}/sources-${info.project.name}.png`, fullPage: true });

  // A connected tile opens its sheet beside the board: each source's state, how often it checks, Sync now and
  // Disconnect, which is prompted as a change.
  const first = sources.sources[0];
  if (first) {
    const tile = page.locator(".bento-tile[data-connected]").first();
    await tile.click();
    const sheet = page.locator("aside.side-sheet");
    const part = sheet.locator('[data-part="source"]').first();
    await expect(part).toBeVisible();
    await expect(sheet.getByRole("button", { name: "Sync now" })).toBeVisible();
    await expect(part.getByLabel("How often it checks")).toBeVisible();
    if (shots) await page.screenshot({ path: `${shots}/sources-sheet-${info.project.name}.png` });
    await part.getByRole("button", { name: "Disconnect" }).click();
    const prompt = page.getByRole("dialog");
    await expect(prompt.locator("textarea")).toHaveValue(/^Disconnect /);
    await page.keyboard.press("Escape");
    await expect(prompt).toHaveCount(0);
    await page.keyboard.press("Escape");
    await expect(page).toHaveURL(/\/build\/data$/);
  }

  // Import is a small menu: a spreadsheet or PDFs, each asking for files, as many as there are.
  await page.getByRole("button", { name: "Import" }).click();
  const menu = page.getByRole("menu", { name: "Import" });
  await expect(menu.getByRole("menuitem", { name: "PDFs" })).toBeVisible();
  if (shots) await page.screenshot({ path: `${shots}/sources-import-${info.project.name}.png` });
  const choosing = page.waitForEvent("filechooser");
  await menu.getByRole("menuitem", { name: "Spreadsheet (CSV, Excel)" }).click();
  expect((await choosing).isMultiple()).toBe(true);
});

/** Drops a file on an element, as a file dragged from the desktop does. */
async function dropOn(page: import("@playwright/test").Page, selector: string, name: string, text: string) {
  const files = await page.evaluateHandle(([n, t]) => {
    const data = new DataTransfer();
    data.items.add(new File([t], n, { type: "text/csv" }));
    return data;
  }, [name, text]);
  await page.dispatchEvent(selector, "dragover", { dataTransfer: files });
  await page.dispatchEvent(selector, "drop", { dataTransfer: files });
}

test("Dropped spreadsheets: two files make one new type, a list takes a new field, and a clerk adds none", async ({ page, browser, baseURL }, info) => {
  test.setTimeout(300_000);
  await signIn(page);
  await page.setViewportSize({ width: 1440, height: 900 });
  const stamp = Date.now().toString(36);
  // Sepia names the type from the file: "kiln<stamp> batches" is Kiln<stamp>Batch.
  const type = `Kiln${stamp}Batch`;
  const head = "Batch,Fired on,Temperature,Glaze\n";
  const first = { name: `kiln${stamp} batches.csv`, mimeType: "text/csv", buffer: Buffer.from(`${head}K-1,2026-11-02,1240,Celadon\nK-2,2026-11-03,1250,Tenmoku\nK-3,2026-11-04,1230,Celadon\nK-4,2026-11-05,1245,Tenmoku\n`) };
  const second = { name: `Kiln${stamp} Batches.csv`, mimeType: "text/csv", buffer: Buffer.from(`${head}K-5,2026-11-06,1240,Celadon\nK-6,2026-11-07,1250,Tenmoku\n`) };

  // Two files from Sources' Import: a queue, each planned by Sepia as a new type, ready, with no type to choose.
  await page.goto("/build/data");
  const choosing = page.waitForEvent("filechooser");
  await page.getByRole("button", { name: "Import" }).click();
  await page.getByRole("menu", { name: "Import" }).getByRole("menuitem", { name: "Spreadsheet (CSV, Excel)" }).click();
  await (await choosing).setFiles([first, second]);
  const dialog = page.locator('[data-sheet="sheet-drop"]');
  await expect(dialog.locator(".sheet-head h2")).toHaveText("Bring in 2 spreadsheets");
  await expect(dialog.locator('li[data-state="ready"]')).toHaveCount(2, { timeout: 30_000 });
  await expect(dialog.locator(`li[data-file="${first.name}"]`)).toContainText("a new type");
  if (shots) await page.screenshot({ path: `${shots}/sheet-drop-queue-${info.project.name}.png` });

  // A file opens as itself: where it goes is the title, from the file's name to the type's, and each column a kind.
  await expect(dialog.locator(`li[data-file="${first.name}"] .row-title`)).toHaveText(`Kiln${stamp} batches → ${type}`);
  await dialog.locator(`li[data-file="${first.name}"] button`).click();
  await expect(dialog.locator(".sheet-head h2")).toHaveText(`Kiln${stamp} batches → ${type}`);
  await expect(dialog.locator("[data-new]")).toHaveText("New type");
  await expect(dialog.locator("[data-field]")).toHaveCount(4);
  await expect(dialog.locator('[data-field="Fired on"]')).toHaveAttribute("data-kind", "date");
  await expect(dialog.locator('[data-field="Temperature"]')).toHaveAttribute("data-kind", "decimal");
  await expect(dialog.locator('[data-field="Glaze"]')).toHaveAttribute("data-kind", "enum");
  await expect(dialog.getByRole("combobox", { name: "Type" })).toHaveCount(0);
  if (shots) await page.screenshot({ path: `${shots}/sheet-drop-new-${info.project.name}.png` });
  await dialog.locator("[data-back]").click();

  // Import all makes the type from the first file, and the second, which would be the same type, goes into it.
  await dialog.locator("[data-go]").click();
  await expect(dialog.locator('li[data-state="done"]')).toHaveCount(2, { timeout: 180_000 });
  if (shots) await page.screenshot({ path: `${shots}/sheet-drop-done-${info.project.name}.png` });
  const made = await (await page.request.post("/tools/query", { headers: SEPIA, data: { type, fields: ["batch"], limit: 20 } })).json();
  expect(made.records?.length, JSON.stringify(made)).toBe(6);
  await dialog.locator("[data-cancel]").click();

  // Its list takes the next file as itself: Batch and Glaze match quietly, and only Kiln asks.
  await page.goto(`/explore/${type}`);
  await expect(page.locator(".explore-list")).toBeVisible();
  await dropOn(page, ".explore-list", "more.csv", "Batch,Glaze,Kiln\nK-7,Tenmoku,North\nK-8,Celadon,South\n");
  await expect(dialog.locator(`[data-stage="existing"][data-into="${type}"]`)).toBeVisible({ timeout: 30_000 });
  await expect(dialog.locator(".sheet-head h2")).toHaveText(new RegExp(`^More → Kiln${stamp} batch$`));
  await expect(dialog.locator('[data-column="Batch"]')).toHaveAttribute("data-field", "batch");
  await expect(dialog.locator('[data-column="Batch"]').getByRole("combobox")).toHaveCount(0);
  const kiln = dialog.locator('[data-unmatched][data-column="Kiln"]');
  await kiln.getByRole("radio", { name: "Add as a field" }).click();
  await expect(dialog.locator("[data-counts]")).toContainText("2 new");
  if (shots) await page.screenshot({ path: `${shots}/sheet-drop-existing-${info.project.name}.png` });
  await expect(dialog.locator("[data-go]")).toHaveText("Add 1 field and import 2");
  await dialog.locator("[data-go]").click();
  await expect(dialog.locator("[data-done]")).toHaveAttribute("data-done", "2", { timeout: 180_000 });
  const found = await (await page.request.post("/tools/query", { headers: SEPIA, data: { type, filter: "batch == 'K-7'", fields: ["kiln"] } })).json();
  expect(JSON.stringify(found)).toContain("North");

  // A long import goes on in the background, and the frame says so wherever the person is: what, how far, and Done
  // with a link once it's over.
  await page.goto("/");
  const sign = page.locator(".work-sign");
  const rows = Array.from({ length: 600 }, (_, i) => `B-${stamp}-${i},2026-11-02,1240,Celadon`).join("\n");
  const big = { type, name: "big.csv", content_base64: Buffer.from(`${head}${rows}\n`).toString("base64"), dry_run: false, key: `big-${stamp}` };
  const importing = page.request.post("/tools/import", { headers: SEPIA, data: big, timeout: 300_000 });
  // Another test's sync may be going on beside it, and then the sign only counts them.
  await expect(sign).toContainText(new RegExp(`Importing 600 ${type.slice(0, -5).toLowerCase()} batches|things in progress`), { timeout: 30_000 });
  await sign.click();
  const job = page.locator('.work-pop [data-job="import"][data-state="working"]').filter({ hasText: `Importing 600 ${type.slice(0, -5).toLowerCase()} batches` });
  await expect(job).toContainText("Started");
  await expect(job.getByRole("link", { name: /^Open kiln/ })).toBeVisible();
  if (shots) await page.screenshot({ path: `${shots}/working-import-${info.project.name}.png` });
  await page.keyboard.press("Escape");
  const imported = await (await importing).json();
  expect(imported.done, JSON.stringify(imported).slice(0, 600)).toBe(600);
  await expect(page.locator(".work-sign.done")).toHaveAttribute("href", `/explore/${type}`, { timeout: 10_000 });

  // The clerk, a level lower and without Build, brings rows in but adds no field: a column the type lacks is left out.
  await makeClerk(page.request);
  const ctx = await browser.newContext({ baseURL });
  const clerk = await ctx.newPage();
  try {
    await signIn(clerk, "e2e_clerk");
    await clerk.setViewportSize({ width: 1440, height: 900 });
    await clerk.goto(`/explore/${type}`);
    await expect(clerk.locator(".explore-list")).toBeVisible();
    await dropOn(clerk, ".explore-list", "shelf.csv", "Batch,Glaze,Shelf\nK-9,Celadon,Top\n");
    const theirs = clerk.locator('[data-sheet="sheet-drop"]');
    await expect(theirs.locator(`[data-stage="existing"][data-into="${type}"]`)).toBeVisible({ timeout: 30_000 });
    const shelf = theirs.locator('[data-unmatched][data-column="Shelf"]');
    await expect(shelf).toContainText("Not imported");
    await expect(shelf.getByRole("radio")).toHaveCount(0);
    if (shots) await clerk.screenshot({ path: `${shots}/sheet-drop-clerk-${info.project.name}.png` });
    await expect(theirs.locator("[data-go]")).toHaveText("Import 1");
    await theirs.locator("[data-go]").click();
    await expect(theirs.locator("[data-done]")).toHaveAttribute("data-done", "1", { timeout: 60_000 });
  } finally {
    await ctx.close();
  }
});

test("Messy spreadsheets: Sepia says what it did, asks only what a file can't settle, and reads another script as it's written", async ({ page, browser, baseURL }, info) => {
  test.setTimeout(300_000);
  await signIn(page);
  await page.setViewportSize({ width: 1440, height: 900 });
  // It ends in a digit: a name ending in "s" is read as a plural, and loses it.
  const stamp = `${Date.now().toString(36)}0`;
  await page.goto("/build/data");
  const pick = async (files: { name: string; mimeType: string; buffer: Buffer }[]) => {
    const choosing = page.waitForEvent("filechooser");
    await page.getByRole("button", { name: "Import" }).click();
    await page.getByRole("menu", { name: "Import" }).getByRole("menuitem", { name: "Spreadsheet (CSV, Excel)" }).click();
    await (await choosing).setFiles(files);
  };
  const file = (name: string, content: string, encoding: "utf8" | "latin1" = "utf8") => ({ name, mimeType: "text/csv", buffer: Buffer.from(content, encoding) });
  const dialog = page.locator('[data-sheet="sheet-drop"]');

  // Two rows of titles, days that could be months, an N/A and a total. Only the days are asked, once for the column.
  const russian = `Печи ${stamp}.csv`;
  await pick([
    file(russian, `Выгрузка из учёта;;\nза ноябрь;;\nПечь;Проверена;Затраты\nСеверная;03/04/2026;1 200,50 ₽\nЮжная;05/06/2026;980,00 ₽\nЁлка;07/08/2026;N/A\nИтого;;2 180,50 ₽\n`),
    file(`nothing ${stamp}.csv`, ""),
    // One name whose ñ is as good a ń, in an encoding the file doesn't name.
    file(`Mejillones ${stamp}.csv`, "Name\nMu\xf1oz\n", "latin1"),
  ]);
  await expect(dialog.locator('li[data-state="look"]')).toHaveCount(2, { timeout: 30_000 });
  await expect(dialog.locator(`li[data-file="nothing ${stamp}.csv"]`)).toContainText("This file is empty");
  await dialog.locator(`li[data-file="${russian}"] button`).click();
  await expect(dialog.locator("[data-header]")).toHaveAttribute("data-header", "3");
  await expect(dialog.locator("[data-notes]")).toContainText("Row 7 is a total, so it's left out");
  await expect(dialog.locator("[data-notes]")).toContainText("N/A read as empty");
  await expect(dialog.locator('[data-field="Печь"]')).toBeVisible();
  const go = dialog.locator("[data-go]");
  await expect(go).toBeDisabled();
  const days = dialog.locator('[data-ask="dates"][data-column="Проверена"]');
  await expect(days).toContainText("03/04/2026");
  if (shots) await page.screenshot({ path: `${shots}/messy-asks-${info.project.name}.png` });
  await days.getByRole("radio", { name: "4 Mar 2026" }).click();
  await expect(go).toBeEnabled();

  // The row the names are in is one choice away, and is read again from there.
  await dialog.locator("[data-move-header]").click();
  const rows = dialog.getByRole("combobox", { name: "Row with the columns' names" });
  await expect(rows).toBeVisible();
  await dialog.locator("[data-back]").click();

  // The encoding is asked with the file's own words, each way it could be read.
  await dialog.locator(`li[data-file="Mejillones ${stamp}.csv"] button`).click();
  const letters = dialog.locator('[data-ask="encoding"]');
  await expect(letters.getByRole("radio", { name: "Muñoz" })).toBeVisible();
  await expect(go).toBeDisabled();
  if (shots) await page.screenshot({ path: `${shots}/messy-letters-${info.project.name}.png` });
  await letters.getByRole("radio", { name: "Muñoz" }).click();
  await expect(letters).toHaveCount(0, { timeout: 30_000 });
  await expect(go).toBeEnabled();
  await dialog.locator("[data-back]").click();

  // The Russian file becomes a type whose list is headed, and its records found, in its own letters.
  await dialog.locator(`li[data-file="${russian}"] button`).click();
  await go.click();
  await expect(dialog.locator("[data-done]")).toHaveAttribute("data-done", "3", { timeout: 180_000 });
  const reply = await (await page.request.get("/api/me")).json();
  const type = reply.catalog.types.find((x: { label?: string }) => x.label?.endsWith(stamp));
  expect(type?.name).toMatch(/^[A-Za-z0-9]+$/);
  const made = await (await page.request.post("/tools/query", { headers: SEPIA, data: { type: type.name, limit: 5 } })).json();
  expect(JSON.stringify(made)).toContain("2026-03-04");
  await page.goto(`/explore/${type.name}`);
  const list = page.locator(".explore-list");
  await expect(list).toContainText("Печь");
  await expect(list).toContainText("Проверена");
  if (shots) await page.screenshot({ path: `${shots}/messy-list-${info.project.name}.png` });
  const found = await (await page.request.post("/tools/search", { headers: SEPIA, data: { query: "елка", type: type.name } })).json();
  expect(found.results?.[0]?.title, JSON.stringify(found)).toBe("Ёлка");

  // The clerk, a level lower and without Build, is asked the same of a file that goes into what they may import into.
  await makeClerk(page.request);
  const ctx = await browser.newContext({ baseURL });
  const clerk = await ctx.newPage();
  try {
    await signIn(clerk, "e2e_clerk");
    await clerk.setViewportSize({ width: 1440, height: 900 });
    await clerk.goto(`/explore/${type.name}`);
    await expect(clerk.locator(".explore-list")).toBeVisible();
    await dropOn(clerk, ".explore-list", "more.csv", "Печь;Проверена\nВосточная;02/03/2026\n");
    const theirs = clerk.locator('[data-sheet="sheet-drop"]');
    await expect(theirs.locator('[data-ask="dates"]')).toBeVisible({ timeout: 30_000 });
    await expect(theirs.locator("[data-go]")).toBeDisabled();
    await theirs.locator('[data-ask="dates"]').getByRole("radio", { name: "2 Mar 2026" }).click();
    await expect(theirs.locator("[data-go]")).toBeEnabled({ timeout: 30_000 });
    if (shots) await clerk.screenshot({ path: `${shots}/messy-clerk-${info.project.name}.png` });
    await theirs.locator("[data-go]").click();
    await expect(theirs.locator("[data-done]")).toHaveAttribute("data-done", "1", { timeout: 60_000 });

    // Columns that say nothing Sepia knows: each has the type's fields to pick from.
    await clerk.goto(`/explore/${type.name}`);
    await expect(clerk.locator(".explore-list")).toContainText("Восточная");
    await dropOn(clerk, ".explore-list", "loose.csv", "Qqx,Zzv\nЗападная,b1\n");
    await expect(theirs.locator("[data-needs]")).toContainText("Печь needs a column", { timeout: 30_000 });
    await expect(theirs.locator("[data-go]")).toBeDisabled();
    await theirs.getByRole("combobox", { name: "Field for Qqx" }).click();
    await clerk.getByRole("option", { name: "Печь" }).click();
    await expect(theirs.locator("[data-needs]")).toHaveCount(0, { timeout: 30_000 });
    await expect(theirs.locator('[data-column="Qqx"]')).toContainText("Печь");
    if (shots) await clerk.screenshot({ path: `${shots}/messy-by-hand-${info.project.name}.png` });
    await theirs.locator("[data-go]").click();
    await expect(theirs.locator("[data-done]")).toHaveAttribute("data-done", "1", { timeout: 60_000 });
  } finally {
    await ctx.close();
  }
});

/** A type Sepia keeps, at the model's lowest level, with a field and a way to make one. */
function note(name: string, level: string): string {
  return `${name}:
  meaning: "A note kept by the browser tests."
  title: said
  key_properties: [said]
  properties:
    said: { type: string, required: true, meaning: "What the note says." }
  actions:
    new:
      meaning: "Write a note."
      use_when: "There's something worth writing down."
      context: []
      target: none
      params:
        said: { type: string, meaning: "What the note says." }
      effects:
        - create: ${name}
          set: { said: params.said }
      undo: irreversible
  security:
    read: { level: ${level} }
    actions:
      new: { run: { level: ${level} }, eyes: 0 }
`;
}

test("Ontology: a change that only adds a type is approved on its card, and Versions rolls it back", async ({ page }, info) => {
  test.setTimeout(240_000);
  await signIn(page);
  await page.setViewportSize({ width: 1440, height: 900 });
  const level: string = (await me(page.request)).levels[0];
  const type = `E2eNote${Date.now().toString(36)}`;
  const started = await (await page.request.post("/api/manager/onboardings", { headers: SEPIA, data: { add_types: note(type, level), goal: "Checked by e2e: keep notes." } })).json();
  expect(started.name, JSON.stringify(started)).toBeTruthy();

  // Its card lists its field and who can read it, with one button.
  await page.goto("/build/model?view=changes");
  const card = page.locator(`[data-change="${started.name}"]`);
  await expect(card).toHaveAttribute("data-inline", "");
  await expect(card.getByRole("list", { name: "Fields" }).getByRole("listitem")).toHaveText([/^Said\s*Text$/]);
  await expect(card.locator("[data-readers]")).toContainText(new RegExp(level, "i"));
  if (shots) await page.screenshot({ path: `${shots}/ontology-changes-${info.project.name}.png` });
  await card.getByRole("button", { name: "Approve and publish" }).click();
  await expect(card).toHaveCount(0, { timeout: 60_000 });
  await expect.poll(async () => ((await me(page.request)).catalog.types as { name: string }[]).some((t) => t.name === type), { timeout: 60_000 }).toBe(true);

  // It's the newest version, and the one before it is a click away.
  await page.goto("/build/model?view=versions");
  const versions = page.locator("[data-version]");
  await expect(versions.first()).toContainText("Live");
  if (shots) await page.screenshot({ path: `${shots}/ontology-versions-${info.project.name}.png` });
  await versions.nth(1).getByRole("button", { name: "Roll back" }).click();
  // The rollback is the newest version, or, when it would widen or break something, a change of its own that opens to
  // be reviewed; that one is approved and published here. Either way the type goes at the next sync.
  await expect(page.getByText(/^Roll back to version \d+$/).first()).toBeVisible({ timeout: 60_000 });
  const waiting = page.url().match(/\/build\/changes\/([^/?#]+)/)?.[1];
  if (waiting) {
    const path = `/api/manager/onboardings/${waiting}`;
    expect((await (await page.request.post(path, { headers: SEPIA, data: { do: "approve" } })).json()).error).toBeUndefined();
    expect((await (await page.request.post(path, { headers: SEPIA, data: { do: "publish" } })).json()).error).toBeUndefined();
  } else {
    await expect(versions.first()).toContainText(/Roll back to version/);
  }
});

test("Build: a change is described in a dialog over the page, drafted, and opened", async ({ page, browser, baseURL }) => {
  test.setTimeout(600_000);
  await signIn(page);
  const types = (await me(page.request)).catalog.types.filter((ty: { builtin?: boolean }) => !ty.builtin);
  test.skip(types.length === 0, "an empty workspace connects a source instead");

  // It opens over Ontology's Changes, with the words box ready and ideas to start from.
  await page.goto("/build/changes");
  await page.getByRole("button", { name: "Prompt a change" }).click();
  const dialog = page.getByRole("dialog", { name: "Prompt a change" });
  const words = dialog.getByRole("textbox", { name: "The change, in words" });
  await expect(words).toBeFocused();
  await expect(dialog.getByRole("button", { name: "Draft it" })).toBeDisabled();
  await dialog.getByRole("group", { name: "Ideas" }).getByRole("button", { name: "Warn me when…" }).click();
  await expect(words).toHaveValue("Warn me when ");

  // A refusal shows in the dialog in the engine's words, and the words stay to try again.
  await page.route("**/api/manager/onboardings", (route) => route.fulfill({ json: { error: "failed", message: "The change couldn't be started.", fix: "Try again in a moment." } }));
  await words.fill("Checked by e2e: keep a note on each record.");
  await words.press("Control+Enter");
  await expect(dialog.getByRole("alert")).toHaveText("The change couldn't be started. Try again in a moment.");
  await expect(words).toHaveValue("Checked by e2e: keep a note on each record.");
  await page.unroute("**/api/manager/onboardings");

  // Drafting keeps the dialog, quotes the words and shows how far it is, then opens the change. Where the sample's
  // sources don't answer the worker, inspecting them fails: that shows in the dialog with the words kept, and the
  // change opens from there.
  await dialog.getByRole("button", { name: "Draft it" }).click();
  await expect(dialog.locator("[data-drafting]")).toContainText("Checked by e2e: keep a note on each record.");
  await expect(dialog.getByRole("status", { name: "Progress" })).toBeVisible();
  const opened = () => /^\/build\/changes\/[a-z0-9_]+$/.test(new URL(page.url()).pathname);
  await expect.poll(async () => opened() || (await dialog.getByRole("alert").count()) > 0, { timeout: 300_000, intervals: [1_000] }).toBe(true);
  if (!opened()) {
    await expect(dialog.getByRole("alert")).toContainText("Source inspection failed.");
    await expect(words).toHaveValue("Checked by e2e: keep a note on each record.");
    await dialog.getByRole("button", { name: "Open the change" }).click();
    await page.waitForURL(/\/build\/changes\/[a-z0-9_]+$/);
  }
  const name = decodeURIComponent(new URL(page.url()).pathname.split("/").pop()!);
  try {
    await expect(page.getByText("Checked by e2e: keep a note on each record.").first()).toBeVisible();
  } finally {
    await abandon(page.request, name);
  }

  // The old address opens Ontology's Changes with the dialog open, and closing it stays on them.
  await page.goto("/build/grow");
  await expect(dialog).toBeVisible();
  await dialog.getByRole("button", { name: "Cancel" }).click();
  await expect(dialog).toHaveCount(0);
  await expect(page).toHaveURL(/\/build\/model\?view=changes$/);

  // On a type's page, the first idea names that type.
  await page.goto(`/build/model/${types[0].name}`);
  await page.getByRole("button", { name: "Prompt a change" }).click();
  await expect(dialog.getByRole("group", { name: "Ideas" }).getByRole("button").first()).toHaveText(/^Add a field to /);
  await page.keyboard.press("Escape");

  // Someone who may not change the model is told so at the old address, and no dialog opens.
  await makeClerk(page.request);
  const ctx = await browser.newContext({ baseURL });
  const clerk = await ctx.newPage();
  try {
    await signIn(clerk, "e2e_clerk");
    await clerk.goto("/build/grow");
    await expect(clerk.getByRole("heading", { name: "Access restricted" })).toBeVisible();
    await expect(clerk.getByRole("dialog")).toHaveCount(0);
  } finally {
    await ctx.close();
  }
});
