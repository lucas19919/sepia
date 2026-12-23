// Build -> Ontology, a type on its own page: where it sits,
// what it means, then four tabs. Properties are its values, each with where it's read from (which system, table and
// column), and its links; Logic its measures, rules and actions; Access who may see which of its parts; Relations the
// type and the types it links to. It's all from `model_map`, read at the reader's own clearance: a type they can't read
// shows only as withheld, with what it needs, and a part of a type they can't read is counted, never named.

import { useEffect, useMemo, useState, type ReactNode } from "react";
import { IconCheck, IconChevronRight, IconDatabase, IconListSearch, IconLock, IconShield, IconArrowUp, IconArrowFork } from "@tabler/icons-react";
import { Refused, SignedOut, tool, type Me } from "../api";
import { describe } from "../load";
import { Link, navigate, replace, useSearch } from "../router";
import { formatNumber, label, plural, typeLabel, typePlural } from "../format";
import { BuildShell, Restricted } from "../components/BuildTabs";
import { GraphCanvas, type GEdge, type GNode } from "../components/GraphCanvas";
import { TypeIcon } from "../components/TypeIcon";
import { DescribeChange } from "../components/DescribeChange";
import { Segmented } from "../ui";
import { useTypeColours } from "./Graph";
import { k, t } from "../i18n";

export type Needs = { level: string; compartments: string[] };
export type MapType = { name: string; withheld?: boolean; needs: Needs; meaning?: string; records?: number; values?: number; measures?: number; links?: number; rules?: number; actions?: number; parts_withheld?: number; sources?: string[] };
export type MapLink = { from: string; to: string; name: string; inverse: string; many: boolean };
export type ModelMap = { version: string; live_since?: string | null; levels: string[]; types: MapType[]; links: MapLink[]; sources: { name: string; connector: string }[] };

type From = { source: string; table: string; query: boolean; column?: string | null; sql?: string | null; map?: Record<string, string>; currency?: string; currency_from?: string };
type Withheld = { count: number; needs: Needs }[];
type Approval = { eyes?: number; by_level?: Record<string, number>; cases?: { when?: string | null; eyes: number }[] };
type TypeMap = {
  name: string;
  /** True for a type the reader can't read. Otherwise the parts withheld from them, by kind. */
  withheld?: boolean | Record<string, Withheld>;
  needs: Needs;
  meaning?: string;
  records?: number;
  sources?: { source: string }[];
  values?: { name: string; meaning: string; type: string; unit?: string; values?: Record<string, string> | string[]; needs?: Needs; from: From[]; written_by: string[] }[];
  measures?: { name: string; meaning: string; over: "set" | "record"; unit?: string; needs?: Needs }[];
  links?: { name: string; to: string; many: boolean; meaning?: string; needs?: Needs }[];
  rules?: { name: string; kind: string; meaning: string; severity?: string | null }[];
  actions?: { name: string; meaning: string; use_when: string; runs_at: Needs; approval: Approval; sends: { system: string; fields: string[]; fields_withheld: number }[]; afterwards: string[]; undo?: string | null }[];
  raised?: { when?: string | null; to?: string; from_link?: string | null }[];
  matrix?: { columns: { needs: Needs; parts: { kind: string; name: string }[]; withheld: number }[]; rows: { level: string; compartments: string[]; sees: boolean[]; people: number; you: boolean }[] };
};

function capital(text: string): string {
  return text.charAt(0).toUpperCase() + text.slice(1);
}

/** A clearance as a person reads it: "Internal · finance". */
export function needWords(n: Needs): string {
  return [capital(n.level ?? t("any level")), ...n.compartments].join(" · ");
}

function and(items: string[]): string {
  return items.length <= 1 ? (items[0] ?? "") : `${items.slice(0, -1).join(", ")} ${t("and")} ${items[items.length - 1]}`;
}

/** A condition from the model in words: `segment != null && segment == 'key_accounts'` reads "segment is key accounts". */
function conditionWords(expression: string): string {
  return expression
    .replace(/\b([\w.]+) != null && (?=\1\b)/g, "")
    .replace(/money\(\s*([\d.]+)\s*,\s*'(\w+)'\s*\)/g, "$1 $2")
    .replace(/\s*==\s*/g, ` ${t("is")} `)
    .replace(/\s*!=\s*/g, ` ${t("is not")} `)
    .replace(/\s*&&\s*/g, ` ${t("and")} `)
    .replace(/\s*\|\|\s*/g, ` ${t("or")} `)
    .replace(/'([^']*)'/g, "$1")
    .replace(/_/g, " ")
    .replace(/\./g, "’s ");
}

