// Explore's frame: its column lists the overview, then the firm's types and Sepia's own, each with how many records the
// person may read, and the page beside it. The counts are read once for the frame, at the person's clearance. Each type's
// glyph is drawn plain, as every column's icons are; its coloured tile is for the pages.

import type { ReactNode } from "react";
import { IconLayoutGrid } from "@tabler/icons-react";
import { tool, type Me, type TypeInfo } from "../api";
import { useLoad, type Read } from "../load";
import { formatNumber, typePlural } from "../format";
import { t } from "../i18n";
import { SpaceFrame, SpaceNav, type SpaceSection } from "./SpaceFrame";
import { useTypeGlyphs } from "./TypeIcon";
import { RETIRED_TYPES } from "../spaces";

/** How many records of each of `types` the person may read, by the type's name, shared with `ahead.ts`. */
export function typeCounts(types: TypeInfo[]): Read<Record<string, number>> {
  const names = types.map((type) => type.name);
  return {
    key: `type counts ${names.join(",")}`,
    load: async () => Object.fromEntries(await Promise.all(names.map((name) => tool("query", { type: name, limit: 1, fields: [] }).then((r) => [name, r.total] as const)))),
  };
}

/** How many records of each type the person may read, by the type's name. */
export function useTypeCounts(me: Me, onSignedOut: () => void) {
  return useLoad<Record<string, number>>(typeCounts(me.catalog.types), [], onSignedOut);
}

export function ExploreFrame({ me, at, routeKey, onSignedOut, children }: { me: Me; at?: string; routeKey: string; onSignedOut: () => void; children: ReactNode }) {
  const counts = useTypeCounts(me, onSignedOut);
  const glyphOf = useTypeGlyphs(me);
  const section = (name: string): SpaceSection => {
    const Glyph = glyphOf(name);
    return {
      href: `/explore/${encodeURIComponent(name)}`,
      label: typePlural(name),
      lead: <Glyph size={16} aria-hidden="true" />,
      count: counts.data?.[name] !== undefined ? formatNumber(counts.data[name]) : undefined,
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
      {children}
    </SpaceFrame>
  );
}
