// The first reads of the screens people open most, so a link pointed at starts them (`ahead.ts`) without its screen's
// code, and the screen then finds them already made.

import { dashboards, saved, tool, type Board, type Me, type QueryArgs, type TypeInfo } from "./api";
import type { OneGroup } from "./decisions";
import { idOf } from "./format";
import { firstColumns, firstSort, isNumericKind, kindOf, resolve, shownFields, SIGNALS, stateQuery, type SetDef, type SetFrom } from "./listquery";
import { isPhone } from "./phone";
import type { ValueRead } from "./components/Holdout";
import type { Asked, Listed } from "./components/RecordTable";
import type { SemanticObject } from "./pages/DossierTypes";

/** What a person opened lately, records and sets. */
export type Lately = {
  records: { object: string; title: unknown; at: string }[];
  sets: { set: SetDef; from?: (SetFrom & { title?: unknown }) | null; at: string; total: number }[];
};

export const homeBoard = (): Promise<Board> => dashboards.layout("home");
export const homeMentions = () => tool("mentions", { limit: 5 });
export const homePinned = () => saved.lists({ pinned: true, counts: true });
export const homeLately = (): Promise<Lately> => tool("lately", { records_only: true });
export const homeValue = (): Promise<ValueRead> => tool("value", {});

export const exploreLists = () => saved.lists({ counts: true });
export const exploreLately = (): Promise<Lately> => tool("lately", {});

/** A dossier's read, as it is or as it stood on a date. */
export const dossierRead = (object: string, asOf?: string): Promise<SemanticObject> => tool("read", asOf ? { object, as_of: asOf } : { object });

/** How many rows a list shows at first, and how many more each Show more adds. */
export const PAGE = 50;

export type Reply = { total: number; returned: number; records: Listed[] };

/** One page of a set's rows. */
export const listPage = (query: QueryArgs, args: Asked): Promise<Reply> =>
  tool("query", { ...query, ...args });

/** What Explore's table asks for as it opens. */
export function firstRows(me: Me, type: TypeInfo, picked?: string[]): Asked {
  const columns = picked?.length ? picked : firstColumns(type);
  const sort = firstSort(me, type, columns);
  return { fields: shownFields(me, type, columns), sort: sort.by, descending: sort.descending, signals: columns.includes(SIGNALS) || undefined, limit: isPhone() ? PAGE : 2 * PAGE, offset: 0 };
}

/** The column a list of records to act on starts sorted by: the last one that says what's at stake. */
export function mostFirst(me: Me, type: TypeInfo, columns: string[]): { by: string; descending: boolean } | undefined {
  const kinds = [...(columns.length ? columns : type.key_properties)].reverse().map((path) => ({ path, kind: kindOf(resolve(me, type, path)) }));
  const by = kinds.find((c) => c.kind === "money") ?? kinds.find((c) => isNumericKind(c.kind));
  return by ? { by: by.path, descending: true } : undefined;
}

/** The first rows of a list of records to act on, as its table asks for them. */
export function groupRows(me: Me, { group, records, columns }: OneGroup): (() => Promise<unknown>) | undefined {
  const type = me.catalog.types.find((t) => t.name === group?.type);
  if (!group?.records || !type || !records?.length) return undefined;
  const sort = mostFirst(me, type, columns ?? []);
  const signals = group.rules.length > 1 || undefined;
  const args = { fields: shownFields(me, type, columns?.length ? columns : type.key_properties), sort: sort?.by, descending: sort?.descending, signals, limit: isPhone() ? PAGE : 2 * PAGE, offset: 0 };
  return () => listPage(stateQuery(me, type, { ids: records.map((r) => idOf(r.object)) }), args);
}
