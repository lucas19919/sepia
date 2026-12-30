// The checks the walk runs on every page it visits, one function each, so one walk runs them all. Each returns what's
// wrong on the page as it is now, and nothing when it passes.

import type { Page } from "@playwright/test";

// The visual system (app/src/system.css) is the only source of how a screen looks. On every screen, the pages one
// click in, and the menus and dialogs that open over them, each colour,
// font size and corner radius is one of its tokens, every button and field is the one control height, no button
// carries a keyboard hint, and every icon is Tabler's. A value that isn't a token is a screen that's drifted.
export function system(page: Page): Promise<string[]> {
  return page.evaluate(() => {
    // The tokens, read from the system's :root, each resolved the way the browser shows it.
    const names: string[] = [];
    for (const sheet of Array.from(document.styleSheets)) {
      let rules: CSSRuleList;
      try {
        rules = sheet.cssRules;
      } catch {
        continue;
      }
      for (const rule of Array.from(rules)) {
        if (rule instanceof CSSStyleRule && rule.selectorText.split(/,\s*/).includes(":root")) {
          for (const prop of Array.from(rule.style)) if (prop.startsWith("--")) names.push(prop);
        }
      }
    }
    // The frame's parts have tones and inks of their own, so what's in one is held to those, and the page to the page's.
    const FRAME = ".on-frame, .frame-mark, .topbar, .rail, .phone-top, .phone-drawer";
    const coloursIn = (at: Element) => {
      const probe = document.createElement("div");
      at.appendChild(probe);
      const found = new Set(["rgba(0, 0, 0, 0)"]);
      for (const name of names) {
        if (!CSS.supports("color", getComputedStyle(at).getPropertyValue(name).trim())) continue;
        probe.style.color = `var(${name})`;
        found.add(getComputedStyle(probe).color);
      }
      probe.remove();
      return found;
    };
    const page = coloursIn(document.body);
    const parts = new Map(Array.from(document.querySelectorAll(FRAME), (part) => [part, coloursIn(part)] as const));
    const probe = document.createElement("div");
    document.body.appendChild(probe);
    const sizes = new Set<string>();
    const radii = new Set(["0px"]);
    for (const name of names) {
      const raw = getComputedStyle(document.documentElement).getPropertyValue(name).trim();
      if (name.startsWith("--t-")) sizes.add(raw);
      if (name.startsWith("--r-")) {
        probe.style.borderRadius = `var(${name})`;
        radii.add(getComputedStyle(probe).borderTopLeftRadius);
      }
    }
    probe.remove();
    const control = getComputedStyle(document.documentElement).getPropertyValue("--control").trim();
    // Where a whole screen is one question, its field and button are the larger control, in a `.lg` box.
    const large = getComputedStyle(document.documentElement).getPropertyValue("--control-lg").trim();

    const out: string[] = [];
    const seen = (el: Element) => {
      const s = getComputedStyle(el);
      const box = el.getBoundingClientRect();
      return s.display !== "none" && s.visibility !== "hidden" && box.width > 0 && box.height > 0;
    };
    const name = (el: Element) => `${el.tagName.toLowerCase()}${el.className && typeof el.className === "string" ? `.${el.className.trim().split(/\s+/).join(".")}` : ""}`;
    for (const el of Array.from(document.querySelectorAll("body *"))) {
      if (!seen(el) || el.closest("script, style")) continue;
      const s = getComputedStyle(el);
      const inSvg = el instanceof SVGElement;
      const frame = el.closest(FRAME);
      const colours = (frame && parts.get(frame)) || page;
      const colour = (what: string, value: string) => {
        if (!colours.has(value)) out.push(`${what} ${value} on ${name(el)}`);
      };
      if (!inSvg) {
        colour("colour", s.color);
        colour("background", s.backgroundColor);
        for (const side of ["Top", "Right", "Bottom", "Left"] as const) {
          if (parseFloat(s[`border${side}Width`]) > 0 && s[`border${side}Style`] !== "none") colour(`border`, s[`border${side}Color`]);
        }
        const own = Array.from(el.childNodes).some((n) => n.nodeType === 3 && n.textContent!.trim());
        if (own && !sizes.has(s.fontSize)) out.push(`font size ${s.fontSize} on ${name(el)}`);
        for (const corner of [s.borderTopLeftRadius, s.borderTopRightRadius, s.borderBottomLeftRadius, s.borderBottomRightRadius]) {
          if (!radii.has(corner)) out.push(`radius ${corner} on ${name(el)}`);
        }
      } else if (el.matches("path, rect, circle, ellipse, line, polyline, polygon, text")) {
        // Only what's drawn has a colour: an svg or a group passes its fill on and paints nothing itself.
        for (const [what, value] of [["fill", s.fill], ["stroke", s.stroke]] as const) {
          if (value && value !== "none" && !value.startsWith("url(")) colour(what, value);
        }
      }
      // One control height, for every button and field, and the larger one in a `.lg` box. One in a table's row is as
      // tall as the row leaves it.
      if (el.matches(".btn, .ui-input:not(textarea), .ui-select") && !el.closest(".list-grid td") && `${Math.round(el.getBoundingClientRect().height)}px` !== (el.closest(".lg") ? large : control)) {
        out.push(`height ${el.getBoundingClientRect().height}px on ${name(el)}`);
      }
      // A control carries only its name: shortcuts live in tooltips.
      if (el.matches("button, a.btn") && (el.querySelector("kbd") || /\b(ctrl|cmd|alt|shift)\b|⌘|⌥/i.test(el.textContent ?? ""))) {
        out.push(`a keyboard hint on ${name(el)}: "${(el.textContent ?? "").trim().slice(0, 40)}"`);
      }
      // One icon set: Tabler's, at one stroke weight.
      if (el.tagName.toLowerCase() === "svg" && el.getBoundingClientRect().width <= 32 && !el.classList.contains("tabler-icon") && !el.closest(".frame-mark, .phone-mark, [data-drawing]")) {
        out.push(`an icon that isn't Tabler's on ${name(el.parentElement ?? el)}`);
      }
    }
    return Array.from(new Set(out));
  });
}

