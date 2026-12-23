// Moving between Home, Explore, Decisions and a record's dossier feels instant: a link pointed at, or reached with Tab,
// starts the reads of the screen it opens, and loads that screen's code if it isn't loaded yet. They're the very
// requests the screen makes, so the guard reads them at the person's clearance, nothing is read that the screen
// wouldn't read, and the screen takes them as its own fresh reads (see `load.ts`).
//
// What's kept is only ever the signed-in person's: another tab of Sepia that signs in or out says so here at once, and
// `standingOf` says when the person's clearance, role or compartments change, so the app can forget what was read.

import type { Me } from "./api";
import { prefetch } from "./load";
import { readState, stateQuery } from "./listquery";
import { homeBoard, homeMentions, homePinned, homeQueue } from "./pages/Home";
import { homeLayout } from "./pages/HomeBoard";
import { homeValue } from "./components/Holdout";
import { decisionBatches, decisionsQueue, kindIn, showsBatches } from "./pages/Decisions";
import { exploreLately, exploreLists, ruleSignals } from "./pages/Explorer";
import { typeCounts } from "./components/ExploreFrame";
import { dossierRead } from "./pages/Dossier";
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

/** The code of a screen that loads only when it's opened (see `App.tsx`), by its address. Decided and a dossier's
 * report are in the first load already, as Decisions and the dossier use them. */
function chunkOf(parts: string[]): (() => Promise<unknown>) | undefined {
  switch (parts[0]) {
    case "decisions":
      if (parts[1] === "signals") return () => import("./pages/Flags");
      if (parts[1] === "work") return () => import("./pages/Inbox");
      return undefined;
    case "settings":
      return () => import("./pages/Settings");
    case "apps":
      return parts[1] ? () => import("./pages/AppPlace") : undefined;
    case "build":
      if (parts[1] === "agents") return parts[2] && parts[2] !== "new" ? () => import("./pages/Agents") : () => import("./pages/AgentList");
      if (parts[1] === "apps") return () => import("./pages/Apps");
      if (parts[1] === "studio") return () => import("./pages/Studio");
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
      if (person) prefetch(homeQueue, homeLayout, homeBoard, homeMentions, homePinned, homeValue);
      return;
    case "decisions": {
      if (parts[1]) return;
      const kind = kindIn(search);
      prefetch(() => decisionsQueue(kind));
      if (showsBatches(kind)) prefetch(decisionBatches);
      return;
    }
    case "explore": {
      prefetch(typeCounts(types));
      if (!parts[1]) {
        if (search.get("search")) return;
        prefetch(ruleSignals(types));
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
    default:
      return;
  }
}
