// The frame every screen sits in: the top row, the rail and the page. The rail shows what the person's role gives them,
// which is navigation, not security: any address still opens, and the guard decides what it shows.

import { useEffect, useLayoutEffect, useRef, useState, useSyncExternalStore, type ReactNode } from "react";
import {
  IconCheckbox,
  IconHome,
  IconLayoutSidebar,
  IconListSearch,
  IconBook,
  IconLogout,
  IconUser,
  IconSettings,
  IconSparkles,
  IconStack2,
  type Icon,
} from "@tabler/icons-react";
import { Link, navigate, useSearch } from "../router";
import { tabOf } from "./SettingsFrame";
import { Menu } from "../ui";
import type { Me } from "../api";
import { useLoad } from "../load";
import { LIVE_WAITING, waitingRead, type Waiting } from "../decisions";
import { arrive } from "../places";
import { SPACES, frameOf, spaceOf, type SpaceId } from "../spaces";
import { appHref, appIcon, useApps } from "../apps";
import { t } from "../i18n";
import { personInitials, rememberNames } from "../people";
import { toggleCopilot, usePanel } from "../copilot";
import { usePhone } from "../phone";
import { glide } from "../slide";
import { onCrowd, packed } from "../beside";
import { CopilotPanel } from "./Copilot";
import { PhoneTabs, PhoneTop } from "./PhoneFrame";
import { TopSearch, openSearch } from "./Search";
import { RecordSheet } from "./Sheet";
import { TabStrip } from "./TabStrip";
import { WorkingSign } from "./Working";
import { startTabs, stopTabs, tabBack, tabForward, useTabs } from "../tabs";

// The mark and the wordmark are the site's (`site/web/public`): the squid with its eye.
export const BODY = "M32 3 49 20l-9 5v10H24V25l-9-5ZM35 27.5a3 3 0 1 0-6 0a3 3 0 1 0 6 0Z";
export const ARMS = "M26 33 13 52M29.5 33 22 59M32 33v27M34.5 33 42 59M38 33l13 19";

function Mark() {
  return (
    <svg viewBox="10 0 44 64" width={16} height={(16 * 64) / 44} className="sepia-mark" aria-hidden="true">
      <path fill="currentColor" fillRule="evenodd" d={BODY} />
      <path fill="none" stroke="currentColor" strokeWidth="4.4" strokeLinecap="round" d={ARMS} />
    </svg>
  );
}