// What makes a screen look unfinished even when every value on it is a token: words touching the edge of the box they're
// in, a table lying bare on the page's ground when every other list has a card, and fields side by side whose controls
// don't line up.
export function layout(page: Page): Promise<string[]> {
  return page.evaluate(() => {
    const out = new Set<string>();
    const seen = (el: Element) => {
      const s = getComputedStyle(el);
      const box = el.getBoundingClientRect();
      return s.display !== "none" && s.visibility !== "hidden" && box.width > 0 && box.height > 0;
    };
    const name = (el: Element) => `${el.tagName.toLowerCase()}${el.className && typeof el.className === "string" ? `.${el.className.trim().split(/\s+/).join(".")}` : ""}`;
    const drawn = (s: CSSStyleDeclaration, side: "Left" | "Right") => parseFloat(s[`border${side}Width`]) > 0 && s[`border${side}Style`] !== "none" && s[`border${side}Color`] !== "rgba(0, 0, 0, 0)";
    const clear = (c: string) => c === "transparent" || /, 0\)$/.test(c);
    /** The nearest box a person sees as one, by its line or its own colour, with round corners: a card, a button, a field. */
    const boxOf = (from: Element) => {
      for (let at: Element | null = from; at && at !== document.body; at = at.parentElement) {
        const s = getComputedStyle(at);
        if (s.position === "fixed" && at !== from) return undefined;
        if (parseFloat(s.borderTopLeftRadius) > 0 && ((drawn(s, "Left") && drawn(s, "Right")) || !clear(s.backgroundColor))) return at;
      }
      return undefined;
    };
    const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
    for (let node = walker.nextNode(); node; node = walker.nextNode()) {
      const el = node.parentElement;
      if (!el || !node.textContent!.trim() || !seen(el) || el.closest("script, style, svg, textarea, select")) continue;
      const box = boxOf(el);
      if (!box) continue;
      const range = document.createRange();
      range.selectNodeContents(node);
      const words = range.getBoundingClientRect();
      const edge = box.getBoundingClientRect();
      // Words only a screen reader hears, and what's scrolled out of the box, touch nothing.
      if (words.width < 2 || words.right < edge.left || words.left > edge.right || words.bottom < edge.top || words.top > edge.bottom) continue;
      if (words.left - edge.left < 4) out.add(`"${node.textContent!.trim().slice(0, 40)}" touches the edge of ${name(box)}`);
    }
    // Corners nest: what's drawn in the corner of something round follows its curve, that corner less the gap between
    // them. From 12px in, the two no longer read as one, and no corner need be under 3px.
    const SMALLEST = 3;
    const CORNERS = [["TopLeft", "Top", "Left"], ["TopRight", "Top", "Right"], ["BottomLeft", "Bottom", "Left"], ["BottomRight", "Bottom", "Right"]] as const;
    const painted = (s: CSSStyleDeclaration) => !clear(s.backgroundColor) || (drawn(s, "Left") && drawn(s, "Right"));
    const radius = (s: CSSStyleDeclaration, corner: string) => parseFloat(s.getPropertyValue(`border-${corner.replace(/(?!^)([A-Z])/, "-$1").toLowerCase()}-radius`)) || 0;
    for (const el of Array.from(document.querySelectorAll("body *"))) {
      if (el instanceof SVGElement || !seen(el)) continue;
      const s = getComputedStyle(el);
      const box = el.getBoundingClientRect();
      if (!painted(s) || box.width < 4 || box.height < 4) continue;
      // A table's rows scroll past the page's corner, which cuts them.
      if (el.matches(".list-grid td")) continue;
      let outer = el.parentElement;
      let cut = false;
      for (let inner = s; outer && outer !== document.body; inner = getComputedStyle(outer), outer = outer.parentElement) {
        const o = getComputedStyle(outer);
        if (inner.position === "fixed") outer = document.body;
        if (outer === document.body) break;
        const round = CORNERS.some(([c]) => radius(o, c) > 0);
        if (round && o.overflowX !== "visible") cut = true;
        if (round && painted(o)) break;
      }
      if (!outer || outer === document.body) continue;
      const o = getComputedStyle(outer);
      const edge = outer.getBoundingClientRect();
      for (const [corner, v, h] of CORNERS) {
        const line = Math.max(parseFloat(o[`border${h}Width`]), parseFloat(o[`border${v}Width`]));
        const curve = Math.min(radius(o, corner), edge.height / 2) - line;
        const across = Math.abs(h === "Left" ? box.left - edge.left : edge.right - box.right) - line;
        const down = Math.abs(v === "Top" ? box.top - edge.top : edge.bottom - box.bottom) - line;
        const own = Math.min(radius(s, corner), box.height / 2, box.width / 2);
        const pill = box.height < 40 && own >= box.height / 2 - 1;
        if (curve <= 0 || curve > 60 || pill || Math.max(across, down) > Math.min(curve - 1, 11) || (cut && Math.max(across, down) < 1.5)) continue;
        const fits = Math.max(curve - Math.max(across, down), 0);
        if (own < fits - 2 || (Math.abs(across - down) <= 3 && own > Math.max(fits, SMALLEST) + 2)) out.add(`a corner of ${Math.round(own)}px where ${Math.round(fits)} fits: ${name(el)} in ${name(outer)}`);
      }
    }
    // One grid: a page's name starts on the page's own line, level with the first row of controls, and what's stacked
    // under it starts and ends on the same two lines.
    for (const sheet of Array.from(document.querySelectorAll(".main > .scroll .page"))) {
      if (!seen(sheet)) continue;
      const s = getComputedStyle(sheet);
      const edge = sheet.getBoundingClientRect();
      const [left, right] = [edge.left + parseFloat(s.paddingLeft), edge.right - parseFloat(s.paddingRight)];
      const parts = Array.from(sheet.children).filter((c) => seen(c) && !["absolute", "fixed"].includes(getComputedStyle(c).position));
      for (const part of parts) {
        // A list's ticks hang in the margin, so its names are what stands on the line.
        const box = (part.matches(".list-grid") ? part.querySelector("thead .title") ?? part : part).getBoundingClientRect();
        if (Math.abs(box.left - left) > 1) out.add(`${name(part)} starts ${Math.round(box.left - left)}px off the page's line`);
        if (box.right - right > 1) out.add(`${name(part)} runs ${Math.round(box.right - right)}px past the page's line`);
      }
      const title = parts[0]?.matches(".page-head, .record-head") ? parts[0].querySelector("h1") : null;
      if (!title) continue;
      const words = document.createRange();
      words.selectNodeContents(title);
      const line = words.getClientRects()[0];
      const level = edge.top + parseFloat(s.paddingTop) + (parseFloat(getComputedStyle(title).lineHeight) || 0) / 2;
      // The arrow back stands on the page's line, and the name 12px after it.
      const back = parts[0].querySelector(".page-back");
      const start = back && seen(back) ? back.getBoundingClientRect().right + 12 : left;
      if (line && Math.abs(line.left - start) > 2) out.add(`the page's name starts ${Math.round(line.left - start)}px off its line`);
      if (line && Math.abs(line.top + line.height / 2 - level) > 2) out.add(`the page's name stands ${Math.round(line.top + line.height / 2 - level)}px off its line`);
    }
    for (const table of Array.from(document.querySelectorAll("main table.table"))) {
      if (seen(table) && !boxOf(table) && !table.closest(".sheet, .ui-dialog")) out.add(`a table with no card round it: ${name(table)} in ${name(table.parentElement!)}`);
    }
    for (const row of Array.from(document.querySelectorAll(".ui-form-row"))) {
      if (!seen(row)) continue;
      const controls = Array.from(row.children)
        .map((f) => f.querySelector(".ui-input, .ui-select") ?? undefined)
        .filter((c): c is Element => Boolean(c))
        .map((c) => c.getBoundingClientRect());
      for (const a of controls) for (const b of controls) if (Math.abs(a.top - b.top) > 1 && Math.abs(a.top - b.top) < 40) out.add(`fields out of line in ${name(row)}`);
    }
    return Array.from(out);
  });
}

