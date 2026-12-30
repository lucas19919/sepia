// The tabs in the frame's top row, as a browser's: press, drag, close, and + for a new one on Home.

import { useLayoutEffect, useRef, type PointerEvent as ReactPointerEvent } from "react";
import {
  IconApps,
  IconBook,
  IconCheckbox,
  IconCube,
  IconDatabase,
  IconHome,
  IconListSearch,
  IconPlus,
  IconRobot,
  IconSettings,
  IconStack2,
  IconX,
  type Icon,
} from "@tabler/icons-react";
import type { Me } from "../api";
import { appIcon, useApps, type InstalledApp } from "../apps";
import { groupTitle, namedBy } from "../decisions";
import { typeLabel, typePlural } from "../format";
import { k, t } from "../i18n";
import { closeTab, moveTab, openTab, showTab, useTabs, type Tab } from "../tabs";
import { useTypeGlyphs } from "./TypeIcon";

const SPACE: Record<string, { label: string; Glyph: Icon }> = {
  "": { label: k("Home"), Glyph: IconHome },
  decisions: { label: k("Decisions"), Glyph: IconCheckbox },
  explore: { label: k("Explore"), Glyph: IconListSearch },
  build: { label: k("Build"), Glyph: IconStack2 },
  settings: { label: k("Settings"), Glyph: IconSettings },
  guide: { label: k("Guide"), Glyph: IconBook },
};

// Each section's name as the space's own column gives it.
const BUILD: Record<string, string> = { data: k("Data"), sources: k("Data"), connect: k("Data"), tools: k("Data"), systems: k("Apps"), model: k("Ontology"), ontology: k("Ontology"), apps: k("Apps"), agents: k("Agents"), changes: k("Changes") };
const DECISIONS: Record<string, string> = { signals: k("Signals"), decided: k("Decided"), work: k("Assigned to me") };

/** Build's pages have the icons its column has. */
const BUILD_GLYPH: Record<string, Icon> = { data: IconDatabase, model: IconCube, ontology: IconCube, changes: IconCube, apps: IconApps, agents: IconRobot };

type Face = { name: string; Glyph: Icon; /** The space it's in, when its name isn't the space's own. */ space?: string };

/** What a tab shows: its icon and its name, from its address, or the page's own title when it gave one. */
function face(tab: Tab, glyphOf: (type: string) => Icon, apps: InstalledApp[] | undefined): Face {
  const path = tab.url.split("?")[0] ?? "/";
  const parts = path.split("/").filter(Boolean).map((p) => {
    try {
      return decodeURIComponent(p);
    } catch {
      return p;
    }
  });
  const space = SPACE[parts[0] ?? ""];
  const own = tab.title && tab.title.path === path ? tab.title.text : undefined;
  if (parts[0] === "apps" && parts[1]) {
    const app = apps?.find((a) => a.app === parts[1]);
    return { name: own ?? app?.name ?? parts[1], Glyph: appIcon(app?.icon), space: t("Apps") };
  }
  if (!space) return { name: own ?? t("Page not found"), Glyph: IconHome };
  if (parts[0] === "explore" && parts[1]) return { name: own ?? (parts[2] ? `${typeLabel(parts[1])} ${parts[2]}` : typePlural(parts[1])), Glyph: glyphOf(parts[1]), space: t(space.label) };
  if (parts[0] === "decisions" && parts[2] && parts[1] !== "signals") {
    const group = namedBy(`${parts[1]}/${parts[2]}`);
    return { name: own ?? groupTitle(group), Glyph: group.type ? glyphOf(group.type) : space.Glyph, space: t(space.label) };
  }
  let name = t(space.label);
  if (parts[0] === "decisions" && parts[1] && DECISIONS[parts[1]]) name = t(DECISIONS[parts[1]]!);
  if (parts[0] === "build" && parts[1] && BUILD[parts[1]]) name = t(BUILD[parts[1]]!);
  const spaceName = t(space.label);
  return { name: own ?? name, Glyph: (parts[0] === "build" && BUILD_GLYPH[parts[1] ?? ""]) || space.Glyph, space: (own ?? name) === spaceName ? undefined : spaceName };
}

/** What the open tab is called, for a page that isn't there yet. */
export function useTabName(): string {
  const { tabs, active } = useTabs();
  const apps = useApps();
  const tab = tabs.find((one) => one.id === active);
  return tab ? face(tab, () => IconHome, apps).name : "";
}

type Drag = { id: string; from: number; x0: number; lefts: number[]; widths: number[]; to: number; dx: number; moved: boolean };

