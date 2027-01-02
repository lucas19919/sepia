// What the `sources` tool answers, for Sources (pages/Connect.tsx) and setup's data
// step: each source on one line, with its state, its schedule and its last syncs, the sources being added in a change,
// and Connect's board. Nothing here says what a source holds or what its login is.

import { k, t } from "../i18n";

type Check = { at: string; by: string; ok: boolean; code?: string | null; message?: string | null; fix?: string | null; read_only?: boolean | null; tables?: number | null };
type Sync = { run: number; at: string; state: "read" | "failed" | "not_due"; rows?: number | null };
type Line = {
  name: string;
  connector: string;
  login: Login;
  state: "healthy" | "failed" | "no_login" | "not_read_yet";
  problem?: { what: string; check: string; more: number } | null;
  schedule: { every_minutes: number | null; own: boolean };
  last_tried?: string | null;
  last_read?: string | null;
  rows?: number | null;
  tables: Table[];
  history: Sync[];
  /** How its tables' columns changed since somebody last saw them. */
  changed?: { table: string; at?: string | null; changes: { change: "added" | "removed" | "type_changed"; column: string }[] }[];
  check?: Check | null;
};
/** A table a source's bindings read. A query over several sources names the others it joins, and whether the last sync
 * held it because one of them wasn't read, so its records kept their last values. */
type Table = {
  table: string | null;
  type: string;
  by_change?: string | null;
  read_whole?: string | null;
  joined_with?: string[];
  held?: { state: "held" | "failed"; because?: string[] | null; why?: "failed" | "not_due" | null } | null;
};
/** Whether a source's login is there, and where from: its variable, which wins, or sealed in Sepia. Never what it is. */
type Login = { env: string; set: boolean; sealed?: boolean; from?: "env" | "sealed" | null; how?: string | null };
type Adding = { name: string; connector: string; change: string; change_state: string; login: Login; check?: Check | null };
type Connector = { name: string; reads: string; login: string; needs_entities: boolean };
/** What Build's Connect can offer here: sealing logins, choosing a folder. */
type Offered = { sealing: boolean; files: boolean };
/** How a system signs people in itself: with whom, whether Sepia's app there is set where Sepia runs, the variables
 * that set it, and the fields still asked for beside the button, such as a folder. */
export type SignsIn = { with: string; set: boolean; needs: string[]; fields: [string, string][] };
type SealedLogin = { source: string; connector: string; how?: string | null; set: boolean };
/** How a live system on Connect's board signs in, from the connector registry: its fields, each `[name, label]`, the
 * ones that may be left empty, a choice between a few ways, `[name, label, options]`, and its secret's. */
type SystemLogin = { fields: [string, string][]; optional: string[]; choice?: [string, string, [string, string][]] | null; secret?: [string, string] | null };
/** One system on Connect's board, as the connector registry declares it. One with no connector is coming soon. */
export type System = {
  id: string;
  name: string;
  logo?: string | null;
  glyph?: string | null;
  kind: string;
  size?: "big" | "wide" | null;
  live: boolean;
  connector?: string | null;
  preset?: string | null;
  source?: string | null;
  app?: string | null;
  app_name?: string | null;
  meets: string[];
  login?: SystemLogin | null;
  sign_in?: SignsIn | null;
};
/** A spreadsheet brought in: the type its rows went into, how many records it made, and when. */
type Imported = { file: string; type: string; records: number; at: string };
export type Sources = { sources: Line[]; imports?: Imported[]; adding: Adding[]; sealed_logins?: SealedLogin[]; connectors: Connector[]; systems?: System[]; schedule: number | null; connect?: Offered };

/** The table each preset's ready profile reads, which tells a source made from a preset apart from its connector's own. */
export const PRESET_TABLES: Record<string, string> = { opensanctions: "sanctions.targets_simple" };

/** How often a source can sync, as the schedule menus offer it. Show a label with `t()`. */
export const SCHEDULES: [number | null, string][] = [
  [null, k("Manual")],
  [15, k("Every 15 minutes")],
  [60, k("Every hour")],
  [360, k("Every 6 hours")],
  [1440, k("Every day")],
];

export function every(minutes: number | null): string {
  if (minutes === null) return t("Manual");
  const named = SCHEDULES.find(([m]) => m === minutes)?.[1];
  return named ? t(named) : t("Every {n} minutes", { n: minutes });
}