/** The mark with "Sepia" beside it, in the brand colour. */
export function Wordmark({ height }: { height: number }) {
  return (
    <svg viewBox="10 0 173 64" height={height} width={(height * 173) / 64} className="sepia-word" role="img" aria-label="Sepia">
      <path fill="currentColor" fillRule="evenodd" d={BODY} />
      <path fill="none" stroke="currentColor" strokeWidth="4.4" strokeLinecap="round" d={ARMS} />
      <path fill="currentColor" transform="translate(-0.19 0)" d="M80.45 48.58Q77.78 48.58 75.57 47.95Q73.36 47.32 71.69 46.2Q70.01 45.09 68.92 43.7Q67.82 42.32 67.39 40.81L72.92 39.11Q73.56 40.91 75.4 42.27Q77.25 43.63 79.97 43.68Q83.12 43.68 84.97 42.37Q86.82 41.05 86.82 38.92Q86.82 36.97 85.26 35.74Q83.71 34.5 81.08 33.82L76.91 32.75Q74.53 32.12 72.61 30.9Q70.69 29.69 69.6 27.84Q68.5 26 68.5 23.47Q68.5 18.71 71.61 16.06Q74.72 13.42 80.5 13.42Q83.76 13.42 86.21 14.41Q88.66 15.41 90.26 17.13Q91.87 18.86 92.64 21.04L87.2 22.79Q86.48 20.85 84.68 19.59Q82.88 18.32 80.21 18.32Q77.44 18.32 75.86 19.63Q74.28 20.95 74.28 23.28Q74.28 25.17 75.52 26.22Q76.76 27.26 78.9 27.79L83.08 28.81Q87.64 29.93 90.17 32.65Q92.69 35.37 92.69 38.67Q92.69 41.59 91.28 43.82Q89.88 46.06 87.13 47.32Q84.39 48.58 80.45 48.58ZM107.73 48.58Q104.19 48.58 101.44 46.96Q98.7 45.33 97.12 42.46Q95.54 39.6 95.54 35.86Q95.54 32.12 97.15 29.25Q98.75 26.39 101.54 24.76Q104.33 23.13 107.93 23.13Q111.18 23.13 113.81 24.81Q116.43 26.48 117.96 29.64Q119.49 32.8 119.49 37.17L101.18 37.17Q101.42 40.23 103.44 41.98Q105.45 43.73 108.22 43.73Q110.45 43.73 111.91 42.73Q113.37 41.73 114.19 40.13L119 42.17Q117.98 44.11 116.4 45.57Q114.83 47.03 112.66 47.81Q110.5 48.58 107.73 48.58ZM101.52 32.99L113.61 32.99Q113.47 31.24 112.59 30.1Q111.72 28.96 110.45 28.38Q109.19 27.79 107.78 27.79Q106.42 27.79 105.04 28.35Q103.65 28.91 102.68 30.08Q101.71 31.24 101.52 32.99ZM122.93 57.71L122.93 23.71L128.03 23.71L128.28 27.41Q129.54 25.37 131.51 24.25Q133.47 23.13 136.05 23.13Q139.35 23.13 141.8 24.71Q144.26 26.29 145.64 29.13Q147.02 31.97 147.02 35.86Q147.02 39.69 145.64 42.56Q144.26 45.43 141.8 47Q139.35 48.58 136.05 48.58Q133.52 48.58 131.58 47.47Q129.64 46.35 128.37 44.41L128.37 57.71ZM134.69 43.63Q136.63 43.63 138.14 42.63Q139.64 41.64 140.54 39.89Q141.44 38.14 141.44 35.86Q141.44 33.57 140.59 31.83Q139.74 30.08 138.23 29.11Q136.73 28.13 134.74 28.13Q132.89 28.13 131.43 29.11Q129.98 30.08 129.17 31.83Q128.37 33.57 128.37 35.86Q128.37 38.14 129.17 39.89Q129.98 41.64 131.41 42.63Q132.84 43.63 134.69 43.63ZM151.05 48L151.05 23.71L156.44 23.71L156.44 48ZM153.77 19.1Q152.46 19.1 151.51 18.15Q150.56 17.21 150.56 15.89Q150.56 14.58 151.51 13.66Q152.46 12.74 153.77 12.74Q155.08 12.74 156.03 13.66Q156.98 14.58 156.98 15.89Q156.98 17.21 156.03 18.15Q155.08 19.1 153.77 19.1ZM169.71 48.58Q165.33 48.58 162.93 46.64Q160.53 44.7 160.53 41.15Q160.53 37.36 163.08 35.37Q165.63 33.38 170.19 33.38L176.36 33.38Q176.07 30.71 174.85 29.3Q173.64 27.89 171.26 27.89Q169.51 27.89 168.2 28.62Q166.89 29.35 165.97 30.9L161.21 29.15Q161.98 27.55 163.27 26.17Q164.56 24.78 166.52 23.96Q168.49 23.13 171.26 23.13Q174.81 23.13 177.19 24.52Q179.57 25.9 180.71 28.47Q181.85 31.05 181.85 34.69L181.7 48L176.7 48L176.55 45.04Q175.58 46.74 173.86 47.66Q172.13 48.58 169.71 48.58ZM170.39 44.02Q172.18 44.02 173.57 43.22Q174.95 42.41 175.7 41.05Q176.46 39.69 176.46 38.04L176.46 37.56L171.94 37.56Q168.69 37.56 167.37 38.46Q166.06 39.35 166.06 41.01Q166.06 42.41 167.2 43.22Q168.35 44.02 170.39 44.02Z" />
    </svg>
  );
}

// Tabler's outline icons, the set the app bundles, matching the mocks.
const ICONS: Record<SpaceId, Icon> = {
  home: IconHome,
  decisions: IconCheckbox,
  explore: IconListSearch,
  build: IconStack2,
};

/** How many things wait on the person, as Decisions lists them: alike records are one thing to do. */
function useWaiting(): number {
  return useLoad<Waiting>(waitingRead, [], undefined, { live: LIVE_WAITING }).data?.groups.length ?? 0;
}

/** Ctrl+K opens search, and Ctrl+J opens or closes the copilot, on any screen, even while typing. Alt and the arrows,
 * or the mouse's own back and forward buttons, go back and forward in the open tab's history. */
