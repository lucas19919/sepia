// Agents' Models: a provider, more of its models, and what each job and agent uses. It runs after the rest, since while
// it does, the workspace's model is one that can't answer.

import { createServer } from "node:http";
import type { AddressInfo } from "node:net";
import { expect, test } from "@playwright/test";
import { signIn } from "./helpers";

test("A connected provider adds more of its models with the key it has, and each job and agent gets a default", async ({ page }) => {
  const keys = new Set<string>();
  // A vector from a text's words, so texts that share words are close, as Sepia checks before it takes one for search.
  const vector = (text: string) => {
    const at = new Array<number>(64).fill(0.01);
    for (const word of text.toLowerCase().match(/\p{L}+/gu) ?? []) at[[...word].reduce((sum, c) => (sum * 31 + c.charCodeAt(0)) % 64, 7)] += 1;
    return at;
  };
  const provider = createServer((request, response) => {
    keys.add(String(request.headers.authorization));
    response.setHeader("Content-Type", "application/json");
    let said = "";
    request.on("data", (part) => (said += part));
    request.on("end", () => {
      const body = said ? JSON.parse(said) : {};
      const answer = request.url?.endsWith("/embeddings")
        ? { data: [body.input].flat().map((text: string, index: number) => ({ index, embedding: vector(text) })) }
        : request.url?.endsWith("/rerank")
          ? { results: body.documents.map((text: string, index: number) => ({ index, relevance_score: vector(body.query).reduce((sum, v, i) => sum + Math.min(v, vector(text)[i]), 0) })) }
          : { data: ["models/large", "models/small", "models/embed-one", "models/rerank-one"].map((id) => ({ id })) };
      response.end(JSON.stringify(answer));
    });
  });
  await new Promise<void>((done) => provider.listen(0, "127.0.0.1", done));
  try {
    await signIn(page);
    // The address models had in Settings still leads to them.
    await page.goto("/settings?tab=ai");
    await expect(page).toHaveURL(/\/build\/agents\?view=models$/);
    await page.locator('[data-setup="other"]').click();
    const sheet = page.locator("aside.setup-sheet");
    await sheet.getByLabel("Address").fill(`http://127.0.0.1:${(provider.address() as AddressInfo).port}/v1`);
    await sheet.getByLabel("Key", { exact: false }).last().fill("sk-e2e-provider");
    await sheet.getByRole("button", { name: "Check" }).click();
    await sheet.getByRole("button", { name: "Add model" }).click();
    await sheet.getByRole("button", { name: "Done" }).click();

    await page.locator("[data-provider]").click();
    await expect(sheet.locator("[data-model]")).toHaveCount(1);
    await sheet.getByRole("button", { name: "Add a model" }).click();
    await page.getByRole("option", { name: "embed-one" }).click();
    await expect(sheet.locator("[data-model]")).toHaveCount(2);
    await sheet.getByRole("button", { name: "Add a model" }).click();
    await page.getByRole("option", { name: "small" }).click();
    await expect(sheet.locator("[data-model]")).toHaveCount(3);
    await sheet.getByRole("button", { name: "Add a model" }).click();
    await page.getByRole("option", { name: "rerank-one" }).click();
    await expect(sheet.locator("[data-model]")).toHaveCount(4);
    expect([...keys]).toEqual(["Bearer sk-e2e-provider"]);
    await expect(sheet).not.toContainText("sk-e2e-provider");
    await sheet.getByRole("button", { name: "Close" }).click();

    // What each job uses is a tile, and its sheet picks from the models of the right kind.
    const job = (id: string) => page.locator(`button[data-job="${id}"]`);
    const pick = (name: string | RegExp) => sheet.getByRole("radio", { name });
    await expect(job("agents")).toContainText("large");
    await job("agents").click();
    await expect(pick("embed-one")).toHaveCount(0);
    await pick("small").click();
    await expect(pick("small")).toBeChecked();
    await sheet.getByRole("button", { name: "Close" }).click();
    await expect(job("agents")).toContainText("small");
    await page.reload();
    await expect(job("agents")).toContainText("small");
    await expect(job("copilot")).toContainText("large");

    // Reranking picks from its own kind, and says how much it reads, or is off.
    await job("reranking").click();
    await expect(pick("large")).toHaveCount(0);
    await pick("rerank-one").click();
    await expect(pick("rerank-one")).toBeChecked();
    await sheet.getByLabel("Passages it reads").click();
    await page.getByRole("option", { name: "Top 20" }).click();
    await page.reload();
    await expect(pick("rerank-one")).toBeChecked();
    await expect(sheet.getByLabel("Passages it reads")).toContainText("Top 20");
    await pick("Off").click();
    await expect(sheet.getByLabel("Passages it reads")).toHaveCount(0);
    await sheet.getByRole("button", { name: "Close" }).click();
    await expect(job("reranking")).toContainText("Off");

    // Scans are only read on this machine: no provider's model is offered, and it can be off.
    await expect(page.locator("[data-machine]")).toContainText("Scans");
    await job("scans").click();
    await expect(pick("large")).toHaveCount(0);
    await expect(pick("rerank-one")).toHaveCount(0);
    await pick("Off").click();
    await expect(pick("Off")).toBeChecked();
    await page.goto("/build/agents?view=models");
    await expect(job("scans")).toContainText("Off");

    // The copilot's box offers the models that answer, and keeps the one picked.
    const chosen = page.locator(".composer [data-model]");
    await page.getByRole("button", { name: "Ask", exact: true }).first().click();
    await chosen.click();
    await expect(page.getByRole("menuitem", { name: /embed-one/ })).toHaveCount(0);
    await page.getByRole("menuitem", { name: /small/ }).click();
    await expect(chosen).toContainText("small");
    await page.reload();
    if (!(await chosen.isVisible())) await page.getByRole("button", { name: "Ask", exact: true }).first().click();
    await expect(chosen).toContainText("small");
    await page.goto("/build/agents?view=models");

    // What an agent or a draft picks from: the models that answer, with the one agents use by default, and none for search.
    const { endpoints } = (await (await page.request.get("/api/ai/endpoints")).json()) as { endpoints: { model: string; jobs: string[] }[] };
    expect(endpoints.map((e) => e.model).sort()).toEqual(["models/large", "models/small"]);
    expect(endpoints.find((e) => e.jobs.includes("agents"))?.model).toBe("models/small");

    await page.locator("[data-provider]").click();
    await sheet.getByRole("button", { name: "Disconnect" }).click();
    await sheet.getByRole("button", { name: "Disconnect, and delete its key" }).click();
    await expect(page.locator("[data-provider]")).toHaveCount(0);
  } finally {
    provider.close();
  }
});
