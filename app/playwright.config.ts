// Targeted browser tests: unseen runs the full suite; maritime, adventureworks and crm run only what proves
// domainless behaviour or uses their sample-specific story (sanctions matches, record actions, merged duplicates).
// `e2e/samples.sh` serves them.

import { defineConfig } from "@playwright/test";
import { existsSync, readdirSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";

/** Playwright's own headless shell, if any version of it is installed. It opens no windows, while Edge and Chrome show
 * every page of the tests in Alt-Tab. */
function headlessShell(): string | undefined {
  const root = join(process.env.LOCALAPPDATA ?? join(homedir(), ".cache"), "ms-playwright");
  if (!existsSync(root)) return undefined;
  const versions = readdirSync(root).filter((d) => d.startsWith("chromium_headless_shell-")).sort().reverse();
  return versions.flatMap((v) => [join(root, v, "chrome-headless-shell-win64", "chrome-headless-shell.exe"), join(root, v, "chrome-headless-shell-linux64", "chrome-headless-shell")]).find(existsSync);
}

const browser = process.env.E2E_BROWSER_PATH ?? (process.env.E2E_BROWSER ? undefined : headlessShell());

export default defineConfig({
  testDir: "e2e",
  testMatch: "**/*.e2e.ts",
  timeout: 60_000,
  expect: { timeout: 15_000 },
  workers: 2,
  reporter: [["list"], ["html", { open: "never" }]],
  use: browser
    ? { launchOptions: { executablePath: browser }, headless: true }
    : { channel: process.env.E2E_BROWSER ?? "msedge", headless: true },
  projects: [
    // Full suite on unseen; apps, proposal and providers run after, because the first two publish new model versions and a provider changes the workspace's model.
    {
      name: "unseen",
      testIgnore: ["**/apps.e2e.ts", "**/providers.e2e.ts", "**/quote.e2e.ts", "**/erasure.e2e.ts", "**/proposal.e2e.ts"],
      teardown: "unseen apps",
      use: { baseURL: process.env.E2E_UNSEEN ?? "http://127.0.0.1:8791" },
    },
    {
      name: "unseen apps",
      testMatch: ["**/apps.e2e.ts", "**/proposal.e2e.ts", "**/providers.e2e.ts"],
      // One at a time, since proposal and providers both change which model does what.
      workers: 1,
      use: { baseURL: process.env.E2E_UNSEEN ?? "http://127.0.0.1:8791" },
    },
    // Domainless check + maritime's cross-type sanctions matches.
    {
      name: "maritime",
      testMatch: ["**/core.e2e.ts", "**/explore.e2e.ts", "**/decisions.e2e.ts"],
      use: { baseURL: process.env.E2E_MARITIME ?? "http://127.0.0.1:8792" },
    },
    // Record actions walk + multi-step link following + alike records acted on together, which only this sample has. It's
    // the one that runs dark, so every check of the look is made in both.
    {
      name: "adventureworks",
      metadata: { walk: "actions" },
      testMatch: ["**/system.e2e.ts", "**/explore.e2e.ts", "**/quote.e2e.ts", "**/passages.e2e.ts", "**/facts.e2e.ts", "**/decisions.e2e.ts"],
      use: { baseURL: process.env.E2E_ADVENTUREWORKS ?? "http://127.0.0.1:8793", colorScheme: "dark" },
    },
    // Merged customer provenance + duplicate review & undo + erasing a customer, the sample that marks what's personal.
    {
      name: "crm",
      testMatch: ["**/explore.e2e.ts", "**/decisions.e2e.ts", "**/erasure.e2e.ts"],
      use: { baseURL: process.env.E2E_CRM ?? "http://127.0.0.1:8795" },
    },
  ],
});
