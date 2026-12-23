// The model as a graph: each type a card with its record count, each link a named line. A line points from the
// type that has one of the other, so it reads as what a record has: an invoice's order, a vessel's owner. Picking a
// type shows what it is and how it links beside the graph.
//
// With `focus`, it's one type and the types it links to, for that type's own page.

import { useState, type ReactNode } from "react";
import type { Me, TypeInfo } from "../api";
import { formatNumber, label, plural, typeLabel, typePlural } from "../format";
import { navigate } from "../router";
import { GraphCanvas, type GEdge, type GNode } from "./GraphCanvas";
import { useTypeColours } from "../pages/Graph";
import { t } from "../i18n";
import { Button } from "../ui";

type Pair = { from: string; to: string; one: string[]; many: string[]; arrow: boolean };

/** One line per pair of linked types. A link and its inverse are one connection, named by the `one` side. */
export function typeLinks(all: TypeInfo[]): Pair[] {
  const pairs = new Map<string, Pair>();
  // Sepia's own types, such as decisions, aren't part of the firm's model, so they aren't on its map.
  const types = all.filter((ty) => !ty.builtin);
  for (const ty of types) {
    for (const m of ty.members.filter((x) => x.kind === "link" && x.to && types.some((y) => y.name === x.to))) {
      const key = [ty.name, m.to!].sort().join("|");
      const pair = pairs.get(key) ?? { from: ty.name, to: m.to!, one: [], many: [], arrow: false };
      if (m.cardinality === "one") {
        // The line points away from the type that holds the `one` link.
        if (!pair.one.length) {
          pair.from = ty.name;
          pair.to = m.to!;
        }
        pair.one.push(m.name);
        pair.arrow = true;
      } else pair.many.push(m.name);
      pairs.set(key, pair);
    }
  }
  return [...pairs.values()];
}

/** The links of one type, each with the type at its other end, both ways. */
function linksOf(type: TypeInfo, types: TypeInfo[]): { name: string; to: string; many: boolean; meaning?: string }[] {
  return type.members
    .filter((m) => m.kind === "link" && m.to && types.some((ty) => ty.name === m.to))
    .map((m) => ({ name: m.name, to: m.to!, many: m.cardinality !== "one", meaning: m.meaning }));
}

export function ModelGraph({ me, counts, height = 460, focus, actions }: {
  me: Me;
  counts?: Record<string, number>;
  height?: number;
  /** Only this type and the types it links to. */
  focus?: string;
  /** What can be done with a picked type, beside the graph. */
  actions?: (type: TypeInfo) => ReactNode;
}) {
  const colourOf = useTypeColours(me);
  const [selected, setSelected] = useState<string | undefined>(focus);
  const all = me.catalog.types;
  const pairs = typeLinks(all).filter((p) => !focus || p.from === focus || p.to === focus);
  const shown = focus ? new Set([focus, ...pairs.flatMap((p) => [p.from, p.to])]) : new Set(all.map((ty) => ty.name));
  const types = all.filter((ty) => shown.has(ty.name));

  const nodes: GNode[] = types.map((ty) => ({
    id: ty.name,
    label: typePlural(ty.name),
    sub: counts?.[ty.name] !== undefined ? plural(counts[ty.name], t("record"), t("records")) : undefined,
    type: ty.name,
    card: true,
    focus: ty.name === focus,
  }));
  const edges: GEdge[] = pairs.map((p) => ({
    from: p.from,
    to: p.to,
    label: (p.one.length ? p.one : p.many).map((n) => label(n).toLowerCase()).join(", "),
    arrow: p.arrow,
  }));
  const chosen = all.find((ty) => ty.name === selected);

  return (
    <div className="graph-layout">
      <GraphCanvas
        nodes={nodes}
        edges={edges}
        selected={selected}
        colourOf={colourOf}
        onSelect={(id) => setSelected(id ?? focus)}
        onOpen={(id) => navigate(`/explore/${encodeURIComponent(id)}`)}
        height={height}
        labelEdges={edges.length <= 16}
        rows
        label={focus ? t("{types} relationships", { types: typePlural(focus) }) : t("Model relationships")}
      />
      <aside className="graph-side">
        {chosen ? (
          <>
            <div className="graph-side-head">
              <span className="type-dot" style={{ background: colourOf(chosen.name) }} />
              <span className="strong">{typePlural(chosen.name)}</span>
              {counts?.[chosen.name] !== undefined ? <span className="quiet t-s">{formatNumber(counts[chosen.name])}</span> : null}
            </div>
            <p className="soft small mb-3">{chosen.meaning}</p>
            {linksOf(chosen, all).length ? (
              <>
                <div className="quiet t-s mb-1">{t("Links")}</div>
                <ul className="graph-links mb-3">
                  {linksOf(chosen, all).map((l) => (
                    <li key={l.name} title={l.meaning}>
                      <button type="button" className="link-button" onClick={() => setSelected(l.to)}>{label(l.name)}</button>
                      <span className="quiet"> · {l.many ? t("many {types}", { types: typePlural(l.to).toLowerCase() }) : t("one {type}", { type: typeLabel(l.to).toLowerCase() })}</span>
                    </li>
                  ))}
                </ul>
              </>
            ) : null}
            {(chosen.rules ?? []).length ? (
              <>
                <div className="quiet t-s mb-1">{t("Rules")}</div>
                <ul className="graph-links mb-3">
                  {(chosen.rules ?? []).map((r) => <li key={r.name} title={r.meaning}>{label(r.name)}</li>)}
                </ul>
              </>
            ) : null}
            <div className="graph-actions">
              {actions ? actions(chosen) : <Button onClick={() => navigate(`/explore/${encodeURIComponent(chosen.name)}`)}>{t("Open {types}", { types: typePlural(chosen.name).toLowerCase() })}</Button>}
            </div>
          </>
        ) : (
          <p className="quiet small">{t("Select a type to inspect.")}</p>
        )}
      </aside>
    </div>
  );
}
