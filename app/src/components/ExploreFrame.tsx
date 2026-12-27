// Explore's frame: its column lists the overview, then the firm's types and Sepia's own, each with how many records the
// person may read, and the page beside it. The counts are read once for the frame, at the person's clearance. Each type's
// glyph is drawn plain, as every column's icons are; its coloured tile is for the pages.

import { createContext, useContext, type ReactNode } from "react";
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
type Counts = { types: Record<string, number>; signals: { type: string; rule: string; total: number }[] };

/** The one read of every count in Explore, shared with `ahead.ts`. */
export const exploreCounts = (): Promise<Counts> => tool("counts", {});

const Counted = createContext<Counts | undefined>(undefined);

/** The counts the frame read, for the page in it. */
export const useCounts = () => useContext(Counted);

export function ExploreFrame({ me, at, routeKey, onSignedOut, children }: { me: Me; at?: string; routeKey: string; onSignedOut: () => void; children: ReactNode }) {
  const counts = useLoad(exploreCounts, [routeKey], onSignedOut).data;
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
  const firms = types.filter((type) => !type.builtin);
  // Boards and cases are Sepia's own too, but their spaces were taken out, so Explore doesn't offer them.
  const own = types.filter((type) => type.builtin && !RETIRED_TYPES.includes(type.name));
  const nav = (
    <SpaceNav
      title={t("Explore")}
      groups={[
        { sections: [{ href: "/explore", label: t("Overview"), lead: <IconLayoutGrid size={16} aria-hidden="true" />, on: at === undefined, id: "overview" }] },
        ...(firms.length ? [{ label: t("Types"), sections: firms.map((type) => section(type.name)) }] : []),
        ...(own.length ? [{ label: t("System"), sections: own.map((type) => section(type.name)) }] : []),
      ]}
    />
  );
  return (
    <SpaceFrame nav={nav} routeKey={routeKey}>
      <Counted.Provider value={counts}>{children}</Counted.Provider>
    </SpaceFrame>
  );
}
