// On a phone, 390 px wide: no page slides sideways, and nothing a person taps or reads is cut off, unless the box
// it's in scrolls to it. A page's cards and bars share one edge, 16 px in, and a tile holds all its words.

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
    return Array.from(out);
  });
}

/** What doesn't keep the page's edge, and what spills out of its tile. */
function offEdge(page: Page): Promise<string[]> {
  return page.evaluate(() => {
    const out: string[] = [];
    const width = document.documentElement.clientWidth;
    const named = (el: Element) => `.${Array.from(el.classList).join(".")} "${(el.textContent ?? "").trim().slice(0, 30)}"`;
    const outer = ".card, .bento, .setup-board, .explore-bar, .explore-find";
    for (const el of Array.from(document.querySelectorAll(outer))) {
      const box = el.getBoundingClientRect();
      if (box.width < 2 || el.parentElement!.closest(`${outer}, .sheet, .ui-dialog, .copilot-panel`) || el.matches(".sheet *")) continue;
      // Cards side by side share the edge between them, so each needs only one side on it.
      if (Math.abs(box.left - 16) > 1 && Math.abs(width - box.right - 16) > 1) out.push(`${named(el)} sits ${Math.round(box.left)} and ${Math.round(width - box.right)} px in`);
    }
    for (const tile of Array.from(document.querySelectorAll(".bento-tile"))) {
      const box = tile.getBoundingClientRect();
      for (const el of Array.from(tile.querySelectorAll("*"))) if (el.getBoundingClientRect().bottom > box.bottom + 1) { out.push(`${named(tile)} spills`); break; }
    }
    return out;
  });
}

/** Buttons beside a page's name that show only an icon. There's no pointing at one to be told what it does, so all but
 * the two everyone knows say it. */
function wordless(page: Page): Promise<string[]> {
  return page.evaluate(() => Array.from(document.querySelectorAll<HTMLElement>(":is(.page-head, .record-head, .explore-bar) .btn"))
    .filter((el) => el.offsetWidth > 0 && !el.innerText.trim() && !["More", "App settings"].includes(el.getAttribute("aria-label") ?? ""))
    .map((el) => `the button "${el.getAttribute("aria-label")}" shows only its icon`));
}

test("every page fits a phone", async ({ page }) => {
  test.setTimeout(150_000);
  await signIn(page);
  const own = (await catalog(page)).find((t) => !t.builtin)!;
  await page.setViewportSize({ width: 390, height: 844 });
  const pages = [
    "/", "/decisions", "/decisions/decided", "/explore", `/explore/${own.name}`, "/build", "/build/data?view=uploads", "/build/model",
    `/build/model/${own.name}`, "/build/apps", "/build/agents", "/build/agents/new", "/build/agents?view=models", "/build/agents?view=models&setup=fireworks", "/build/agents?view=training", "/build/agents?view=evals",
    "/build/data?view=tools", "/build/apps?view=systems", "/settings", "/settings?tab=me", "/settings?sheet=notifications", "/settings?tab=firm&sheet=firm", "/settings?tab=access",
    "/settings?tab=routing", "/settings?tab=spend", "/guide",
  ];
  const wrong: string[] = [];
  for (const path of pages) {
    await page.goto(path);
    await expect(page.locator("main")).toBeVisible();
    await page.waitForLoadState("networkidle", { timeout: 8_000 }).catch(() => {});
    if (process.env.PHONE_SHOTS) await page.screenshot({ path: `${process.env.PHONE_SHOTS}/${path.replace(/\W+/g, "-") || "home"}.png` });
    for (const problem of [...await cutOff(page), ...await offEdge(page), ...await wordless(page)]) wrong.push(`${path}: ${problem}`);
  }
  expect(wrong, wrong.join("\n")).toEqual([]);
});

