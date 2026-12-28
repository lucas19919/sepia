// Search over what documents say: from anywhere with Ctrl+K, and on Explore's front page, each opening the document
// where the words are. Someone below a document finds nothing of it, by its words, its name or its meaning.
// With E2E_SHOTS set to a folder, it keeps a screenshot of each view there, for the PR.

import { expect, test, type Page } from "@playwright/test";
import { makeClerk, me, signIn } from "./helpers";

const SEPIA = { "X-Sepia": "1" };
const call = async (page: Page, tool: string, args: Record<string, unknown>) => (await page.request.post(`/tools/${tool}`, { headers: SEPIA, data: args })).json();
const shoot = async (page: Page, name: string) => {
  if (process.env.E2E_SHOTS) await page.screenshot({ path: `${process.env.E2E_SHOTS}/passages-${name}.png` });
};

test("What a document says is found from anywhere and in Explore, and never by someone below it", async ({ page, browser, baseURL }) => {
  test.setTimeout(120_000);
  await signIn(page);
  await makeClerk(page.request);
  const { levels } = (await me(page.request)) as { levels: string[] };
  const kept = [
    { id: "e2e-passages-open", filename: "Front desk handover.pdf", level: levels[1], says: "Before the holiday, hand the quokka keys back at the front desk." },
    { id: "e2e-passages-hidden", filename: "Quokka board paper.pdf", level: levels[levels.length - 1], says: "The quokka programme ends in spring, and nobody has been told." },
  ];
  for (const d of kept) {
    const answer = await call(page, "ingest_document", {
      id: d.id,
      source: "files",
      filename: d.filename,
      mime_type: "application/pdf",
      level: d.level,
      chunks: [
        { chunk_index: 0, page: 1, text: "Contents and distribution list." },
        { chunk_index: 1, page: 2, text: d.says },
      ],
    });
    expect(answer.error, JSON.stringify(answer)).toBeUndefined();
  }

  // From anywhere: under Documents, with its page, and it opens on what was asked for.
  await page.goto("/explore");
  await expect(page.getByRole("group", { name: "Types" }).or(page.locator(".explore-types")).first()).toBeVisible();
  await page.keyboard.press("Control+k");
  await page.getByRole("combobox", { name: "Search" }).fill("quokka");
  const found = page.getByRole("listbox", { name: "Found" }).getByRole("option");
  await expect(found.filter({ hasText: "Front desk handover.pdf" })).toContainText("Page 2");
  await expect(found.filter({ hasText: "Quokka board paper.pdf" })).toBeVisible();
  await shoot(page, "anywhere");
  await found.filter({ hasText: "Front desk handover.pdf" }).click();
  const reader = page.getByRole("dialog");
  await expect(reader).toContainText("hand the quokka keys back");
  await expect(reader).not.toContainText("Contents and distribution list");
  await shoot(page, "reader");
  await reader.getByRole("button", { name: "Close" }).last().click();
  await expect(reader).toHaveCount(0);

  // In Explore, what the documents say is listed under the records.
  await page.goto("/explore?search=quokka%20keys");
  const said = page.getByRole("group", { name: "In documents and email" });
  // The first search loads the models that search by meaning.
  await expect(said.getByRole("button").first()).toContainText("hand the quokka keys back", { timeout: 60_000 });
  await shoot(page, "explore");
  await said.getByRole("button").first().click();
  await expect(reader).toContainText("hand the quokka keys back");

  // The clerk finds the one at their level, and nothing says there's another.
  const context = await browser.newContext({ baseURL });
  const clerk = await context.newPage();
  try {
    await signIn(clerk, "e2e_clerk");
    await clerk.goto("/explore?search=quokka");
    await expect(clerk.getByRole("group", { name: "In documents and email" }).getByRole("button")).toHaveCount(1);
    await expect(clerk.locator("main")).not.toContainText("board paper");
    await shoot(clerk, "explore-clerk");
    await clerk.keyboard.press("Control+k");
    await clerk.getByRole("combobox", { name: "Search" }).fill("quokka");
    const theirs = clerk.getByRole("listbox", { name: "Found" }).getByRole("option");
    await expect(theirs.filter({ hasText: "Front desk handover.pdf" })).toBeVisible();
    await expect(theirs.filter({ hasText: "board paper" })).toHaveCount(0);
    for (const asked of [{ query: "quokka programme ends in spring" }, { query: "project is cancelled and kept quiet" }]) {
      expect(JSON.stringify(await call(clerk, "search", asked))).not.toMatch(/e2e-passages-hidden|programme ends/);
    }
  } finally {
    await context.close();
  }
});