/** A value's type in a word or two. */
export function typeWords(type: string, values?: Record<string, string> | string[]): string {
  const words: Record<string, string> = {
    string: t("Text"),
    text: t("Text"),
    integer: t("Whole number"),
    decimal: t("Number"),
    money: t("Money"),
    boolean: t("Yes or no"),
    date: t("Date"),
    timestamp: t("Date and time"),
  };
  if (type === "enum") return t("One of {n}", { n: Array.isArray(values) ? values.length : Object.keys(values ?? {}).length });
  return words[type] ?? label(type);
}

/** A read of the map, which tells a refusal apart from a failure, so someone who may not look after the model is told so. */
export function useMap<T>(args: Record<string, unknown>, key: string, onSignedOut: () => void): { data?: T; refused?: boolean; problem?: string } {
  const [state, setState] = useState<{ data?: T; refused?: boolean; problem?: string; key?: string }>({});
  useEffect(() => {
    let current = true;
    tool("model_map", args).then(
      (data) => current && setState({ data: data as T, key }),
      (error) => {
        if (!current) return;
        if (error instanceof SignedOut) onSignedOut();
        setState({ refused: error instanceof Refused && error.code === "not_a_model_manager", problem: describe(error), key });
      },
    );
    return () => {
      current = false;
    };
    // The key is what the read depends on.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key]);
  return state.key === key ? state : {};
}

export const typePath = (name: string) => `/build/model/${encodeURIComponent(name)}`;

/** The types as a graph, a click opening one. A type the reader can't read is a faded card with nothing leading to it. */
export function TypeGraph({ me, nodes, edges, focus, height, label: named }: { me: Me; nodes: GNode[]; edges: GEdge[]; focus?: string; height: number; label: string }) {
  const colourOf = useTypeColours(me);
  const open = (id?: string) => {
    if (id && id !== focus && !nodes.find((n) => n.id === id)?.faded) navigate(typePath(id));
  };
  return (
    <div className="o-graph" data-said>
      <GraphCanvas nodes={nodes} edges={edges} selected={focus} colourOf={colourOf} onSelect={open} onOpen={open} height={height} labelEdges rows label={named} />
    </div>
  );
}

type Tab = "properties" | "logic" | "access" | "relations";
const TABS: Tab[] = ["properties", "logic", "access", "relations"];

/** One type, as far as the reader may read it. */
export function TypePage({ me, name, onSignedOut }: { me: Me; name: string; onSignedOut: () => void }) {
  const found = useMap<TypeMap>({ type: name }, `type:${name}`, onSignedOut);
  const asked = useSearch().get("tab") as Tab | null;
  const tab: Tab = asked && TABS.includes(asked) ? asked : "properties";
  if (found.refused) return <Restricted needs="model" />;
  const info = found.data;
  const held = info?.withheld === true;
  const title = (
    <span className="o-title">
      <Link href="/build/model" className="o-crumb">{t("Ontology")}</Link>
      <span className="o-slash" aria-hidden="true">/</span>
      <span className={held ? "o-held-mark" : undefined}><TypeIcon me={me} type={name} size={24} /></span>
      <span>{typePlural(name)}</span>
    </span>
  );
  const actions = info && !held ? (
    <>
      <Link className="btn" href={`/explore/${encodeURIComponent(name)}`}><IconListSearch size={16} aria-hidden="true" />{t("Explore")}</Link>
      <DescribeChange me={me} type={name} />
    </>
  ) : undefined;
  return (
    <BuildShell at="ontology" title={title} actions={actions} loaded={Boolean(info || found.problem)}>
      {found.problem ? <p className="problem" role="alert">{found.problem}</p> : null}
      {!info && !found.problem ? <p className="soft" aria-busy="true">{t("Loading…")}</p> : null}
      {info && held ? (
        <section className="o-type" aria-label={typePlural(name)} data-type={name} data-withheld="">
          <ul className="o-facts" data-said>
            <li><IconLock size={16} aria-hidden="true" />{t("Withheld · requires {needs}", { needs: needWords(info.needs) })}</li>
          </ul>
        </section>
      ) : null}
      {info && !held ? <TypeBody me={me} name={name} info={info} tab={tab} /> : null}
    </BuildShell>
  );
}

function TypeBody({ me, name, info, tab }: { me: Me; name: string; info: TypeMap; tab: Tab }) {
  const withheld = (typeof info.withheld === "object" ? info.withheld : {}) as Record<string, Withheld>;
  const values = info.values ?? [];
  const links = info.links ?? [];
  const measures = info.measures ?? [];
  const rules = info.rules ?? [];
  const actions = info.actions ?? [];
  const sources = [...new Set((info.sources ?? []).map((s) => s.source))];
  const count = (n: number) => <span className="count ml-1">{formatNumber(n)}</span>;
  return (
    <section className="o-type" aria-label={typePlural(name)} data-type={name}>
      {info.meaning ? <p className="soft mb-3 measure" data-said>{info.meaning}</p> : null}
      <ul className="o-facts" data-said>
        <li><b className="num">{formatNumber(info.records ?? 0)}</b> {(info.records ?? 0) === 1 ? t("record") : t("records")}</li>
        <li><IconShield size={16} aria-hidden="true" />{needWords(info.needs)}</li>
        {sources.length ? <li><IconDatabase size={16} aria-hidden="true" />{sources.join(", ")}</li> : null}
      </ul>
      <div className="mb-4">
        <Segmented
          aria-label={t("Type details")}
          value={tab}
          onChange={(v) => replace(`${typePath(name)}${v === "properties" ? "" : `?tab=${v}`}`)}
          options={[
            { value: "properties", label: <>{t("Properties")} {count(values.length + links.length)}</> },
            { value: "logic", label: <>{t("Logic")} {count(measures.length + rules.length + actions.length)}</> },
            { value: "access", label: t("Access") },
            { value: "relations", label: <>{t("Relations")} {count(new Set(links.map((l) => l.to)).size)}</> },
          ]}
        />
      </div>
      <div className="stack-4">
        {tab === "properties" ? <Properties me={me} info={info} withheld={withheld} /> : null}
        {tab === "logic" ? <Logic name={name} info={info} withheld={withheld} /> : null}
        {tab === "access" ? <Access me={me} info={info} /> : null}
        {tab === "relations" ? <Relations me={me} name={name} info={info} withheld={withheld} /> : null}
      </div>
    </section>
  );
}

const PART_WORDS: Record<string, [string, string]> = {
  values: [k("value"), k("values")],
  measures: [k("measure"), k("measures")],
  links: [k("link"), k("links")],
  rules: [k("rule"), k("rules")],
  actions: [k("action"), k("actions")],
};

/** The parts of a kind withheld from the reader: one line for each clearance they need, counted, never named. */
function WithheldRows({ groups, kind, span }: { groups?: Withheld; kind: string; span: number }) {
  return (
    <>
      {(groups ?? []).map((g, i) => (
        <tr key={i} data-withheld="">
          <td colSpan={span}>
            <span className="o-lock"><IconLock size={14} aria-hidden="true" />{t("{parts} withheld · requires {needs}", { parts: plural(g.count, t(PART_WORDS[kind][0]), t(PART_WORDS[kind][1])), needs: needWords(g.needs) })}</span>
          </td>
        </tr>
      ))}
    </>
  );
}

function Card({ title, count, label: named, children }: { title: string; count?: number; label?: string; children: ReactNode }) {
  return (
    <section className="pv-card" aria-label={named ?? title}>
      <h2>{title}{count !== undefined ? <span className="num">{formatNumber(count)}</span> : null}</h2>
      {children}
    </section>
  );
}

/** Where a value comes from, in one line: its system, table and column, or the action that writes it. How it's read
 * from there, such as an expression or a mapping, is in the line's tooltip. */
function fromWords(from: From[], written: string[]): { text: string; how?: string; source: boolean } {
  const f = from[0];
  if (!f) {
    const actions = and(written.map((a) => label(a.split(".").pop() ?? a)));
    return { text: written.length ? t("Written by {actions}", { actions }) : t("Computed"), source: false };
  }
  const how: string[] = [];
  if (f.sql) how.push(f.sql);
  if (f.map) how.push(Object.entries(f.map).map(([a, b]) => `${a} → ${b}`).join(", "));
  if (f.currency_from) how.push(t("Currency: {currency}", { currency: f.currency_from }));
  if (f.currency) how.push(f.currency);
  return { text: `${f.source} · ${f.table}${f.column ? `.${f.column}` : ""}`, how: how.join("\n") || undefined, source: true };
}

function Properties({ me, info, withheld }: { me: Me; info: TypeMap; withheld: Record<string, Withheld> }) {
  const values = info.values ?? [];
  const links = info.links ?? [];
  // A clearance only where a value needs more than its type: the rest read as the type does.
  const raised = values.some((v) => v.needs);
  return (
    <>
      <Card title={t("Values")} count={values.length}>
        <table className="table data" aria-label={t("Values")}>
          <thead><tr><th>{t("Value")}</th><th>{t("Meaning")}</th><th>{t("Type")}</th>{raised ? <th>{t("Clearance")}</th> : null}<th>{t("From")}</th></tr></thead>
          <tbody>
            {values.map((v) => {
              const from = fromWords(v.from, v.written_by);
              return (
                <tr key={v.name} data-value={v.name}>
                  <td data-said>{label(v.name, v.unit)}</td>
                  <td className="wrap" data-said>{v.meaning}</td>
                  <td>{typeWords(v.type, v.values)}</td>
                  {raised ? <td>{v.needs ? needWords(v.needs) : null}</td> : null}
                  <td title={from.how} data-said>{from.source ? <span className="source">{from.text}</span> : <span className="muted">{from.text}</span>}</td>
                </tr>
              );
            })}
            <WithheldRows groups={withheld.values} kind="values" span={raised ? 5 : 4} />
          </tbody>
        </table>
      </Card>
      {links.length || withheld.links ? (
        <Card title={t("Links")} count={links.length}>
          <table className="table data" aria-label={t("Links")}>
            <thead><tr><th>{t("Link")}</th><th>{t("To")}</th><th>{t("Meaning")}</th><th className="go" /></tr></thead>
            <tbody>
              {links.map((l) => (
                <tr key={l.name} className="clickable" data-link={l.name} onClick={() => navigate(typePath(l.to))}>
                  <td data-said><Link className="no-underline" href={typePath(l.to)}>{label(l.name)}</Link></td>
                  <td>
                    <span className="o-to"><TypeIcon me={me} type={l.to} size={20} />{l.many ? t("Many {types}", { types: typePlural(l.to).toLowerCase() }) : t("One {type}", { type: typeLabel(l.to).toLowerCase() })}</span>
                  </td>
                  <td className="wrap" data-said>{l.meaning}</td>
                  <td className="go"><IconChevronRight size={16} aria-hidden="true" /></td>
                </tr>
              ))}
              <WithheldRows groups={withheld.links} kind="links" span={4} />
            </tbody>
          </table>
        </Card>
      ) : null}
    </>
  );
}

function approvalWords(approval: Approval): string {
  const one = (n: number) => (n === 0 ? t("None") : n <= 2 ? t("1 approver") : t("2 approvers"));
  if (approval.cases) {
    return approval.cases
      .map((c, i) => (c.when ? t("{who} when {when}", { who: one(c.eyes), when: conditionWords(c.when) }) : i > 0 ? t("otherwise {who}", { who: one(c.eyes).toLowerCase() }) : one(c.eyes)))
      .join(", ");
  }
  if (approval.by_level) return Object.entries(approval.by_level).map(([level, n]) => `${capital(level)}: ${one(n).toLowerCase()}`).join(", ");
  return one(approval.eyes ?? 0);
}

function Logic({ name, info, withheld }: { name: string; info: TypeMap; withheld: Record<string, Withheld> }) {
  const measures = info.measures ?? [];
  const rules = info.rules ?? [];
  const actions = info.actions ?? [];
  const raisedMeasures = measures.some((m) => m.needs);
  const fields = (paths: string[]) => capital(and(paths.map((p) => label(p.replace(/^params\./, "").replace(/\./g, " ")).toLowerCase())));
  if (!measures.length && !rules.length && !actions.length && !withheld.measures && !withheld.rules && !withheld.actions) {
    return <p className="pv-quiet">{t("No measures, rules or actions.")}</p>;
  }
  return (
    <>
      {measures.length || withheld.measures ? (
        <Card title={t("Measures")} count={measures.length}>
          <table className="table data" aria-label={t("Measures")}>
            <thead><tr><th>{t("Measure")}</th><th>{t("Meaning")}</th><th>{t("Over")}</th>{raisedMeasures ? <th>{t("Clearance")}</th> : null}</tr></thead>
            <tbody>
              {measures.map((m) => (
                <tr key={m.name} data-measure={m.name}>
                  <td data-said>{label(m.name, m.unit)}</td>
                  <td className="wrap" data-said>{m.meaning}</td>
                  <td>{m.over === "set" ? t("Across {types}", { types: typePlural(name).toLowerCase() }) : t("Per {type}", { type: typeLabel(name).toLowerCase() })}</td>
                  {raisedMeasures ? <td>{m.needs ? needWords(m.needs) : null}</td> : null}
                </tr>
              ))}
              <WithheldRows groups={withheld.measures} kind="measures" span={raisedMeasures ? 4 : 3} />
            </tbody>
          </table>
        </Card>
      ) : null}
      {rules.length || withheld.rules ? (
        <Card title={t("Rules")} count={rules.length}>
          <table className="table data" aria-label={t("Rules")}>
            <thead><tr><th>{t("Rule")}</th><th>{t("Kind")}</th><th>{t("Meaning")}</th></tr></thead>
            <tbody>
              {rules.map((r) => (
                <tr key={r.name} data-rule={r.name}>
                  <td data-said>{label(r.name)}</td>
                  <td><span className="kind">{r.kind === "flag" ? (r.severity ? t("Signal · {severity}", { severity: r.severity }) : t("Signal")) : t("Check")}</span></td>
                  <td className="wrap" data-said>{r.meaning}</td>
                </tr>
              ))}
              <WithheldRows groups={withheld.rules} kind="rules" span={3} />
            </tbody>
          </table>
        </Card>
      ) : null}
      {actions.length || withheld.actions ? (
        <Card title={t("Actions")} count={actions.length}>
          {actions.map((a) => {
            const facts: [string, ReactNode][] = [];
            if (a.use_when) facts.push([t("When"), a.use_when]);
            facts.push([t("Approval"), approvalWords(a.approval)]);
            for (const s of a.sends) facts.push([t("Sends to {system}", { system: label(s.system) }), <>{s.fields.length ? fields(s.fields) : "—"}{s.fields_withheld ? <span className="muted"> {t("+{n} withheld", { n: s.fields_withheld })}</span> : null}</>]);
            if (a.afterwards.length) facts.push([t("Afterwards"), t("Sets {values}", { values: and(a.afterwards.map((p) => label(p).toLowerCase())) })]);
            return (
              <div className="o-action" key={a.name} data-action={a.name}>
                <div className="o-action-top">
                  <b data-said>{label(a.name)}</b>
                  <span className="o-tags">
                    <span className="kind">{t("Runs at {needs}", { needs: needWords(a.runs_at) })}</span>
                    <span className="kind">{a.undo ? t("Undone by {action}", { action: label(a.undo) }) : t("Not reversible")}</span>
                  </span>
                </div>
                <p data-said>{a.meaning}</p>
                <div className="o-facts-grid" style={{ ["--facts" as string]: Math.min(facts.length, 4) }}>
                  {facts.map(([what, said]) => (
                    <div className="o-fact" key={what} data-said><span>{what}</span>{said}</div>
                  ))}
                </div>
              </div>
            );
          })}
          {(withheld.actions ?? []).map((g, i) => (
            <div className="o-held-line" key={`w${i}`} data-withheld="">
              <IconLock size={14} aria-hidden="true" />
              {t("{parts} withheld · requires {needs}", { parts: plural(g.count, t("action"), t("actions")), needs: needWords(g.needs) })}
            </div>
          ))}
        </Card>
      ) : null}
    </>
  );
}

/** A long list of names, shortened to its first few and how many more. */
function shortList(names: string[], most = 3): string[] {
  return names.length <= most ? names : [...names.slice(0, most), t("{n} more", { n: names.length - most })];
}

function Access({ me, info }: { me: Me; info: TypeMap }) {
  const matrix = info.matrix;
  const raised = info.raised ?? [];
  return (
    <>
      {matrix ? (
        <Card title={t("Who sees what")} label={t("Access matrix")}>
          <div className="o-scroll">
            <table className="table data o-matrix" aria-label={t("Access matrix")}>
              <thead>
                <tr>
                  <th>{t("Clearance")}</th>
                  {matrix.columns.map((c, i) => (
                    <th key={i}>
                      <b data-said>
                        {c.parts.length ? capital(and(shortList(c.parts.map((p) => label(p.name).toLowerCase())))) : null}
                        {c.withheld ? `${c.parts.length ? ", " : ""}${t("+{n} withheld", { n: c.withheld })}` : null}
                      </b>
                      <em>{needWords(c.needs)}</em>
                    </th>
                  ))}
                  <th>{t("People")}</th>
                </tr>
              </thead>
              <tbody>
                {matrix.rows.map((r) => (
                  <tr key={`${r.level}|${r.compartments.join(",")}`} className={r.people === 0 ? "o-nobody" : undefined} data-you={r.you ? "" : undefined}>
                    <td>
                      {needWords({ level: r.level, compartments: r.compartments })}
                      {r.you ? <span className="kind o-you">{t("You")}</span> : null}
                    </td>
                    {r.sees.map((yes, i) =>
                      yes ? (
                        <td key={i} aria-label={t("Yes")}><span className="o-yes"><IconCheck size={14} aria-hidden="true" /></span></td>
                      ) : (
                        <td key={i} aria-label={t("No")}><span className="o-no" /></td>
                      ),
                    )}
                    <td className="num">{formatNumber(r.people)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </Card>
      ) : null}
      {raised.length || me.may_manage ? (
        <Card title={t("Raised clearance")} count={raised.length || undefined}>
          {raised.length ? (
            <table className="table data" aria-label={t("Raised clearance")}>
              <tbody>
                {raised.map((r, i) => (
                  <tr key={i} data-said>
                    <td className="go">{r.to ? <IconArrowUp size={16} aria-hidden="true" /> : <IconArrowFork size={16} aria-hidden="true" />}</td>
                    <td className="wrap fill">
                      {r.to
                        ? <>{capital(r.to)}{r.when ? <span className="muted"> {t("when {when}", { when: conditionWords(r.when) })}</span> : null}</>
                        : t("As secret as its {link}", { link: r.from_link ? label(r.from_link).toLowerCase() : t("linked record") })}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          ) : (
            <p className="o-empty">{t("None.")}</p>
          )}
          {me.may_manage ? <div className="o-foot"><Link href="/settings?tab=access">{t("Manage access in Settings")}</Link></div> : null}
        </Card>
      ) : null}
    </>
  );
}

/** The type and the types it links to, a link named on its line. */
function Relations({ me, name, info, withheld }: { me: Me; name: string; info: TypeMap; withheld: Record<string, Withheld> }) {
  const links = info.links ?? [];
  const graph = useMemo(() => {
    const nodes: GNode[] = [{ id: name, label: typePlural(name), sub: plural(info.records ?? 0, t("record"), t("records")), type: name, card: true, focus: true }];
    const edges: GEdge[] = [];
    for (const l of links) {
      if (!nodes.some((n) => n.id === l.to)) nodes.push({ id: l.to, label: typePlural(l.to), type: l.to, card: true });
      const same = edges.find((e) => e.from === name && e.to === l.to);
      if (same) same.label = `${same.label}, ${label(l.name).toLowerCase()}`;
      else edges.push({ from: name, to: l.to, label: label(l.name).toLowerCase(), arrow: !l.many });
    }
    return { nodes, edges };
  }, [name, info.records, links]);
  const held = (withheld.links ?? []).reduce((n, g) => n + g.count, 0);
  return (
    <>
      {graph.nodes.length > 1 ? <TypeGraph me={me} nodes={graph.nodes} edges={graph.edges} focus={name} height={360} label={t("Relations")} /> : <p className="pv-quiet">{t("No links.")}</p>}
      {held ? (
        <div className="pv-card">
          {(withheld.links ?? []).map((g, i) => (
            <div className="o-held-line" key={i} data-withheld="">
              <IconLock size={14} aria-hidden="true" />
              {t("{parts} withheld · requires {needs}", { parts: plural(g.count, t("link"), t("links")), needs: needWords(g.needs) })}
            </div>
          ))}
        </div>
      ) : null}
    </>
  );
}