function useShortcuts() {
  useEffect(() => {
    const step = (event: MouseEvent) => {
      if (event.button !== 3 && event.button !== 4) return;
      event.preventDefault();
      if (event.button === 3) tabBack();
      else tabForward();
    };
    const press = (event: KeyboardEvent) => {
      if (event.altKey && !event.ctrlKey && !event.metaKey && !event.shiftKey && (event.key === "ArrowLeft" || event.key === "ArrowRight")) {
        event.preventDefault();
        if (event.key === "ArrowLeft") tabBack();
        else tabForward();
        return;
      }
      if (!(event.ctrlKey || event.metaKey) || event.altKey || event.shiftKey) return;
      const key = event.key.toLowerCase();
      if (key === "k") {
        event.preventDefault();
        openSearch();
      } else if (key === "j") {
        event.preventDefault();
        toggleCopilot();
      }
    };
    window.addEventListener("keydown", press);
    window.addEventListener("mouseup", step);
    return () => {
      window.removeEventListener("keydown", press);
      window.removeEventListener("mouseup", step);
    };
  }, []);
}

/** What the rail holds, each by its id: a space by its own, an installed app as `app:` and its name. */
type RailItem = { id: string; label: string; href: string; Glyph: Icon; on: boolean; badge: boolean; english: boolean };

const RAIL_ORDER = (userId: string) => `sepia.rail.order:${userId}`;

/** The rail's order as this person left it on this browser: the ids they moved, then anything new in its usual place,
 * spaces first and apps below them. */
function loadRailOrder(userId: string): string[] {
  try {
    const parsed = JSON.parse(window.localStorage.getItem(RAIL_ORDER(userId)) ?? "[]");
    return Array.isArray(parsed) ? parsed.filter((id): id is string => typeof id === "string") : [];
  } catch {
    return [];
  }
}

function saveRailOrder(userId: string, order: string[]) {
  try {
    window.localStorage.setItem(RAIL_ORDER(userId), JSON.stringify(order));
  } catch {
    // A browser that keeps nothing keeps the order until it reloads.
  }
}

/** The items in the order kept, with any the order doesn't name yet where they'd usually be. */
function ordered(items: RailItem[], order: string[]): RailItem[] {
  const placed = order.map((id) => items.find((i) => i.id === id)).filter((i): i is RailItem => Boolean(i));
  const rest = items.filter((i) => !order.includes(i.id));
  // A new space goes before the first app, as it would without an order, and a new app at the end.
  const firstApp = placed.findIndex((i) => i.id.startsWith("app:"));
  const spaces = rest.filter((i) => !i.id.startsWith("app:"));
  const apps = rest.filter((i) => i.id.startsWith("app:"));
  if (firstApp < 0) return [...placed, ...spaces, ...apps];
  return [...placed.slice(0, firstApp), ...spaces, ...placed.slice(firstApp), ...apps];
}

const OPEN = "sepia.rail.open";

/** Whether the rail is open to show the spaces' names, as this person last left it on this browser. */
function loadOpen(): boolean {
  try {
    return window.localStorage.getItem(OPEN) === "1";
  } catch {
    return false;
  }
}

function saveOpen(open: boolean) {
  try {
    window.localStorage.setItem(OPEN, open ? "1" : "0");
  } catch {
    // A browser that keeps nothing keeps it open or not until it reloads.
  }
}