test("a phone has its spaces along the bottom, a space's sections behind the card, and every place under More", async ({ page }) => {
  await signIn(page);
  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto("/build/model");
  const spaces = page.getByRole("navigation", { name: "Spaces" });
  const sheet = page.locator(".ui-bottom");
  const tab = (name: string | RegExp) => page.locator(".phone-tab").and(page.getByLabel(name));
  await expect(spaces.locator(":scope > a")).toHaveCount(4);
  for (const name of ["Home", /^Decisions/, "Explore", "Build"]) await expect(tab(name)).toBeVisible();
  const bar = (await spaces.boundingBox())!;
  expect(Math.round(bar.y + bar.height)).toBe(844);

  // The page's name slides the card down off the space's sections, and going to one slides it back.
  const cardTop = () => page.evaluate(() => Math.round(document.querySelector(".main")!.getBoundingClientRect().top));
  const top = await cardTop();
  const sections = page.getByRole("navigation", { name: "Build" });
  await page.locator("button.phone-title").click();
  await expect(page.locator("button.phone-title")).toHaveAttribute("aria-expanded", "true");
  await expect.poll(cardTop).toBeGreaterThan(top + 100);
  await sections.getByRole("link", { name: "Agents" }).click();
  await expect(page).toHaveURL(/\/build\/agents$/);
  await expect.poll(cardTop).toBe(top);

  // A tap on the card does the same, and goes nowhere.
  await page.locator("button.phone-title").click();
  await expect.poll(cardTop).toBeGreaterThan(top + 100);
  await page.mouse.click(195, 700);
  await expect.poll(cardTop).toBe(top);
  await expect(page).toHaveURL(/\/build\/agents$/);

  // Search is there too: its question first, then the card goes down off what it finds and stays there while typing.
  const search = page.locator(".phone-top").getByRole("button", { name: "Search" });
  await search.click();
  await expect(page.locator(".phone-search input")).toBeFocused();
  await expect.poll(cardTop).toBeGreaterThan(top + 40);
  await page.keyboard.type("a");
  // All the way down leaves 96px of the card, over the bar.
  const down = 844 - 56 - 96;
  await expect.poll(cardTop).toBe(down);
  await page.keyboard.type("b");
  await expect(page.locator(".phone-drawer").getByRole("option").last()).toContainText("“ab”");
  expect(await cardTop()).toBe(down);
  await page.keyboard.press("Escape");
  await expect.poll(cardTop).toBe(top);

  // More holds every place as a tile.
  await tab("More").click();
  for (const name of ["Home", "Settings", "Guide"]) await expect(sheet.getByRole("link", { name })).toBeVisible();
  expect((await cutOff(page)).join("\n")).toBe("");

  // The bar stays under the sheet, and still works: a space goes there, and More again closes it.
  const under = () => page.evaluate(() => {
    const bar = document.querySelector(".phone-tabs")!;
    const box = bar.getBoundingClientRect();
    return { ontop: bar.contains(document.elementFromPoint(box.width / 2, box.top + 4)), gap: Math.round(box.top - document.querySelector(".ui-bottom")!.getBoundingClientRect().bottom) };
  });
  await expect.poll(under).toEqual({ ontop: true, gap: 0 });
  await tab("More").click();
  await expect(sheet).toHaveCount(0);
  await tab("More").click();
  await expect(sheet).toBeVisible();
  await tab("Explore").click();
  await expect(page).toHaveURL(/\/explore$/);
  await expect(sheet).toHaveCount(0);

  // So it does under the copilot and a record, which fill the screen above it.
  const stands = (what: string) => page.evaluate((selector) => {
    const bar = document.querySelector(".phone-tabs")!.getBoundingClientRect();
    const over = document.querySelector(selector)?.getBoundingClientRect();
    return { shown: Boolean(document.elementFromPoint(bar.width / 2, bar.top + 4)?.closest(".phone-tabs")), gap: over && Math.round(bar.top - over.bottom) };
  }, what);
  await page.locator(".phone-top").getByRole("button", { name: "Ask" }).click();
  await expect(page.locator(".composer")).toBeVisible();
  await expect.poll(() => stands(".copilot-panel")).toEqual({ shown: true, gap: 0 });
  expect((await cutOff(page)).join("\n")).toBe("");
  await tab("Explore").click();
  await expect(page.locator(".copilot-panel")).toHaveCount(0);

  await page.locator("main .explore-type").first().click();
  await page.locator(".phone-row-open").first().click();
  await expect(page.locator(".sheet")).toBeVisible();
  await expect.poll(() => stands(".sheet")).toEqual({ shown: true, gap: 0 });
  await tab("Home").click();
  await expect(page.locator(".sheet")).toHaveCount(0);
});
