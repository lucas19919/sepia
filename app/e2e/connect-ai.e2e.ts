// A person's own AI connects by Sepia's address alone: it sends them here, they sign in and allow it, and it reads over
// MCP as them until they take it away.

import { createHash, randomBytes } from "node:crypto";
import { expect, test } from "@playwright/test";
import { signIn } from "./helpers";

const shots = process.env.E2E_SHOTS;
const BACK = "http://localhost:51234/callback";

test("An AI sends its person to sign in, is allowed, and reads over MCP until it's revoked", async ({ page, browser, baseURL }, info) => {
  // What the AI does itself: it finds out where to sign in, registers, and opens the browser.
  const ai = await browser.newContext({ baseURL });
  const knocked = await ai.request.post("/api/mcp", { data: {} });
  expect(knocked.status()).toBe(401);
  const resource = (await (await ai.request.get(/resource_metadata="([^"]+)"/.exec(knocked.headers()["www-authenticate"])![1])).json()) as { resource: string; authorization_servers: string[] };
  const server = (await (await ai.request.get(`${resource.authorization_servers[0]}/.well-known/oauth-authorization-server`)).json()) as Record<string, string>;
  const { client_id } = (await (await ai.request.post(server.registration_endpoint, { data: { client_name: "Claude Code", redirect_uris: ["http://localhost/callback"] } })).json()) as { client_id: string };
  const verifier = randomBytes(32).toString("base64url");
  const asked = new URLSearchParams({ response_type: "code", client_id, redirect_uri: BACK, state: "abc", code_challenge: createHash("sha256").update(verifier).digest("base64url"), code_challenge_method: "S256", resource: resource.resource });

  // The person signs in on the way, and sees who asks, as whom it acts and where it goes back to.
  await page.route(`${BACK}**`, (route) => route.fulfill({ contentType: "text/html", body: "Back in the AI" }));
  await page.goto(`${server.authorization_endpoint}?${asked}`);
  await page.getByLabel("Username").fill("e2e");
  await page.getByLabel("Password").fill(process.env.E2E_PASSWORD ?? "");
  await page.getByRole("button", { name: "Sign in" }).click();
  await expect(page.getByRole("heading", { level: 1, name: "Connect Claude Code" })).toBeVisible();
  await expect(page.locator("[data-back-to]")).toHaveText("An app on this computer");
  if (shots) {
    await page.waitForTimeout(1500);
    await page.screenshot({ path: `${shots}/connect-ai-${info.project.name}.png` });
    await page.setViewportSize({ width: 390, height: 844 });
    await page.screenshot({ path: `${shots}/connect-ai-phone-${info.project.name}.png` });
    await page.setViewportSize({ width: 1280, height: 720 });
  }
  await page.getByRole("button", { name: "Allow", exact: true }).click();
  await expect(page.getByText("Back in the AI")).toBeVisible();
  const back = new URL(page.url()).searchParams;
  expect([back.get("state"), back.get("iss")]).toEqual(["abc", server.issuer]);

  const given = (await (await ai.request.post(server.token_endpoint, { form: { grant_type: "authorization_code", code: back.get("code")!, client_id, redirect_uri: BACK, code_verifier: verifier, resource: resource.resource } })).json()) as { access_token: string };
  const says = () => ai.request.post("/api/mcp", { headers: { Authorization: `Bearer ${given.access_token}` }, data: { jsonrpc: "2.0", id: 1, method: "tools/call", params: { name: "orient", arguments: {} } } });
  expect((await (await says()).json()).result.isError).toBe(false);

  // It's in External tools, and ends there in one press.
  await signIn(page);
  await page.goto("/build/tools/mcp");
  const sheet = page.locator("aside.side-sheet");
  await expect(sheet.locator("[data-setup-line]")).toHaveText(`Set up Sepia with me: ${server.issuer}/setup.md`);
  if (shots) await page.waitForTimeout(800);
  if (shots) await page.screenshot({ path: `${shots}/connect-ai-sheet-${info.project.name}.png` });
  await page.goto("/build/tools");
  await page.locator('[data-connection^="token-"]', { hasText: "Claude Code" }).first().click();
  await expect(sheet.getByText("Acts as")).toBeVisible();
  if (shots) await page.waitForTimeout(800);
  if (shots) await page.screenshot({ path: `${shots}/connect-ai-made-${info.project.name}.png` });
  await sheet.getByRole("button", { name: "Revoke" }).click();
  await expect.poll(async () => (await says()).status()).toBe(401);
  await ai.close();
});
