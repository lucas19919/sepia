// Studio's Models: a provider, more of its models, and what each job and agent uses. It runs after the rest, since while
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
    await expect(page).toHaveURL(/\/build\/studio$/);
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

    // The first model answers and works for agents; the rest is chosen here.
    await expect(page.locator('[data-job="agents"]')).toContainText("large");
    await page.locator('[data-job="agents"] button').click();
    await expect(page.getByRole("option", { name: "embed-one" })).toHaveCount(0);
    await page.getByRole("option", { name: "small" }).click();
    await expect(page.locator('[data-job="agents"]')).toContainText("small");
    await page.reload();
    await expect(page.locator('[data-job="agents"]')).toContainText("small");
    await expect(page.locator('[data-job="copilot"]')).toContainText("large");

    // Search and reranking pick from their own kind, and reranking says how much it reads, or is off.
    const reranking = page.locator('[data-job="reranking"]');
    await reranking.getByLabel("Model for Reranking").click();
    await expect(page.getByRole("option", { name: "large" })).toHaveCount(0);
    await page.getByRole("option", { name: "rerank-one" }).click();
    await expect(reranking).toContainText("rerank-one");
    await reranking.getByLabel("Passages it reads").click();
    await page.getByRole("option", { name: "Top 20" }).click();
    await page.reload();
    await expect(reranking).toContainText("Top 20");
    await expect(reranking).toContainText("rerank-one");
    await reranking.getByLabel("Model for Reranking").click();
    await page.getByRole("option", { name: "Off" }).click();
    await expect(reranking).not.toContainText("Top");
    await page.reload();
    await expect(reranking).toContainText("Off");

    // Scans are only read on this machine: no provider's model is offered, and it can be off.
    await expect(page.locator("[data-machine]")).toContainText("Scans");
    const scans = page.locator('[data-job="scans"]');
    await scans.getByLabel("Model for Scans").click();
    await expect(page.getByRole("option", { name: "large" })).toHaveCount(0);
    await expect(page.getByRole("option", { name: "rerank-one" })).toHaveCount(0);
    await page.getByRole("option", { name: "Off" }).click();
    await page.reload();
    await expect(scans).toContainText("Off");

    // What an agent or a draft picks from: the models that answer, with the one agents use by default, and none for search.
    const { endpoints } = (await (await page.request.get("/api/ai/endpoints")).json()) as { endpoints: { model: string; jobs: string[] }[] };
    expect(endpoints.map((e) => e.model).sort()).toEqual(["models/large", "models/small"]);
    expect(endpoints.find((e) => e.jobs.includes("agents"))?.model).toBe("models/small");

    await page.locator("[data-provider]").click();
    await sheet.getByRole("button", { name: "Disconnect" }).click();
    await sheet.getByRole("button", { name: "Disconnect, and delete its key" }).click();
    await expect(page.locator('.setup-board[aria-label="Add a provider"]')).toBeVisible();
  } finally {
    provider.close();
  }
});