test("A document is listed, opened and followed like any record, and never by someone below it", async ({ page, browser, baseURL }) => {
  await signIn(page);
  await makeClerk(page.request);
  const { levels, catalog } = (await me(page.request)) as { levels: string[]; catalog: { types: { name: string; builtin?: boolean }[] } };
  // On a record the clerk may read, whatever the sample's records are.
  const context = await browser.newContext({ baseURL });
  const clerk = await context.newPage();
  try {
    await signIn(clerk, "e2e_clerk");
    let on: { object: string } | undefined;
    for (const type of catalog.types.filter((ty) => !ty.builtin)) {
      const listed = await call(clerk, "query", { type: type.name, limit: 1 });
      if (listed.records?.length) {
        on = listed.records[0];
        break;
      }
    }
    expect(on, "the clerk can read a record").toBeTruthy();
    for (const d of [
      { id: "e2e-record-open", filename: "Narwhal delivery note.pdf", level: levels[1] },
      { id: "e2e-record-hidden", filename: "Narwhal board paper.docx", level: levels[levels.length - 1] },
    ]) {
      const kept = await call(page, "ingest_document", { ...d, source: "files", links: [{ object: on!.object }], chunks: [{ chunk_index: 0, page: 1, text: `What the ${d.filename} says.` }] });
      expect(kept.error, JSON.stringify(kept)).toBeUndefined();
    }

    // The list, a document's own page with what it's on beside it, and its text one click away.
    await page.goto(`/explore/Document?q=${encodeURIComponent(JSON.stringify({ text: "narwhal" }))}`);
    const rows = page.locator("main").getByText(/Narwhal (delivery note|board paper)/);
    await expect(rows).toHaveCount(2);
    await shoot(page, "list");
    await page.goto("/explore/Document/e2e-record-open");
    await expect(page.getByRole("heading", { level: 1 })).toHaveText("Narwhal delivery note.pdf");
    await expect(page.locator('[data-link="about"]')).toBeVisible();
    await page.getByRole("tab", { name: "Map" }).click();
    const graph = page.getByRole("region", { name: "Neighbourhood" }).locator(".graph-node");
    await expect(graph).toHaveCount(2);
    await shoot(page, "document");
    await page.getByRole("button", { name: "Read", exact: true }).click();
    await expect(page.getByRole("dialog")).toContainText("What the Narwhal delivery note.pdf says.");
    await page.getByRole("dialog").getByRole("button", { name: "Close" }).last().click();

    // Beside the record it's on.
    await page.goto(`/explore/${on!.object}`);
    await page.getByRole("tab", { name: "Map" }).click();
    await expect(graph.filter({ hasText: "Narwhal" })).toHaveCount(2);
    await shoot(page, "record");

    // The clerk has the one at their level, in the list, the count and the graph, and nothing says there's another.
    await clerk.goto("/explore/Document/e2e-record-open");
    await expect(clerk.getByRole("heading", { level: 1 })).toHaveText("Narwhal delivery note.pdf");
    await shoot(clerk, "document-clerk");
    await clerk.goto("/explore/Document/e2e-record-hidden");
    await expect(clerk.locator("[data-dossier-missing]")).toBeVisible();
    const around = await call(clerk, "neighbourhood", { object: on!.object });
    expect(JSON.stringify(around)).toContain("Narwhal delivery note");
    for (const [tool, args] of [["neighbourhood", { object: on!.object }], ["query", { type: "Document", limit: 200 }], ["search", { type: "Document", query: "narwhal" }]] as const) {
      expect(JSON.stringify(await call(clerk, tool, args))).not.toMatch(/e2e-record-hidden|board paper/);
    }
  } finally {
    await context.close();
  }
});
