// A list as a map: its records as one card, and a card for each set of records they lead to, one link away and two. It
// stands where the list's table does, and a click on a card opens that set as a list.

import { useMemo, useRef } from "react";
import { tool, type Me, type QueryArgs, type TypeInfo } from "../api";
import { formatNumber, label, lower, typePlural } from "../format";
import type { Pos } from "../graphlayout";
import { t } from "../i18n";
import { useLoad } from "../load";
import { navigate } from "../router";
import { None } from "../ui";
import { followHref, useFollows } from "./Follow";
import { GraphCanvas, short, type GEdge, type GNode } from "./GraphCanvas";
import { useTypeGlyphs } from "./TypeIcon";

/** How wide a card is and how far apart they are, down a column and across. */
const WIDE = 224;
const DOWN = 60;
const ACROSS = 96;
/** The most letters of a name that fit on one. */
const LONGEST = 24;

const pinned = (column: number, y: number): Pos => ({ x: column * (WIDE + ACROSS), y, vx: 0, vy: 0, pinned: true });

export function SetMap({ me, type, query, onTotal, onSignedOut }: { me: Me; type: TypeInfo; query: QueryArgs; onTotal: (total: number) => void; onSignedOut: () => void }) {
  const glyphOf = useTypeGlyphs(me);
  const follows = useFollows(me, type, query, onSignedOut);
  const own = useLoad<number>(
    () => tool("query", { ...query, limit: 0, fields: [] }).then((r) => {
      onTotal(r.total as number);
      return r.total as number;
    }),
    [JSON.stringify(query)],
    onSignedOut,
  );
  const places = useRef(new Map<string, Pos>());
  const nameOf = (steps: { name: string }[]) => steps.map((s) => s.name).join(".");
  const said = (count: number | undefined, to: string) => [count === undefined ? "" : formatNumber(count), lower(typePlural(to))].filter(Boolean).join(" ");
  const drawn = useMemo(() => {
    const nodes: GNode[] = [{ id: "", label: typePlural(type.name), sub: said(own.data, type.name), type: type.name, icon: glyphOf(type.name), card: true, wide: WIDE, focus: true }];
    const edges: GEdge[] = [];
    const at = new Map<string, Pos>();
    const node = (f: (typeof follows)[number], column: number, y: number) => {
      const id = nameOf(f.steps);
      nodes.push({ id, label: short(label(f.steps.at(-1)!.name), LONGEST), sub: short(said(f.count, f.to), LONGEST + 4), type: f.to, icon: glyphOf(f.to), card: true, wide: WIDE, quiet: f.count === 0 });
      edges.push({ from: nameOf(f.steps.slice(0, -1)), to: id, label: "" });
      at.set(id, pinned(column, y));
    };
    // Down the page link by link, each beside what it leads on to.
    let row = 0;
    for (const f of follows.filter((x) => x.steps.length === 1)) {
      const onward = follows.filter((x) => x.steps.length === 2 && x.steps[0].name === f.steps[0].name);
      onward.forEach((next, i) => node(next, 2, (row + i) * DOWN));
      node(f, 1, (row + (Math.max(onward.length, 1) - 1) / 2) * DOWN);
      row += Math.max(onward.length, 1);
    }
    at.set("", pinned(0, ((row - 1) / 2) * DOWN));
    return { nodes, edges, at };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [type.name, own.data, JSON.stringify(follows.map((f) => [nameOf(f.steps), f.count])), glyphOf]);
  if (!follows.length) return <None>{t("No links to follow.")}</None>;
  places.current = drawn.at;
  const open = (id?: string) => {
    const follow = id ? follows.find((f) => nameOf(f.steps) === id) : undefined;
    if (follow) navigate(followHref(type, query, follow));
  };
  return (
    <section className="set-map" aria-label={t("Map")} data-said>
      <GraphCanvas nodes={drawn.nodes} edges={drawn.edges} places={places} columns onSelect={open} onOpen={open} height="fill" label={t("{types} relationships", { types: typePlural(type.name) })} />
    </section>
  );
}
