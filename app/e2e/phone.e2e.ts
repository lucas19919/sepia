// On a phone, 390 px wide: no page slides sideways, and nothing a person taps or reads is cut off, unless the box
// it's in scrolls to it.

import { expect, test, type Page } from "@playwright/test";
import { catalog, signIn } from "./helpers";

function cutOff(page: Page): Promise<string[]> {
  return page.evaluate(() => {
    const out = new Set<string>();
    const width = document.documentElement.clientWidth;
    for (const el of [document.scrollingElement!, ...Array.from(document.querySelectorAll("main, .wb, .pane"))]) {
      const style = getComputedStyle(el);
      if (el.scrollWidth > el.clientWidth + 1 && (el === document.scrollingElement || /auto|scroll/.test(style.overflowX))) {
        out.add(`${el.tagName.toLowerCase()}.${el.className} slides sideways, by ${el.scrollWidth - el.clientWidth} px`);
      }
    }
    const scrolls = (el: Element) => {
      for (let at = el.parentElement; at && at !== document.body; at = at.parentElement) {
        if (/auto|scroll/.test(getComputedStyle(at).overflowX) && at.scrollWidth > at.clientWidth) return true;
      }
      return false;
    };
    for (const el of Array.from(document.querySelectorAll("a, button, input, select, textarea, h1, h2, h3, [role=tab], [role=radio], td, th"))) {
      const style = getComputedStyle(el);
      const box = el.getBoundingClientRect();
      if (style.visibility === "hidden" || Number(style.opacity) === 0 || box.width < 2 || box.height < 2) continue;
      if (el.closest("[aria-hidden=true], .sr-only") || scrolls(el)) continue;
      if (box.right > width + 1 || box.left < -1) {
        out.add(`${el.tagName.toLowerCase()} "${(el.textContent || el.getAttribute("aria-label") || "").trim().slice(0, 40)}" runs from ${Math.round(box.left)} to ${Math.round(box.right)} px`);
      }
    }
    // A row that slides still shows what's open in it.
    for (const el of Array.from(document.querySelectorAll(".frame-tab.on, .subnav-item.active"))) {
      const box = el.getBoundingClientRect();
      const row = el.closest(".tabstrip, .subnav-rail")!.getBoundingClientRect();
      if (box.left < row.left - 1 || box.right > row.right + 1) out.add(`"${el.textContent!.trim()}" is open, but slid out of its row`);
    }
    return Array.from(out);
  });
}

test("every page fits a phone", async ({ page }) => {
  test.setTimeout(150_000);
  await signIn(page);
  const own = (await catalog(page)).find((t) => !t.builtin)!;
  await page.setViewportSize({ width: 390, height: 844 });
  const pages = [
    "/", "/decisions", "/explore", `/explore/${own.name}`, "/build", "/build/sources", "/build/uploads", "/build/ontology",
    `/build/ontology/${own.name}`, "/build/apps", "/build/agents", "/build/tools", "/build/systems", "/settings", "/guide",
  ];
  const wrong: string[] = [];
  for (const path of pages) {
    await page.goto(path);
    await expect(page.locator("main")).toBeVisible();
    await page.waitForLoadState("networkidle", { timeout: 8_000 }).catch(() => {});
    if (process.env.PHONE_SHOTS) await page.screenshot({ path: `${process.env.PHONE_SHOTS}/${path.replace(/\W+/g, "-") || "home"}.png` });
    for (const problem of await cutOff(page)) wrong.push(`${path}: ${problem}`);
  }
  expect(wrong, wrong.join("\n")).toEqual([]);
});
