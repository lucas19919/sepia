// The model as a map: a card for each type, with the types it belongs to on its left, and a line for each two that are
// linked. It stands where the table of types does, and a click on a card opens the type.

import { useMemo, useRef } from "react";
import type { Me } from "../api";
import { plural, typePlural } from "../format";
import { layered, type Pos } from "../graphlayout";
import { t } from "../i18n";
import { navigate } from "../router";
import { typePath, type ModelMap as Model } from "../pages/Model";
import { GraphCanvas, short, type GEdge, type GNode } from "./GraphCanvas";
import { useTypeGlyphs } from "./TypeIcon";

/** How wide a card is, how tall with the space under it, and how far apart the columns are. */
const WIDE = 176;
const TALL = 46;
const UNDER = 14;
const ACROSS = 72;
/** The most letters of a name that fit on one. */
const LONGEST = 18;

export function ModelMap({ me, map }: { me: Me; map: Model }) {
  const glyphOf = useTypeGlyphs(me);
  const places = useRef(new Map<string, Pos>());
  const drawn = useMemo(() => {
    const nodes: GNode[] = map.types.map((x) => ({
      id: x.name,
      label: short(typePlural(x.name), LONGEST),
      sub: x.withheld ? t("Withheld") : plural(x.records ?? 0, t("record"), t("records")),
      type: x.name,
      icon: glyphOf(x.name),
      card: true,
      wide: WIDE,
      faded: Boolean(x.withheld),
    }));
    const known = new Set(map.types.map((x) => x.name));
    const links = map.links.filter((l) => l.from !== l.to && known.has(l.from) && known.has(l.to));
    const pairs = new Map(links.map((l) => [[l.from, l.to].sort().join("|"), l]));
    const edges: GEdge[] = [...pairs.values()].map((l) => ({ from: l.from, to: l.to, label: "" }));
    // What belongs to something is one column on from it, and a type with no links ends the first.
    const linked = new Set(edges.flatMap((e) => [e.from, e.to]));
    const ids = nodes.map((n) => n.id).filter((id) => linked.has(id));
    const placed = layered(ids, links.filter((l) => !l.many).map((l) => [l.from, l.to]), links.filter((l) => l.many).map((l) => [l.from, l.to]), new Map(ids.map((id) => [id, TALL])), UNDER, 1);
    const columns = new Map<number, string[]>([[0, []]]);
    for (const [id, p] of [...placed].sort((a, b) => a[1].x - b[1].x)) columns.set(p.y, [...(columns.get(p.y) ?? []), id]);
    columns.get(0)!.push(...nodes.map((n) => n.id).filter((id) => !linked.has(id)));
    const at = new Map<string, Pos>([...columns].flatMap(([column, down]) => down.map((id, i): [string, Pos] => [id, { x: column * (WIDE + ACROSS), y: i * (TALL + UNDER), vx: 0, vy: 0, pinned: true }])));
    return { nodes, edges, at };
  }, [map, glyphOf]);
  places.current = drawn.at;
  const open = (id?: string) => {
    if (id && !drawn.nodes.find((n) => n.id === id)?.faded) navigate(typePath(id));
  };
  return (
    <section className="set-map" aria-label={t("Map")} data-said>
      <GraphCanvas nodes={drawn.nodes} edges={drawn.edges} places={places} columns onSelect={open} onOpen={open} height="fill" label={t("The model's types")} />
    </section>
  );
}
