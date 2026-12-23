// Settings' AI: a provider, more of its models, and what each job and agent uses. It runs after the rest, since while
// it does, the workspace's model is one that can't answer.

import { createServer } from "node:http";
import type { AddressInfo } from "node:net";
import { expect, test } from "@playwright/test";
import { signIn } from "./helpers";

test("A connected provider adds more of its models with the key it has, and each job and agent gets a default", async ({ page }) => {
  const keys = new Set<string>();
  const provider = createServer((request, response) => {
    keys.add(String(request.headers.authorization));
    response.setHeader("Content-Type", "application/json");
    response.end(JSON.stringify({ data: ["models/large", "models/small", "models/embed-one"].map((id) => ({ id })) }));
  });
  await new Promise<void>((done) => provider.listen(0, "127.0.0.1", done));
  try {
    await signIn(page);
    await page.goto("/settings?tab=ai");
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
