// PDFs dropped where spreadsheets are. The model is a small server of this test's own, so what it's sent can be checked:
// a model below a file gets nothing of it, and someone below it sees no sign of it.

import { createServer } from "node:http";
import type { AddressInfo } from "node:net";
import { expect, test, type Locator, type Page } from "@playwright/test";
import { makeClerk, me, signIn } from "./helpers";

const shots = process.env.E2E_SHOTS;
const SEPIA = { "X-Sepia": "1" };

/** A one-page PDF with these lines on it as text. */
function pdf(name: string, lines: string[]) {
  const said = lines.map((l) => `(${l.replace(/[\\()]/g, "\\$&")}) Tj T*\n`).join("");
  const stream = `BT /F1 11 Tf 50 780 Td 16 TL\n${said}ET`;
  const objects = [
    "<< /Type /Catalog /Pages 2 0 R >>",
    "<< /Type /Pages /Count 1 /Kids [4 0 R] >>",
    "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>",
    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources << /Font << /F1 3 0 R >> >> /Contents 5 0 R >>",
    `<< /Length ${stream.length} >>\nstream\n${stream}\nendstream`,
  ];
  let out = "%PDF-1.4\n";
  const at = objects.map((o, i) => {
    const here = out.length;
    out += `${i + 1} 0 obj\n${o}\nendobj\n`;
    return here;
  });
  const xref = out.length;
  out += `xref\n0 ${objects.length + 1}\n0000000000 65535 f \n${at.map((a) => `${String(a).padStart(10, "0")} 00000 n \n`).join("")}trailer\n<< /Size ${objects.length + 1} /Root 1 0 R >>\nstartxref\n${xref}\n%%EOF\n`;
  return { name, mimeType: "application/pdf", buffer: Buffer.from(out, "latin1") };
}

/** Drops files on an element, as files dragged from the desktop do. */
async function dropOn(page: Page, selector: string, files: { name: string; buffer: Buffer }[]) {
  const data = await page.evaluateHandle((all) => {
    const transfer = new DataTransfer();
    for (const [name, text] of all) transfer.items.add(new File([Uint8Array.from(atob(text), (c) => c.charCodeAt(0))], name, { type: "application/pdf" }));
    return transfer;
  }, files.map((f) => [f.name, f.buffer.toString("base64")]));
  await page.dispatchEvent(selector, "dragover", { dataTransfer: data });
  await page.dispatchEvent(selector, "drop", { dataTransfer: data });
}

/** A documents model that finds a due date in words, and says a page of photos is nothing the model has. */
async function reader() {
  const heard: string[] = [];
  const server = createServer((request, response) => {
    let body = "";
    request.on("data", (chunk) => (body += chunk));
    request.on("end", () => {
      heard.push(body);
      const asked = JSON.parse(JSON.parse(body).messages.at(-1).content);
      // What it's also asked, such as what a document says about a record, has no types, and it says nothing to that.
      const type = asked.types?.[0];
      const due = type?.fields.find((f: { field: string }) => f.field.includes("due"))?.field;
      const text: string = (asked.document?.passages ?? []).map((p: { text: string }) => p.text).join("\n");
      const answer = type && text.includes("within 30 days")
        ? { type: type.type, fields: { [due]: { value: "2026-07-04", passage: 0, words: "within 30 days", sure: 0.88 } } }
        : { type: null, fields: {} };
      response.setHeader("Content-Type", "application/json");
      response.end(JSON.stringify({ id: "1", object: "chat.completion", model: "reader", choices: [{ index: 0, message: { role: "assistant", content: JSON.stringify(answer) }, finish_reason: "stop" }], usage: { prompt_tokens: 10, completion_tokens: 5, total_tokens: 15 } }));
    });
  });
  await new Promise<void>((done) => server.listen(0, "127.0.0.1", done));
  return { url: `http://127.0.0.1:${(server.address() as AddressInfo).port}/v1`, heard, close: () => server.close() };
}

const row = (at: Locator | Page, name: string) => at.locator(`[data-file="${name}"]`);