// Every page can be read: text at least 4.5:1 against what's behind it (3:1 when large), a line drawn round something
// a person types into or picks from at least 3:1, and nothing a person reads under 12px. A field with no line is a
// filled shape: its words say what it is, and its fill has to stand out from what it's on.
export function contrast(page: Page): Promise<string[]> {
  return page.evaluate(() => {
    const parse = (c: string) => (c.match(/[\d.]+/g) ?? []).map(Number);
    const lum = ([r, g, b]: number[]) => {
      const f = (v: number) => {
        v /= 255;
        return v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4;
      };
      return 0.2126 * f(r) + 0.7152 * f(g) + 0.0722 * f(b);
    };
    const ratio = (a: number[], b: number[]) => {
      const [x, y] = [lum(a), lum(b)].sort((p, q) => q - p);
      return (x + 0.05) / (y + 0.05);
    };
    const behind = (el: Element | null): number[] => {
      for (let at = el; at; at = at.parentElement) {
        const c = parse(getComputedStyle(at).backgroundColor);
        if (c.length >= 3 && (c[3] === undefined || c[3] > 0.5)) return c;
      }
      return [255, 255, 255];
    };
    const seen = (el: Element) => {
      const s = getComputedStyle(el);
      const box = (el as HTMLElement).getBoundingClientRect();
      return s.visibility !== "hidden" && s.display !== "none" && box.width > 0 && box.height > 0;
    };
    const problems: string[] = [];
    for (const el of Array.from(document.querySelectorAll("main *, nav *, header *, [role=dialog] *, [role=menu] *, [data-radix-popper-content-wrapper] *"))) {
      if (el.closest("svg")) continue; // graph labels are scaled with their drawing
      const own = Array.from(el.childNodes).some((n) => n.nodeType === 3 && n.textContent!.trim());
      if (!own || !seen(el)) continue;
      const s = getComputedStyle(el);
      const size = parseFloat(s.fontSize);
      const text = (el.textContent ?? "").trim().slice(0, 30);
      if (size < 12 && !el.closest("sup")) problems.push(`${size}px "${text}"`);
      const bg = behind(el);
      const fg = parse(s.color);
      const a = fg[3] ?? 1;
      const mixed = fg.slice(0, 3).map((v, i) => v * a + bg[i] * (1 - a));
      const large = size >= 24 || (size >= 18.66 && Number(s.fontWeight) >= 700);
      const r = ratio(mixed, bg);
      if (r < (large ? 3 : 4.5)) problems.push(`text ${r.toFixed(2)}:1 "${text}"`);
    }
    for (const el of Array.from(document.querySelectorAll("input:not([type=hidden]):not([type=checkbox]), textarea, select, .ui-select, .ui-checkbox, .ui-search"))) {
      if (!seen(el) || (el as HTMLInputElement).disabled || el.closest(".ui-search") && el.tagName === "INPUT") continue;
      const s = getComputedStyle(el);
      if (parseFloat(s.borderTopWidth) === 0) continue; // drawn by its container
      if (el.matches(".ui-select") && el.closest(".list-grid td")) continue; // reads as the value it is, with its arrow
      const under = behind(el.parentElement);
      const line = parse(s.borderTopColor);
      if (line[3] === 0) {
        const fill = ratio(behind(el), under);
        if (fill < 1.1) problems.push(`fill ${fill.toFixed(2)}:1 on ${el.tagName.toLowerCase()}.${(el as HTMLElement).className}`);
        continue;
      }
      const r = ratio(line, under);
      if (r < 3) problems.push(`edge ${r.toFixed(2)}:1 on ${el.tagName.toLowerCase()}.${(el as HTMLElement).className}`);
    }
    return problems;
  });
}

