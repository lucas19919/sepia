// Apps: what the app knows of them is only what Sepia reads out. The `apps` tool gives the
// apps the live model has installed, each entry a tab of its own place, at the reader's clearance. Build's Apps reads
// the store through the manager. Nothing here knows any app: each one's name, icon, tabs, columns and buttons come
// from its app.yaml, as the install checked it against the model.

import { useEffect, useRef, useSyncExternalStore } from "react";
import { IconApps, type Icon } from "@tabler/icons-react";
import { iconNamed } from "./icons";
import { tool } from "./api";
import { t } from "./i18n";
import { watchers } from "./store";

/** A column or filter of a table, as the model says it is: its kind, its meaning, an enum's values, a link's type. */
type AppColumn = { path: string; kind?: string; meaning?: string; values?: string[] | Record<string, string>; to?: string; many?: boolean };

/** A button an entry shows: one that makes a record, above its table, or one on each record. */
type AppAction = { name: string; meaning: string; makes_a_record: boolean };

/** A field a table changes in place: the column, with the action that sets it, the parameter that takes the
 * value, the values it offers, and whether it opens its form because it asks for more or has to be approved. */
export type QuickField = AppColumn & { action: string; param: string; required?: boolean; form: boolean };

/** How a table's records are worked one after another in the side sheet: the button that starts it, the property
 * holding the number to call, and the action whose outcomes are buttons. */
export type QueueMode = {
  label?: string | null;
  call?: string | null;
  log?: { name: string; meaning?: string; param?: string | null; values: string[]; form: boolean } | null;
};

/** One tab of an app's place: a table of a type's records, a kanban board, a calendar, a thread of messages, or
 * linked files. */
export type AppEntry = {
  name: string;
  label: string;
  view: "table" | "board" | "calendar" | "thread" | "files" | string;
  type?: string;
  of?: string[];
  columns?: AppColumn[];
  /** The fields it offers to filter by, before all others. */
  filters?: AppColumn[];
  filters?: AppColumn[];
  sort?: { by: string; descending: boolean } | null;
  actions?: AppAction[];
  group_by?: AppColumn | null;
  /** A board's move: the action a drop proposes, the parameter the column goes in, and whether it asks for more. */
  move_action?: { name: string; eyes?: number; param?: string; form?: boolean } | null;
  /** A board's measure for each column, written Type.function; who has a card; and the date it reached its column. */
  sum?: string;
  owner?: string;
  since?: string;
  quick_edit?: QuickField[];
  queue_mode?: QueueMode | null;
  /** A calendar's date, its late and open marks, whether its week is by the hour, and what an empty day makes. A board
   * has late and open too: late turns a card's days red, and records not open show for the last 30 days. */
  date?: AppColumn;
  late?: string | null;
  open?: string | null;
  hours?: boolean;
  new_action?: { name: string; param?: string | null } | null;
};

/** An installed app, as the reader may see it. `types` maps the pack's names to the names it was installed under. */
export type InstalledApp = {
  app: string;
  name: string;
  icon?: string | null;
  version?: number;
  summary?: string | null;
  types: Record<string, string>;
  entries: AppEntry[];
  suggested_agents?: { id: string; task?: string }[];
  /** The types whose finalized records this app lets be sent for signing. */
  signs?: string[];
};

/** One of the model's types a pack's type could join, best first. */
type CouldJoin = { type: string; meaning?: string | null; owned_by_sepia?: boolean };

/** A pack in the store, as Build's Apps reads it. */
export type StoreApp = {
  app: string;
  name?: string | null;
  icon?: string | null;
  summary?: string | null;
  version?: number;
  needs?: string[];
  /** The capability it needs that isn't connected, or else its first, and the first it may use. */
  needs_source?: string | null;
  optional_source?: string | null;
  needs_capability?: string[];
  optional_capability?: string[];
  /** For an app a workspace or an AI wrote, the writes to other systems a person hasn't reviewed yet. */
  to_review?: string[];
  source_ready?: boolean;
  connected_sources?: string[];
  types?: { type: string; meaning?: string | null; aliases?: string[]; level?: string | null; in_the_model?: boolean; joins?: boolean; could_join?: CouldJoin[] }[];
  actions?: number;
  flags?: number;
  agents?: { id: string; task?: string; level?: string; handles?: string[] }[] | null;
  installed?: { version?: number; change?: string; by?: string; types?: Record<string, string>; links?: { type: string; link: string; to: string }[]; taken_over?: Record<string, string> } | null;
  /** The version it can be updated from and to, when the pack is newer than what's installed. */
  update?: { from: number; to: number } | null;
  in_review?: string | null;
  problems?: string[];
  /** An app the workspace wrote and saved in Sepia: its text, who saved it last and when. Built-in apps have none. */
  custom?: { ontology_yaml?: string | null; app_yaml?: string | null; bindings_yaml?: string | null; created_by?: string | null; updated_at?: string | null } | null;
  /** A pack that couldn't be read says why instead. */
  problem?: string;
};