test("Files of every kind dropped together: documents are read, a table is a spreadsheet, and what can't be read says why", async ({ page }) => {
  await signIn(page);
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto("/build/data?view=uploads");
  await expect(page.locator("[data-uploads]")).toBeVisible();
  const stamp = Date.now().toString(36);
  const text = (name: string, said: string) => ({ name, buffer: Buffer.from(said) });
  await dropOn(page, "[data-uploads]", [
    text(`Note ${stamp}.txt`, "Call the harbour master about the crane.\nShe is in until four."),
    text(`Page ${stamp}.html`, "<h1>Opening hours</h1><p>The quay is open from six.</p>"),
    text(`Offer ${stamp}.doc`, "an old Word file"),
    text(`Stock ${stamp}.txt`, "part\tcount\nbolt\t12\nnut\t7"),
  ]);
  const queue = page.locator(".pdf-drop");
  // The text with columns is a table, so it's planned as one.
  const sheet = page.locator('[data-sheet="sheet-drop"]');
  await expect(sheet).toContainText(`Stock ${stamp}.txt`);
  await page.keyboard.press("Escape");
  await expect(row(queue, `Note ${stamp}.txt`)).toContainText("Doesn't fit a type", { timeout: 30_000 });
  await expect(row(queue, `Page ${stamp}.html`)).toContainText("Doesn't fit a type", { timeout: 30_000 });
  await expect(row(queue, `Offer ${stamp}.doc`)).toContainText("older Word file");
  if (shots) await page.screenshot({ path: `${shots}/files-mixed.png`, animations: "disabled" });
  for (const name of [`Note ${stamp}.txt`, `Page ${stamp}.html`, `Offer ${stamp}.doc`]) {
    await queue.getByRole("button", { name: `Remove ${name}` }).click();
    await expect(row(queue, name)).toHaveCount(0);
  }
});

