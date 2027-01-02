// The first reads of the screens people open most, so a link pointed at starts them (`ahead.ts`) without its screen's
// code, and the screen then finds them already made.

import { dashboards, evals, isRestricted, saved, studio, tool, type Board, type EvalSummary, type Me, type QueryArgs, type StudioOverview, type TypeInfo } from "./api";
import { firstColumns, firstSort, isNumericKind, kindOf, resolve, shownFields, SIGNALS, type SetDef, type SetFrom } from "./listquery";
import { isPhone } from "./phone";
import type { ValueRead } from "./components/Holdout";
import type { Asked, Listed } from "./components/RecordTable";
import type { SemanticObject } from "./pages/DossierTypes";
import type { Gaps } from "./components/Gaps";
import type { Read } from "./load";
import type { Changes } from "./pages/ChangeShared";
import type { ModelMap } from "./pages/Model";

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

/** The live model's types and links, or that this person doesn't look after it. */
export const modelMap: Read<ModelMap | { restricted: true }> = {
  key: "model_map",
  load: () =>
    (tool("model_map", {}) as Promise<ModelMap>).catch((error) => {
      if (isRestricted(error)) return { restricted: true as const };
      throw error;
    }),
};
/** What's changing in the model and the versions it has been, and what was found missing from it. */
export const modelChanges: Read<Changes> = { key: "changes:changes", load: () => tool("changes", {}) };
export const modelGaps: Read<Gaps> = { key: "gaps", load: () => tool("gaps", {}) };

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

/** What models are trained on and with, for whoever manages the model. */
export const trainingRead: Read<StudioOverview | undefined> = { key: "studio overview", load: () => studio.overview().catch(() => undefined) };

/** How models did on the model's own questions. */
export const modelTests: Read<{ evals: EvalSummary[]; total: number }> = { key: "evals list", load: () => evals.list().catch(() => ({ evals: [], total: 0 })) };