// Sepia's own nouns (flag, work item, run, proposal, session, onboarding) never reach a screen, in any form. Verbs people
// use, such as "proposed by", are fine, and what the firm's model, data and people wrote (`[data-said]`) is left out.
const INTERNAL = /\b(flag\w*|onboard\w*|proposals?|sessions?|work ?items?|runs?|running|reruns?)\b/i;

export function words(page: Page): Promise<string[]> {
  return page.evaluate((pattern) => {
    const internal = new RegExp(pattern, "i");
    const out: string[] = [];
    const theirs = (el: Element | null) => !!el?.closest("[data-said]");
    const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
    for (let node = walker.nextNode(); node; node = walker.nextNode()) {
      const text = node.textContent ?? "";
      const el = node.parentElement;
      if (!el || theirs(el) || el.closest("script, style")) continue;
      const style = getComputedStyle(el);
      if (style.display === "none" || style.visibility === "hidden") continue;
      if (internal.test(text)) out.push(`"${text.trim().slice(0, 80)}"`);
    }
    for (const el of Array.from(document.querySelectorAll("[aria-label], [placeholder], [title], [data-tip]"))) {
      if (theirs(el)) continue;
      for (const name of ["aria-label", "placeholder", "title", "data-tip"]) {
        const value = el.getAttribute(name);
        if (value && internal.test(value)) out.push(`${name}="${value.slice(0, 80)}"`);
      }
    }
    return out;
  }, INTERNAL.source);
}