test("Dropped PDFs: one becomes a type, the rest wait in their dropper's Decisions beside their pages, and nothing reaches who's below a file", async ({ page, browser, baseURL }, info) => {
  test.setTimeout(300_000);
  const shoot = async (of: Page, name: string) => {
    if (shots) await of.screenshot({ path: `${shots}/pdf-${name}-${info.project.name}.png`, animations: "disabled" });
  };
  await signIn(page);
  await makeClerk(page.request);
  await page.setViewportSize({ width: 1440, height: 900 });
  const settings = async (data: Record<string, unknown>) => {
    const said = await (await page.request.post("/api/settings", { headers: SEPIA, data })).json();
    expect(said.error, JSON.stringify(said)).toBeUndefined();
  };
  const levels: string[] = (await me(page.request)).levels;
  const compartments: string[] = (await me(page.request)).compartments;
  const ctx = await browser.newContext({ baseURL });
  const clerk = await ctx.newPage();
  await signIn(clerk, "e2e_clerk");
  await clerk.setViewportSize({ width: 1440, height: 900 });
  // Customers for the PDFs to name.
  const customers = (await (await page.request.post("/tools/query", { headers: SEPIA, data: { type: "Customer", limit: 200 } })).json()).records as { title: string | { untrusted_text: string } }[];
  const names = customers.map((c) => (typeof c.title === "string" ? c.title : c.title.untrusted_text));
  // One name, one customer: two customers share some, and a file that names those is left for a person to say which.
  const called = async (name: string) => (await (await page.request.post("/tools/query", { headers: SEPIA, data: { type: "Customer", filter: `name == ${JSON.stringify(name)}`, limit: 5 } })).json()).total as number;
  const plain = [...new Set(names.filter((n) => /^[\w .-]{4,30}$/.test(n)))];
  let [customer, shared] = ["", ""];
  for (const n of plain) {
    if (customer && shared) break;
    if (names.filter((x) => x === n).length > 1) shared ||= n;
    else if (!customer && (await called(n)) === 1) customer = n;
  }
  expect([customer, shared].every(Boolean), JSON.stringify(names)).toBeTruthy();

  const stamp = Date.now().toString(36);
  // A fresh sample takes the plain name, and one this ran on before a name of its own.
  const taken = (await me(page.request)).catalog.types.some((x: { name: string }) => x.name === "SupplierBill");
  const type = taken ? `SupplierBill${stamp}` : "SupplierBill";
  const bill = (number: string, amount: string, more: string[] = [], from = customer) => [from, "14 Harbour Road", "", "Invoice", "", `Bill number: ${number}`, `Customer: ${from}`, "Issued on: 4 June 2026", ...more, `Amount: ${amount}`, "", "Paper and toner for June"];
  const model = await reader();
  try {
    // One picked from Sources' Import, which takes it to Uploads: nothing in the model is a bill, so a type is drafted from it, and it's read again.
    await page.goto("/build/data");
    const choosing = page.waitForEvent("filechooser");
    await page.getByRole("button", { name: "Import" }).click();
    await (await choosing).setFiles([pdf("Scan_0412.pdf", bill("NW-0412", "EUR 1,240.00", ["Due date: 18 June 2026"]))]);
    const queue = page.locator(".pdf-drop");
    await expect(row(queue, "Scan_0412.pdf")).toContainText("Doesn't fit a type", { timeout: 60_000 });
    await shoot(page, "no-type");
    await row(queue, "Scan_0412.pdf").getByRole("button", { name: "Draft a type from it" }).click();
    const draft = page.locator('[data-sheet="pdf-draft"]');
    await expect(draft.locator("[data-field]")).toHaveCount(5, { timeout: 30_000 });
    await draft.locator("[data-type-name]").fill(type);
    await draft.getByRole("combobox", { name: "Who can see it" }).click();
    await page.getByRole("option", { name: new RegExp(`^${levels[1]}$`, "i") }).click();
    const suggested = draft.getByRole("button", { name: "Link them" });
    if (await suggested.count()) await suggested.click();
    else {
      await draft.locator('[data-field="Customer"]').getByRole("combobox").click();
      await page.getByRole("option", { name: "a customer" }).click();
    }
    await shoot(page, "draft");
    await draft.getByRole("button", { name: `Create ${type}` }).click();
    await expect(draft).toHaveCount(0, { timeout: 180_000 });
    // Read into its type, it's in the list below, waiting in Decisions, where it's taken off again.
    await expect(queue).toHaveCount(0, { timeout: 30_000 });
    const waits = page.locator("[data-uploads] tr", { hasText: "Scan_0412.pdf" });
    await expect(waits).toContainText("In Decisions");
    await waits.click();
    const file = (name: string) => page.locator(`[data-file-decision="${name}"]`);
    await expect(file("Scan_0412.pdf")).toBeVisible({ timeout: 30_000 });
    // Taking it off is for good, so its key only picks the button.
    await page.keyboard.press("d");
    await expect(file("Scan_0412.pdf").getByRole("button", { name: "Remove" })).toBeFocused();
    await page.keyboard.press("Enter");
    await expect(file("Scan_0412.pdf")).toHaveCount(0);

    // The model for documents may read up to the clerk's level. On the type's list, several dropped together.
    await settings({ do: "add_endpoint", id: `reader-${stamp}`, url: model.url, model: "reader", runs: "inside", highest_level: levels[1], compartments });
    await settings({ do: "assign", id: `reader-${stamp}`, job: "documents" });
    await page.goto(`/explore/${type}`);
    await expect(page.locator(".explore-list")).toBeVisible();
    const secret = `Zephyr-${stamp}.pdf`;
    await dropOn(page, ".explore-list", [
      pdf("Invoice_0413.pdf", bill("NW-0413", "EUR 1,240.00", ["Please pay within 30 days"])),
      pdf("Invoice_0414.pdf", bill("NW-0414", "EUR 86.50", ["Due date: 19 June 2026"])),
      pdf("Rechnung_0077.pdf", bill("NW-0415", "EUR 512.00", ["Due date: 20 June 2026"], shared)),
      pdf("Invoice_0416.pdf", bill("NW-0416", "EUR 340.00", ["Due date: 21 June 2026"])),
      pdf(secret, ["Confidential", ...bill("ZM-7781", "EUR 9,900.00", ["Due date: 1 July 2026"])]),
      pdf("Scan_0091.pdf", ["Confidential", customer, "Statement of the audit, for the board", "Balance to be agreed"]),
    ]);
    await expect(queue.locator('[data-ready="5"]')).toBeVisible({ timeout: 90_000 });
    // One nothing cleared for it could read stays here, with why.
    await expect(row(queue, "Scan_0091.pdf")).toContainText(new RegExp(`can see up to ${levels[1]}, so nothing was sent to it`, "i"));
    expect(model.heard.join(""), "the model below the file was sent nothing of it").not.toMatch(/Scan_0091|Statement of the audit|Zephyr|ZM-7781/);
    await shoot(page, "dropped");
    await queue.locator("[data-ready]").click();
    await expect(page.locator("[data-choice]")).toHaveCount(5);
    await shoot(page, "waiting");

    // Each opens with its page: a labelled value needs no look, one the model worked out does, and each lights up with the
    // words it was read from, from either side.
    const open = async (name: string) => {
      await page.locator("[data-choice]", { hasText: name }).click();
      await expect(file(name)).toBeVisible();
      return file(name);
    };
    const first = await open("Invoice_0413.pdf");
    const due = first.locator('[data-field="due_date"], [data-field="due"], [data-field="due_on"]');
    await expect(due).toContainText("Check this");
    await expect(first.locator('[data-field="amount"]')).not.toContainText("Check this");
    await due.locator(".pdf-pick").click();
    await expect(due).toContainText("88% sure");
    await expect(first.locator(".pdf-q.on")).toHaveText("within 30 days");
    await shoot(page, "review");
    await page.getByRole("button", { name: "Full screen" }).click();
    await shoot(page, "review-full");
    await first.locator('.pdf-q[data-q="amount"]').click();
    await expect(first.locator('[data-field="amount"]')).toContainText("Read word for word.");
    await first.getByRole("button", { name: /^Make / }).click();
    await expect(page.locator("[data-choice]")).toHaveCount(4, { timeout: 30_000 });
    // The next opens in full screen too. The list is beside it again from the side.
    await page.getByRole("button", { name: "Back to the side" }).click();

    // One whose customer is two customers' name, which the person says.
    const second = await open("Rechnung_0077.pdf");
    const who = second.locator('[data-field="customer"]');
    await expect(who).toContainText("Not matched");
    await who.locator(".pdf-pick").click();
    await who.getByRole("button", { name: "Customer" }).last().click();
    await page.getByRole("combobox", { name: "Search" }).fill(shared);
    await expect(page.getByRole("option").filter({ hasText: shared }).nth(1)).toBeVisible();
    await shoot(page, "pick");
    await page.getByRole("option").filter({ hasText: shared }).first().click();
    await expect(who).toContainText("Changed by you.");
    await second.getByRole("button", { name: /^Make / }).click();
    await expect(page.locator("[data-choice]")).toHaveCount(3, { timeout: 30_000 });

    // The clerk, who may read two of these three and make a bill, is told of none before they're records.
    const nothing = async (of: Page) => expect(await of.locator("body").innerText()).not.toMatch(/Zephyr|ZM-7781|Scan_0091/);
    const theirs = await (await clerk.request.post("/tools/decisions", { headers: SEPIA, data: { kind: "files" } })).json();
    expect(theirs.choices).toEqual([]);
    await clerk.goto("/decisions");
    await expect(clerk.getByRole("heading", { level: 1, name: "Decisions" })).toBeVisible();
    await expect(clerk.locator(".page[data-loaded]")).toBeVisible();
    await nothing(clerk);
    await expect(clerk.locator('[data-group="check/files"]')).toHaveCount(0);

    // The rest are ticked and accepted together.
    for (const box of await page.locator("[data-choice]").getByRole("checkbox").all()) if (!(await box.isChecked())) await box.click();
    await page.getByRole("button", { name: "Accept 3" }).click();
    await expect(page).not.toHaveURL(/check\/files/, { timeout: 30_000 });

    // All five are records, and the marked one kept its file's level: the clerk's list has four.
    const count = async (of: Page) => ((await (await of.request.post("/tools/query", { headers: SEPIA, data: { type, limit: 20 } })).json()).records as unknown[]).length;
    expect([await count(page), await count(clerk)]).toEqual([5, 4]);
    await clerk.goto(`/explore/${type}`);
    await expect(clerk.locator(".explore-list")).toContainText("NW-0414");
    await expect(clerk.locator(".pdf-drop")).toHaveCount(0);
    await nothing(clerk);
    await shoot(clerk, "list-clerk");

    // Uploads keeps every file its person brought in, with what it became.
    await page.goto("/build/data?view=uploads");
    await expect(page.locator("[data-uploads] tr", { hasText: secret }).locator("a")).toHaveAttribute("href", new RegExp(`^/explore/${type}/`));
    await shoot(page, "uploads");
  } finally {
    await page.request.post("/api/settings", { headers: SEPIA, data: { do: "unassign", job: "documents" } });
    await page.request.post("/api/setups", { headers: SEPIA, data: { do: "disconnect", name: `reader-${stamp}` } });
    model.close();
    await ctx.close();
  }
});