/** An app's icon, which it names in its app.yaml as a plain word. One the app doesn't know shows as the apps icon. */
export function appIcon(name?: string | null): Icon {
  return iconNamed(name) ?? IconApps;
}

/** Where an app's place is, opened on one of its tabs. */
export function appHref(app: string, entry?: string): string {
  return `/apps/${encodeURIComponent(app)}${entry ? `/${encodeURIComponent(entry)}` : ""}`;
}

// The installed apps are read once and shared by the rail, an app's place and the dossier, and read again whenever
// something says they may have changed, such as a change being published.
let known: InstalledApp[] | undefined;
let reading: Promise<InstalledApp[]> | undefined;
const { tell, subscribe, any } = watchers();

function readApps(): Promise<InstalledApp[]> {
  reading ??= (tool("apps", {}) as Promise<{ apps?: InstalledApp[] }>).then(
    (r) => {
      known = r.apps ?? [];
      reading = undefined;
      tell();
      return known;
    },
    (error) => {
      reading = undefined;
      throw error;
    },
  );
  return reading;
}

/** Reads the installed apps again, for everything that shows them. */
export function appsChanged() {
  readApps().catch(() => undefined);
}

/** Forgets the apps read, as when someone else signs in. */
export function forgetApps() {
  known = undefined;
  // Whatever shows them reads them again, as the person now signed in.
  if (any()) window.setTimeout(appsChanged, 0);
}

/** The apps installed, as this person may see them, or nothing until they're read. */
export function useApps(): InstalledApp[] | undefined {
  useEffect(() => {
    if (known === undefined) readApps().catch(() => undefined);
  }, []);
  return useSyncExternalStore(subscribe, () => known);
}

/** The app and its entry a type is shown in, if an installed app has a table of it. */
function entryOf(apps: InstalledApp[] | undefined, type: string): { app: InstalledApp; entry: AppEntry } | undefined {
  for (const app of apps ?? []) {
    const entry = app.entries.find((e) => e.view === "table" && e.type === type);
    if (entry) return { app, entry };
  }
  return undefined;
}

/** The actions an installed app's table of this type shows on each record, to put first among its moves. `edit`,
 * which every type Sepia keeps has, stays under Act with the rest. */
export function featuredActions(apps: InstalledApp[] | undefined, type: string): string[] {
  return (entryOf(apps, type)?.entry.actions ?? []).filter((a) => !a.makes_a_record && a.name !== "edit").map((a) => a.name);
}

/** The view of an installed app that shows this type's records as threads of mail, if there is one. */
export const threadEntry = (apps: InstalledApp[] | undefined, type: string): AppEntry | undefined =>
  apps?.flatMap((app) => app.entries).find((e) => e.view === "thread" && e.type === type);

/** The kind of Connect tile that meets a capability an app asks for: a file store meets `blob_store`, a mailbox
 * `mailbox`, and a capability an app declares itself, such as `crm`, is met by the kind of its name. */
export function connectKind(capability: string): string {
  if (capability === "blob_store") return "files";
  if (capability === "mailbox") return "mail";
  return capability;
}

export function sourceKindLabel(capability: string): string {
  const kind = connectKind(capability);
  if (kind === "files") return t("a file store");
  if (kind === "mail") return t("a mailbox");
  if (kind === "crm") return t("a CRM");
  if (kind === "billing") return t("a billing system");
  return kind;
}

export function connectSourceLabel(capability: string): string {
  const kind = connectKind(capability);
  if (kind === "files") return t("Connect a file store");
  if (kind === "mail") return t("Connect a mailbox");
  if (kind === "crm") return t("Connect a CRM");
  if (kind === "billing") return t("Connect a billing system");
  return t("Connect source");
}

const CONNECTED = "sepia:connected";

/** Says that something was connected beside a page, for whatever on it was waiting for it. */
export const connectedNow = () => window.dispatchEvent(new Event(CONNECTED));

/** Reads again once something is connected beside the page. */
export function useConnected(reload: () => void) {
  const latest = useRef(reload);
  useEffect(() => {
    latest.current = reload;
  });
  useEffect(() => {
    const heard = () => latest.current();
    window.addEventListener(CONNECTED, heard);
    return () => window.removeEventListener(CONNECTED, heard);
  }, []);
}
