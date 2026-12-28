// A link pointed at, or reached with Tab, starts the reads of the screen it opens, so moving feels instant. They're the
// requests that screen makes, at the person's clearance, and all are forgotten when who's signed in changes.

import { settings, setups, type Me } from "./api";
import { prefetch, recall } from "./load";
import { SPACES } from "./spaces";
import { readState, stateQuery } from "./listquery";
import { homeBoard, homeLately, homeMentions, homePinned } from "./pages/Home";
import { sourcesRead } from "./components/DataNow";
import { homeValue } from "./components/Holdout";
import { groupRead, waitingRead, type OneGroup, type Waiting } from "./decisions";
import { exploreLately, exploreLists } from "./pages/Explorer";
import { exploreCounts } from "./components/ExploreFrame";
import { dossierRead } from "./pages/Dossier";
import { groupRows } from "./pages/DecisionGroup";
import { listPage, PAGE } from "./pages/RecordList";

/** What decides what the person may read, as one string: who they are, their kind, level, compartments and role. */
export function standingOf(me: Me): string {
  return JSON.stringify([me.id, me.kind, me.level, [...me.compartments].sort(), me.role?.id ?? null, Boolean(me.may_manage)]);
}

// Tabs of Sepia in this browser tell each other when someone signs in or out.
const SESSION = "sepia.session";
const channel = typeof BroadcastChannel === "undefined" ? undefined : new BroadcastChannel(SESSION);

/** Tells the other tabs that this one signed in or out. */
export function announceSession() {
  channel?.postMessage("changed");
}

/** Hears another tab sign in or out. */
export function onSessionChange(heard: () => void): () => void {
  if (!channel) return () => undefined;
  channel.addEventListener("message", heard);
  return () => channel.removeEventListener("message", heard);
}

/** The code of a screen that loads only when it's opened (see `App.tsx`), by its address. A dossier's
 * report is in the first load already, as the dossier uses it. */
function chunkOf(parts: string[]): (() => Promise<unknown>) | undefined {
  switch (parts[0]) {
    case "decisions":
      if (parts[1] === "signals") return () => import("./pages/Flags");
      if (parts[1] === "work") return () => import("./pages/Inbox");
      if (parts[1] === "decided") return () => import("./pages/Decided");
      return undefined;
    case "settings":
      return () => import("./pages/Settings");
    case "apps":
      return parts[1] ? () => import("./pages/AppPlace") : undefined;
    case "build":
      if (parts[1] === "agents") return parts[2] && parts[2] !== "new" ? () => import("./pages/Agents") : () => import("./pages/AgentList");
      if (parts[1] === "apps") return () => import("./pages/Apps");
      if (!parts[1] || parts[1] === "connect" || (parts[1] === "data" && !parts[2]) || (parts[1] === "changes" && parts[2] === "new")) return () => import("./pages/Connect");
      if (parts[1] === "tools") return () => import("./pages/ExternalTools");
      if (parts[1] === "changes" || parts[1] === "grow") return parts[2] && parts[1] === "changes" ? () => import("./pages/Change") : () => import("./pages/ChangeList");
      if (parts[1] === "model" || parts[1] === "ontology") return parts[2] ? () => import("./pages/Model") : () => import("./pages/Build");
      if (parts[1] === "sources" && parts[2] === "mail") return () => import("./pages/MailServer");
      return () => import("./pages/Manager");
    default:
      return undefined;
  }
}

/** How many of the lists that wait are read ahead. */
const LISTS_AHEAD = 3;

/** Reads what's likely opened next: the other spaces, then the first lists that wait for the person. The lists come one
 * after another, so they never hold up what someone asks for meanwhile. */
export async function readAhead(me: Me) {
  for (const { id, href } of SPACES) if (!me.spaces || me.spaces.includes(id)) fetchAhead(href, me);
  if (me.kind !== "person") return;
  await prefetch(waitingRead);
  const waiting = recall(waitingRead.key)?.data as Waiting | undefined;
  for (const { key } of waiting?.groups?.slice(0, LISTS_AHEAD) ?? []) {
    const read = groupRead(key);
    await prefetch(read);
    const kept = recall(read.key)?.data as OneGroup | undefined;
    const rows = kept && groupRows(me, kept);
    if (rows) await prefetch(rows);
  }
}

/** Starts what the screen at `href` reads first, as `me`, and loads its code. Anything else is left alone. */
export function fetchAhead(href: string, me: Me) {
  let url: URL;
  try {
    url = new URL(href, window.location.origin);
  } catch {
    return;
  }
  if (url.origin !== window.location.origin) return;
  const parts = url.pathname.split("/").filter(Boolean).map(decodeURIComponent);
  const search = url.searchParams;
  chunkOf(parts)?.()?.catch(() => undefined);
  // A link to the screen already open reads nothing ahead: the screen has what it shows.
  if (url.pathname === window.location.pathname && url.search === window.location.search) return;
  const person = me.kind === "person";
  const types = me.catalog.types;
  switch (parts[0]) {
    case undefined:
      if (person) prefetch(waitingRead, homeBoard, homeMentions, homePinned, homeValue, homeLately);
      return;
    case "decisions":
      prefetch(waitingRead);
      if (parts[2] && parts[1] !== "signals") prefetch(groupRead(`${parts[1]}/${parts[2]}`));
      return;
    case "explore": {
      prefetch(exploreCounts);
      if (!parts[1]) {
        if (search.get("search")) return;
        if (person) prefetch(exploreLists, exploreLately);
        return;
      }
      if (parts[3]) return;
      if (parts[2]) {
        if (!search.has("report")) prefetch(() => dossierRead(`${parts[1]}/${parts[2]}`, search.get("as_of") ?? undefined));
        return;
      }
      // A list's first page, as its table reads it. A kept list's question comes from Sepia, so it's read when opened.
      const type = types.find((t) => t.name === parts[1]);
      const state = readState(search);
      if (!type || state.list !== undefined) return;
      const columns = state.columns?.length ? state.columns : type.key_properties;
      prefetch(() => listPage(stateQuery(me, type, state), { fields: columns, limit: PAGE, offset: 0 }));
      return;
    }
    case "settings":
      if (me.may_manage) prefetch(settings.read, setups.read);
      return;
    case "build":
      if (!parts[1] || parts[1] === "data") prefetch(sourcesRead);
      return;
    default:
      return;
  }
}