export function TabStrip({ me }: { me: Me }) {
  const { tabs, active } = useTabs();
  const apps = useApps();
  const glyphOf = useTypeGlyphs(me);
  const strip = useRef<HTMLDivElement>(null);
  const drag = useRef<Drag | null>(null);
  // Where a dropped tab was under the pointer, so it slides from there into its new place once the strip is redrawn.
  const settle = useRef<{ id: string; left: number } | null>(null);

  const elements = () => [...(strip.current?.querySelectorAll<HTMLElement>(".frame-tab") ?? [])];

  // After a drop the tabs are in their new order. The others already stand where they slid to, so they lose their
  // shift at once; the dropped one glides from the pointer into its place.
  useLayoutEffect(() => {
    const els = elements();
    els.forEach((el) => {
      el.style.transition = "none";
      el.style.transform = "";
    });
    const done = settle.current;
    settle.current = null;
    const dropped = done && els.find((el) => el.dataset.tab === done.id);
    if (dropped) {
      dropped.style.transform = `translateX(${done.left - dropped.getBoundingClientRect().left}px)`;
      dropped.getBoundingClientRect();
    }
    els.forEach((el) => {
      el.style.transition = "";
    });
    if (dropped) dropped.style.transform = "";
  }, [tabs.map((tab) => tab.id).join(" ")]);

  const press = (event: ReactPointerEvent<HTMLDivElement>, tab: Tab) => {
    if (event.button !== 0 || (event.target as HTMLElement).closest(".frame-tab-close")) return;
    showTab(tab.id);
    const els = elements();
    const rects = els.map((el) => el.getBoundingClientRect());
    drag.current = { id: tab.id, from: els.findIndex((el) => el.dataset.tab === tab.id), x0: event.clientX, lefts: rects.map((r) => r.left), widths: rects.map((r) => r.width), to: -1, dx: 0, moved: false };
    event.currentTarget.setPointerCapture(event.pointerId);
  };

  const move = (event: ReactPointerEvent<HTMLDivElement>) => {
    const d = drag.current;
    if (!d) return;
    if (!d.moved && Math.abs(event.clientX - d.x0) < 5) return;
    d.moved = true;
    const els = elements();
    const w = d.widths[d.from]!;
    const gap = d.lefts.length > 1 ? d.lefts[1]! - d.lefts[0]! - d.widths[0]! : 0;
    const first = d.lefts[0]!;
    const last = d.lefts.at(-1)! + d.widths.at(-1)!;
    d.dx = Math.max(first - d.lefts[d.from]!, Math.min(last - w - d.lefts[d.from]!, event.clientX - d.x0));
    // The place it would drop in: past every tab whose middle its leading edge has crossed, as a browser's tabs swap.
    const start = d.lefts[d.from]! + d.dx;
    const mid = (i: number) => d.lefts[i]! + d.widths[i]! / 2;
    const after = d.lefts.filter((_, i) => i > d.from && start + w >= mid(i)).length;
    const before = d.lefts.filter((_, i) => i < d.from && start <= mid(i)).length;
    d.to = d.from + after - before;
    els.forEach((el, i) => {
      if (i === d.from) {
        el.classList.add("dragging");
        el.style.transform = `translateX(${d.dx}px)`;
        return;
      }
      const shift = d.from < d.to && i > d.from && i <= d.to ? -w - gap : d.to < d.from && i >= d.to && i < d.from ? w + gap : 0;
      el.style.transform = shift ? `translateX(${shift}px)` : "";
    });
  };

  const drop = () => {
    const d = drag.current;
    drag.current = null;
    if (!d?.moved) return;
    const els = elements();
    els[d.from]?.classList.remove("dragging");
    if (d.to < 0 || d.to === d.from) {
      els.forEach((el) => (el.style.transform = ""));
      return;
    }
    settle.current = { id: d.id, left: d.lefts[d.from]! + d.dx };
    moveTab(d.id, d.to);
  };

  return (
    <div
      ref={strip}
      className="tabstrip"
      role="tablist"
      aria-label={t("Open tabs")}
      onDoubleClick={(event) => {
        if (event.target === event.currentTarget) openTab("/");
      }}
    >
      {tabs.map((tab) => {
        const { name, Glyph } = face(tab, glyphOf, apps);
        const on = tab.id === active;
        return (
          <div
            key={tab.id}
            data-tab={tab.id}
            className={`frame-tab${on ? " on" : ""}`}
            role="tab"
            aria-selected={on}
            title={name}
            onPointerDown={(event) => press(event, tab)}
            onPointerMove={move}
            onPointerUp={drop}
            onPointerCancel={drop}
            onMouseDown={(event) => {
              // A middle click closes the tab, and shouldn't start the browser's scrolling.
              if (event.button === 1) event.preventDefault();
            }}
            onAuxClick={(event) => {
              if (event.button === 1) closeTab(tab.id);
            }}
          >
            <Glyph className="icon" aria-hidden="true" />
            <span className="frame-tab-name">{name}</span>
            <button type="button" className="frame-tab-close" aria-label={t("Close {name}", { name })} onClick={() => closeTab(tab.id)}>
              <IconX className="icon" aria-hidden="true" />
            </button>
          </div>
        );
      })}
      <button type="button" className="frame-tab-new" aria-label={t("New tab")} data-tip={t("New tab")} data-tip-below onClick={() => openTab("/")}>
        <IconPlus className="icon" aria-hidden="true" />
      </button>
    </div>
  );
}
