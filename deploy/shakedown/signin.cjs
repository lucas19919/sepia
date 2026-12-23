// Signs in to the shakedown's Sepia through Dex, in Edge, as a person would: Sepia's sign-in screen, its "Sign in with"
// button, Dex's login form, and back. Prints one line of JSON, the account Sepia then says is signed in, from /api/me.
// shakedown.py runs it, with the address and Dex's person in the environment; the password is never printed. Each step
// may take two minutes, since this PC is often busy building, and a failure says which step it was.
const path = require("path");
const { chromium } = require(path.join(__dirname, "..", "..", "app", "node_modules", "@playwright", "test"));

let step = "starting Edge";

(async () => {
  const sepia = process.env.SHAKEDOWN_SEPIA;
  const browser = await chromium.launch({ channel: process.env.E2E_BROWSER ?? "msedge", headless: true });
  try {
    const page = await browser.newPage();
    page.setDefaultTimeout(120000);
    step = "opening Sepia's sign-in screen";
    await page.goto(sepia + "/", { waitUntil: "domcontentloaded" });
    step = "pressing its Sign in with button";
    await page.locator('a[href="/api/sign-in/oidc"]').click();
    await page.waitForURL(/\/dex\//, { waitUntil: "domcontentloaded" });
    step = "signing in at Dex";
    await page.locator("#login").fill(process.env.SHAKEDOWN_DEX_LOGIN);
    await page.locator("#password").fill(process.env.SHAKEDOWN_DEX_PASSWORD);
    await page.locator("#submit-login").click();
    step = "coming back to Sepia from Dex";
    await page.waitForURL((url) => url.href.startsWith(sepia) && !url.pathname.startsWith("/api/"), { waitUntil: "domcontentloaded" });
    if (page.url().includes("sign_in_problem")) throw new Error("Sepia refused the sign-in: " + new URL(page.url()).searchParams.get("sign_in_problem"));
    const me = await page.evaluate(async () => (await fetch("/api/me", { credentials: "same-origin" })).json());
    console.log(JSON.stringify({ id: me.id, role: me.role, level: me.level, may_manage: me.may_manage }));
  } finally {
    await browser.close();
  }
})().catch((e) => {
  console.log(JSON.stringify({ error: `${step}: ${String(e.message || e).split("\n")[0].slice(0, 300)}` }));
  process.exit(1);
});
