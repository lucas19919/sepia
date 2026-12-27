// One walk of every screen, running each check in checks.ts on every page, so a failure says which check and where.
// AdventureWorks is the only sample with actions on records, so there it walks only what needs them (`metadata.walk`).

import { expect } from "@playwright/test";
import { contrast, layout, system, words } from "./checks";
import { signIn } from "./helpers";
import { everyView, type Part, test } from "./walk";

const CHECKS = [
  { name: "system", says: "every screen uses only the system's tokens and components", run: system },
  { name: "layout", says: "nothing on a screen touches its box, lies bare or is out of line", run: layout },
  { name: "contrast", says: "every screen has enough contrast and size", run: contrast },
  { name: "words", says: "no screen uses Sepia's internal words", run: words },
];

const shots = process.env.E2E_SHOTS;
let shot = 0;

test("every screen uses the system's tokens and components, has enough contrast and size, and none of Sepia's internal words", async ({ page, made }) => {
  await signIn(page);
  const part = (test.info().project.metadata?.walk ?? "all") as Part;
  const found = await everyView(
    page,
    made,
    async () => {
      const problems: string[] = [];
      if (shots) await page.screenshot({ path: `${shots}/${String((shot += 1)).padStart(3, "0")}${new URL(page.url()).pathname.replace(/[^\w]+/g, "-")}.png` });
      for (const check of CHECKS) for (const p of await check.run(page)) problems.push(`[${check.name}] ${p}`);
      return problems;
    },
    part,
  );
  for (const check of CHECKS) {
    const mine = found.filter((f) => f.includes(`: [${check.name}] `)).map((f) => f.replace(`: [${check.name}] `, ": "));
    expect.soft(mine, `${check.says}:\n${mine.join("\n")}`).toEqual([]);
  }
});
