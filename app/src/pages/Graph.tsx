// The records around one, drawn as a map: the record in the middle and a few of each link beside it, as cards that say
// which link they're from. Nothing here knows a business: the names and marks come from the model.

import { useMemo, useRef, useState } from "react";
import type { Icon } from "@tabler/icons-react";
import { tool, type Me } from "../api";
import { useLoad } from "../load";
import { navigate, openSheet } from "../router";
import { idOf, label, plural, typeOf } from "../format";
import { t } from "../i18n";
import { extent, GraphCanvas, short, type GEdge, type GNode } from "../components/GraphCanvas";
import type { Pos } from "../graphlayout";
import { plainText } from "../values";
import { Loading } from "../components/Loading";
import { useTypeGlyphs } from "../components/TypeIcon";
import { Problem } from "../ui";

type Flag = { rule: string; severity?: string | null };
type Shown = { object: string; title: unknown; flags?: Flag[] };
type NbLink = { link: string; to: string; cardinality: string; total?: number; records?: Shown[]; withheld?: boolean };
type Neighbourhood = { object: string; type: string; title: unknown; flags: Flag[]; links: NbLink[]; links_withheld?: number };

const RANK: Record<string, number> = { high: 3, medium: 2, low: 1 };

function worst(flags: Flag[]): string | null {
  return flags.reduce<string | null>((w, f) => ((RANK[f.severity ?? "low"] ?? 0) > (RANK[w ?? ""] ?? 0) ? f.severity ?? "low" : w), null);
}

/** How many records of one link the map draws, and how many when the record has more links than this. */
const MOST_OF_A_LINK = 3;
const MANY_LINKS = 4;
/** How wide a card is, so each side has a straight edge. */
const WIDE = 216;
/** The most letters of a name that fit on one. */
const LONGEST = 24;
/** How far apart cards are, down a side and from the record in the middle. */
const DOWN = 58;
const ACROSS = 72;

/** The map of a record. A record on it opens beside, and a link with more records than are drawn opens as a list. */
export function RecordGraph({ me, object, onSignedOut }: { me: Me; object: string; onSignedOut: () => void }) {
  const glyphOf = useTypeGlyphs(me);
  const read = useLoad<Neighbourhood>(() => tool("neighbourhood", { object }), [object], onSignedOut);
  const [selected, setSelected] = useState<string>();
  const places = useRef(new Map<string, Pos>());
  const drawn = useMemo(() => (read.data ? around(read.data, glyphOf) : undefined), [read.data, glyphOf]);
  if (!drawn) return read.problem ? <Problem className="block-foot">{read.problem}</Problem> : <Loading as="rows" />;
  places.current = drawn.places;
  const withheld = read.data?.links_withheld ?? 0;
  return (
    <>
      <GraphCanvas
        nodes={drawn.nodes}
        edges={drawn.edges}
        selected={selected}
        places={places}
        columns
        onSelect={(id) => {
          const list = id ? drawn.lists.get(id) : undefined;
          if (list) return navigate(`/explore/${typeOf(object)}/${encodeURIComponent(idOf(object))}/${list}`);
          setSelected(id);
          if (id && id !== object && drawn.records.has(id)) openSheet(id);
        }}
        height={drawn.height}
      />
      {withheld > 0 ? <p className="meta block-foot">{plural(withheld, t("withheld link"), t("withheld links"))}</p> : null}
    </>
  );
}

/** Where everything on a record's map goes: each link's records in one column, the links shared between the two sides. */
function around(nb: Neighbourhood, glyphOf: (type: string) => Icon) {
  const links = nb.links.filter((l) => l.withheld || (l.total ?? 0) > 0);
  const most = links.length > MANY_LINKS ? 1 : MOST_OF_A_LINK;
  const middle: GNode = { id: nb.object, label: short(plainText(nb.title) || nb.object, LONGEST), sub: label(nb.type), type: nb.type, severity: worst(nb.flags ?? []), card: true, focus: true, icon: glyphOf(nb.type), wide: WIDE };
  const sides: GNode[][] = [[], []];
  const edges: GEdge[] = [];
  const lists = new Map<string, string>();
  const records = new Set<string>();
  for (const l of links) {
    const side = sides[0].length <= sides[1].length ? sides[0] : sides[1];
    const add = (node: GNode, locked?: boolean) => {
      side.push(node);
      edges.push({ from: nb.object, to: node.id, label: "", locked });
    };
    const shown = (l.records ?? []).slice(0, most).filter((r) => r.object !== nb.object && !records.has(r.object));
    for (const r of shown) {
      records.add(r.object);
      add({ id: r.object, label: short(plainText(r.title) || r.object, LONGEST), sub: label(l.link), type: l.to, severity: worst(r.flags ?? []), card: true, icon: glyphOf(l.to), wide: WIDE });
    }
    const more = (l.total ?? 0) - shown.length;
    const id = `more:${l.link}`;
    if (l.withheld) add({ id, label: t("Withheld"), type: l.to, group: true, withheld: true }, true);
    else if (more > 0) {
      lists.set(id, l.link);
      add({ id, label: t("{n} more", { n: more }), type: l.to, group: true });
    }
  }
  const places = new Map<string, Pos>([[nb.object, { x: 0, y: 0, vx: 0, vy: 0, pinned: true }]]);
  sides.forEach((side, i) => side.forEach((node, at) => {
    // Cards on a side start at one line, so the column has a straight edge towards the record.
    const x = extent(middle).w + ACROSS + extent(node).w;
    places.set(node.id, { x: i ? x : -x, y: (at - (side.length - 1) / 2) * DOWN, vx: 0, vy: 0, pinned: true });
  }));
  const height = Math.max(240, Math.max(...sides.map((side) => side.length)) * DOWN + 48);
  return { nodes: [middle, ...sides.flat()], edges, places, lists, records, height };
}
