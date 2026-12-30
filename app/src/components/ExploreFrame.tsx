// Explore's frame: its column lists the overview, then the firm's types and Sepia's own, each with how many records the
// person may read, and the page beside it. The counts are read once for the frame, at the person's clearance. Each type's
// glyph is drawn plain, as every column's icons are; its coloured tile is for the pages.

import { createContext, useContext, useState, type ReactNode } from "react";
import { IconLayoutGrid } from "@tabler/icons-react";
import { tool, type Me } from "../api";
import { useLoad } from "../load";
import { formatNumber, typePlural } from "../format";
import { t } from "../i18n";
import { SpaceFrame, SpaceNav, type SpaceSection } from "./SpaceFrame";
import { useTypeGlyphs } from "./TypeIcon";
import { RETIRED_TYPES } from "../spaces";

/** How many records of each type the person may read, by the type's name, and on how many of them each rule's signal is
 * open, the most first in each type. */
export type Counts = { types: Record<string, number>; signals: { type: string; rule: string; total: number }[] };

/** The one read of every count in Explore, shared with `ahead.ts`. */
export const exploreCounts = (): Promise<Counts> => tool("counts", {});

const UNCOUNTED: Counts = { types: {}, signals: [] };
const Counted = createContext<Counts | undefined>(undefined);

/** The counts the frame read, for the page in it: none while they're on their way, and empty where they can't be read. */
export const useCounts = () => useContext(Counted);

/** Types with records, and those without, which Explore folds away. Until the counts are in nothing is known to be empty,
 * and where every type is, none is folded. */
export function byRecords<T extends { name: string }>(types: T[], counts?: Counts): { filled: T[]; empty: T[] } {
  const empty = types.filter((type) => counts?.types[type.name] === 0);
  return empty.length === types.length ? { filled: types, empty: [] } : { filled: types.filter((type) => !empty.includes(type)), empty };
}

export function ExploreFrame({ me, at, routeKey, onSignedOut, children }: { me: Me; at?: string; routeKey: string; onSignedOut: () => void; children: ReactNode }) {
  const read = useLoad(exploreCounts, [routeKey], onSignedOut);
  const counts = read.data;
  const [unfolded, setUnfolded] = useState(false);
  const glyphOf = useTypeGlyphs(me);
  const section = (name: string): SpaceSection => {
    const Glyph = glyphOf(name);
    return {
      href: `/explore/${encodeURIComponent(name)}`,
      label: typePlural(name),
      lead: <Glyph size={16} aria-hidden="true" />,
      count: counts?.types[name] !== undefined ? formatNumber(counts.types[name]) : undefined,
      on: at === name,
      id: name,
    };
  };
  const types = me.catalog.types;
  // Boards and cases are Sepia's own too, but their spaces were taken out, so Explore doesn't offer them.
  const { filled, empty } = byRecords(types.filter((type) => !type.builtin || !RETIRED_TYPES.includes(type.name)), counts);
  const known = counts || read.problem ? filled : [];
  const firms = known.filter((type) => !type.builtin);
  const own = known.filter((type) => type.builtin);
  // The one that's open is always in the column.
  const open = unfolded || empty.some((type) => type.name === at);
  const nav = (
    <SpaceNav
      title={t("Explore")}
      groups={[
        { sections: [{ href: "/explore", label: t("Overview"), lead: <IconLayoutGrid size={16} aria-hidden="true" />, on: at === undefined, id: "overview" }] },
        ...(firms.length ? [{ label: t("Types"), sections: firms.map((type) => section(type.name)) }] : []),
        ...(own.length ? [{ label: t("System"), sections: own.map((type) => section(type.name)) }] : []),
        ...(empty.length ? [{ label: t("Empty"), sections: empty.map((type) => section(type.name)), fold: { open, count: empty.length, onToggle: () => setUnfolded(!open) } }] : []),
      ]}
    />
  );
  return (
    <SpaceFrame nav={nav} routeKey={routeKey}>
      <Counted.Provider value={counts ?? (read.problem ? UNCOUNTED : undefined)}>{children}</Counted.Provider>
    </SpaceFrame>
  );
}