export function Shell({ path, me, onSignedOut, onSignOut, children }: { path: string; me: Me; onSignedOut: () => void; onSignOut: () => void; children: ReactNode }) {
  const here = spaceOf(path);
  const [kept, setOpen] = useState(loadOpen);
  const tight = useSyncExternalStore(onCrowd, packed);
  const open = kept && !tight;
  const toggle = () => {
    glide(() => setOpen(!open));
    saveOpen(!open);
  };
  // The tabs start before anything is drawn, so the strip comes up with the open tab already in it.
  useLayoutEffect(() => {
    startTabs(me.id);
    return stopTabs;
  }, [me.id]);
  // Their own name is known from the start, so it shows wherever they do.
  useEffect(() => rememberNames({ [me.id]: me.name ?? null }), [me.id, me.name]);
  useTabs();
  const search = useSearch();
  // Whatever page was just drawn starts at its top, or where it was left when going back to it.
  useLayoutEffect(arrive);
  const waiting = useWaiting();
  const apps = useApps();
  const shown = new Set(me.spaces ?? SPACES.map((s) => s.id));
  const panel = usePanel();
  const phone = usePhone();
  // What floats over the page is outside the app's own box, so the document says it's a phone's too.
  useLayoutEffect(() => {
    document.documentElement.toggleAttribute("data-phone", phone);
    return () => document.documentElement.removeAttribute("data-phone");
  }, [phone]);
  const isMac = typeof navigator !== "undefined" && /Mac|iPhone|iPad|iPod/i.test(navigator.platform || navigator.userAgent);
  const [order, setOrder] = useState<string[]>(() => loadRailOrder(me.id));
  const [dragging, setDragging] = useState<string | null>(null);
  const draggedRef = useRef(false);
  useShortcuts();

  useEffect(() => {
    setOrder(loadRailOrder(me.id));
  }, [me.id]);

  // The workspace's name, if the first-run setup gave one, names the browser's tab.
  useEffect(() => {
    document.title = me.workspace ? `${me.workspace} · Sepia` : "Sepia";
  }, [me.workspace]);

  // Settings on Me is the person's own account; any other tab is the workspace's.
  const atSettings = path.startsWith("/settings");
  const atAccount = atSettings && tabOf(search, Boolean(me.may_manage)) === "me";
  const openApp = path.startsWith("/apps/") ? decodeURIComponent(path.split("/")[2] ?? "") : undefined;
  const items: RailItem[] = [
    ...SPACES.filter((s) => shown.has(s.id)).map(({ id, label, href }) => ({ id, label, href, Glyph: ICONS[id], on: here === id, badge: id === "decisions" && waiting > 0, english: true })),
    // An installed app shows to whoever it has a tab for, below the spaces, under its own name.
    ...(apps ?? []).map((a) => ({ id: `app:${a.app}`, label: a.name, href: appHref(a.app), Glyph: appIcon(a.icon), on: openApp === a.app, badge: false, english: false })),
  ];
  const rail = ordered(items, order);

  // Dragging one icon over another puts it there. The whole order is kept once it's dropped, so it stays as the person
  // left it even when a space or an app comes or goes.
  const moveItem = (fromId: string, toId: string) => {
    if (fromId === toId) return;
    setOrder(() => {
      const next = rail.map((i) => i.id);
      const from = next.indexOf(fromId);
      const to = next.indexOf(toId);
      if (from < 0 || to < 0) return next;
      const [moved] = next.splice(from, 1);
      next.splice(to, 0, moved);
      return next;
    });
  };

  return (
    <div className={`app${phone ? " phone" : ""}${open ? " rail-open" : ""}`}>
      {phone ? (
        <PhoneTop
          title={here === "home" ? (me.workspace ?? "Sepia") : here ? t(SPACES.find((s) => s.id === here)!.label) : atSettings ? t("Settings") : (rail.find((i) => i.on)?.label ?? (path === "/guide" ? t("Guide") : "Sepia"))}
          me={me}
          mark={<Mark />}
          working={<WorkingSign person={me.id} />}
          search={<TopSearch keys={isMac ? "Meta+K" : "Control+K"} />}
        />
      ) : (
        <>
          <div className="frame-mark" title={me.workspace ?? undefined}>
            <Mark />
            <span className="rail-label">{me.workspace ?? "Sepia"}</span>
          </div>
          <header className="topbar">
            <TabStrip me={me} />
            <div className="topbar-end">
              <WorkingSign person={me.id} />
              <TopSearch keys={isMac ? "Meta+K" : "Control+K"} />
              <button
                type="button"
                className={`frame-btn frame-ask${panel.open ? " on" : ""}`}
                aria-label={t("Ask")}
                data-tip={isMac ? "⌘J" : "Ctrl J"}
                data-tip-below
                aria-keyshortcuts={isMac ? "Meta+J" : "Control+J"}
                aria-pressed={panel.open}
                onClick={toggleCopilot}
              >
                <IconSparkles className="icon" aria-hidden="true" />
                <span>{t("Ask")}</span>
              </button>
            </div>
          </header>
          <nav className="rail" aria-label={t("Spaces")}>
            {/* The rail's first row opens it to show the spaces' names, level with the fold of a space's column. */}
            <button
              type="button"
              className="rail-item"
              data-tip={open ? undefined : t("Show labels")}
              aria-label={open ? t("Hide labels") : t("Show labels")}
              aria-pressed={open}
              onClick={toggle}
            >
              <IconLayoutSidebar className="icon" aria-hidden="true" />
              <span className="rail-label">{t("Hide labels")}</span>
            </button>
            {rail.map(({ id, label: name, href, Glyph, on, badge, english }) => {
              const label = english ? t(name) : name;
              return (
                <Link
                  key={id}
                  href={href}
                  draggable
                  className={`rail-item${on ? " active" : ""}${dragging === id ? " dragging" : ""}`}
                  data-tip={dragging ? undefined : label}
                  data-rail={id}
                  aria-label={badge ? t("{space}, {n} waiting", { space: label, n: waiting }) : label}
                  aria-current={on ? "page" : undefined}
                  onDragStart={(e) => {
                    draggedRef.current = true;
                    setDragging(id);
                    e.dataTransfer.effectAllowed = "move";
                    e.dataTransfer.setData("text/plain", id);
                  }}
                  onDragOver={(e) => {
                    e.preventDefault();
                    e.dataTransfer.dropEffect = "move";
                    if (dragging && dragging !== id) moveItem(dragging, id);
                  }}
                  onDrop={(e) => {
                    e.preventDefault();
                    setDragging(null);
                    saveRailOrder(me.id, order.length ? order : rail.map((i) => i.id));
                  }}
                  onDragEnd={() => {
                    setDragging(null);
                    saveRailOrder(me.id, order.length ? order : rail.map((i) => i.id));
                    window.setTimeout(() => {
                      draggedRef.current = false;
                    }, 0);
                  }}
                  onClick={(e) => {
                    if (draggedRef.current) e.preventDefault();
                  }}
                >
                  <Glyph className="icon" aria-hidden="true" />
                  <span className="rail-label">{label}</span>
                  {badge ? (
                    <>
                      <span className="rail-count num" aria-hidden="true">{waiting}</span>
                      <span className="rail-badge" aria-hidden="true" />
                    </>
                  ) : null}
                </Link>
              );
            })}
            {/* Settings is the workspace's, for whoever may manage it; the person's own is in the account menu under it. */}
            <div className="rail-end">
              {me.may_manage ? (
                <Link
                  href="/settings?tab=firm"
                  className={`rail-item${atSettings && !atAccount ? " active" : ""}`}
                  data-tip={t("Settings")}
                  aria-label={t("Settings")}
                  aria-current={atSettings && !atAccount ? "page" : undefined}
                >
                  <IconSettings className="icon" aria-hidden="true" />
                  <span className="rail-label">{t("Settings")}</span>
                </Link>
              ) : null}
              <Menu
                side="right"
                align="end"
                label={t("Your account")}
                trigger={
                  <button type="button" className={`rail-item rail-me${atAccount ? " active" : ""}`} data-tip={open ? undefined : me.name ?? me.id} aria-label={t("Your account")}>
                    <span className="avatar" aria-hidden="true">{personInitials(me.name ?? me.id)}</span>
                    <span className="rail-label">{me.name ?? me.id}</span>
                  </button>
                }
                items={[
                  { label: me.name ?? t("Your account"), icon: <IconUser size={16} />, hint: me.id, onSelect: () => navigate("/settings?tab=me") },
                  { label: t("Guide"), icon: <IconBook size={16} />, onSelect: () => navigate("/guide") },
                  "divider",
                  { label: t("Sign out"), icon: <IconLogout size={16} />, onSelect: onSignOut },
                ]}
              />
            </div>
          </nav>
        </>
      )}
      <div className="main">
        <main className="scroll">
          <div
            key={frameOf(path)}
            className="route-view"
          >
            {children}
          </div>
        </main>
        {/* A record's sheet and the copilot open in the card, on the right of the page, which narrows to make room. */}
        <RecordSheet me={me} onSignedOut={onSignedOut} />
        <CopilotPanel me={me} />
      </div>
      {phone ? (
        <PhoneTabs
          me={me}
          items={rail.map((i) => ({ id: i.id, label: i.english ? t(i.label) : i.label, href: i.href, Glyph: i.Glyph, on: i.on, waiting: i.badge ? waiting : undefined }))}
          atSettings={atSettings}
          onSignOut={onSignOut}
        />
      ) : null}
    </div>
  );
}
