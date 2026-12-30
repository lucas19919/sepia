// A type on its own page: its properties, logic, access and relations, all from `model_map` at the reader's clearance. A
// type they can't read shows only as withheld, with what it needs.

import { Fragment, useEffect, useMemo, useState, type ReactNode } from "react";
import { IconCalendar, IconCircleCheck, IconCoins, IconDatabase, IconHash, IconLetterCase, IconList, IconListSearch, IconLock, IconShield, IconBolt, IconFlag, IconMathFunction, IconTag } from "@tabler/icons-react";
import { Refused, SignedOut, tool, type Me } from "../api";
import { describe } from "../load";
import { Link, navigate, replace, useSearch } from "../router";
import { andList, formatNumber, label, lower, plural, typeLabel, typePlural } from "../format";
import { BuildShell, Restricted } from "../components/BuildTabs";
import { GraphCanvas, type GEdge, type GNode } from "../components/GraphCanvas";
import { useTypeGlyphs } from "../components/TypeIcon";
import { DescribeChange } from "../components/DescribeChange";
import { SideSheet } from "../components/SideSheet";
import { kindOf, resolve } from "../listquery";
import { EmptyState, Problem, Segmented } from "../ui";
import { useTypeColours } from "./Graph";
import { k, t } from "../i18n";
import { Loading } from "../components/Loading";

type Needs = { level: string; compartments: string[] };
type MapType = { name: string; withheld?: boolean; needs: Needs; meaning?: string; records?: number; values?: number; measures?: number; links?: number; rules?: number; actions?: number; parts_withheld?: number; sources?: string[] };
type MapLink = { from: string; to: string; name: string; inverse: string; many: boolean };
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
function useMap<T>(args: Record<string, unknown>, key: string, onSignedOut: () => void): { data?: T; refused?: boolean; problem?: string } {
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
function TypeGraph({ me, nodes, edges, focus, height, label: named }: { me: Me; nodes: GNode[]; edges: GEdge[]; focus?: string; height: number; label: string }) {
  const colourOf = useTypeColours(me);
  const open = (id?: string) => {
    if (id && id !== focus && !nodes.find((n) => n.id === id)?.faded) navigate(typePath(id));
  };
  return (
    <div className="ontology-graph" data-said>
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
  const actions = info && !held ? (
    <>
      <Link className="btn" href={`/explore/${encodeURIComponent(name)}`}><IconListSearch size={16} aria-hidden="true" />{t("Explore")}</Link>
      <DescribeChange me={me} type={name} />
    </>
  ) : undefined;
  return (
    <BuildShell at="ontology" title={typePlural(name)} actions={actions} loaded={Boolean(info || found.problem)}>
      <Problem>{found.problem}</Problem>
      {!info && !found.problem ? <Loading as="facts" n={8} card /> : null}
      {info && held ? (
        <section className="ontology-type" aria-label={typePlural(name)} data-type={name} data-withheld="">
          <ul className="ontology-facts" data-said>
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
    <section className="ontology-type" aria-label={typePlural(name)} data-type={name}>
      {info.meaning ? <p className="soft mb-3 measure" data-said>{info.meaning}</p> : null}
      <ul className="ontology-facts" data-said>
        <li><b className="num">{formatNumber(info.records ?? 0)}</b> {(info.records ?? 0) === 1 ? t("record") : t("records")}</li>
        <li><IconShield size={16} aria-hidden="true" />{needWords(info.needs)}</li>
        {sources.length ? <li><IconDatabase size={16} aria-hidden="true" />{sources.join(", ")}</li> : null}
      </ul>
      <div className="connect-filter">
        <Segmented
          views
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
      <div className="cards">
        {tab === "properties" ? <Properties me={me} info={info} withheld={withheld} /> : null}
        {tab === "logic" ? <Logic me={me} name={name} info={info} withheld={withheld} /> : null}
        {tab === "access" ? <Access me={me} info={info} /> : null}
        {tab === "relations" ? <Relations me={me} name={name} info={info} withheld={withheld} /> : null}
      </div>
      <PartSheet name={name} info={info} />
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
            <span className="ontology-lock"><IconLock size={14} aria-hidden="true" />{t("{parts} withheld · requires {needs}", { parts: plural(g.count, t(PART_WORDS[kind][0]), t(PART_WORDS[kind][1])), needs: needWords(g.needs) })}</span>
          </td>
        </tr>
      ))}
    </>
  );
}

/** Where a value comes from, in one line: its system, table and column, or the action that writes it. How it's read
 * from there, such as an expression or a mapping, is in the line's tooltip. */
function fromWords(from: From[], written: string[]): { text: string; how?: string; source: boolean } {
  const f = from[0];
  if (!f) {
    const actions = andList(written.map((a) => label(a.split(".").pop() ?? a)));
    return { text: written.length ? t("Written by {actions}", { actions }) : t("Computed"), source: false };
  }
  const how: string[] = [];
  if (f.sql) how.push(f.sql);
  if (f.map) how.push(Object.entries(f.map).map(([a, b]) => `${a} → ${b}`).join(", "));
  if (f.currency_from) how.push(t("Currency: {currency}", { currency: f.currency_from }));
  if (f.currency) how.push(f.currency);
  return { text: `${f.source} · ${f.table}${f.column ? `.${f.column}` : ""}`, how: how.join("\n") || undefined, source: true };
}

/** What a value is, at a glance, before its name. */
const KIND_ICONS: Record<string, typeof IconHash> = { integer: IconHash, decimal: IconHash, money: IconCoins, boolean: IconCircleCheck, date: IconCalendar, timestamp: IconCalendar, enum: IconList };
const kindIcon = (kind: string) => {
  const Icon = KIND_ICONS[kind] ?? IconLetterCase;
  return <Icon size={14} aria-hidden="true" />;
};

type Part = { at: string; icon: ReactNode; title: string; type: ReactNode; meaning?: string; from?: ReactNode; needs?: Needs; onOpen: () => void };
type Parts = { title: string; parts: Part[]; kind: string; withheld?: Withheld };

/** The parts of a type in one table, so its values, links, measures, rules and actions all line up. What a part needs is
 * said only where it's more than its type does. */
function PartTable({ label: named, info, groups }: { label: string; info: TypeMap; groups: Parts[] }) {
  const own = needWords(info.needs);
  const needs = (p: Part) => (p.needs && needWords(p.needs) !== own ? needWords(p.needs) : undefined);
  const shown = groups.filter((g) => g.parts.length || g.withheld);
  const all = shown.flatMap((g) => g.parts);
  const [from, held] = [all.some((p) => p.from !== undefined), all.some(needs)];
  const span = 4 + Number(from) + Number(held);
  return (
    <div className="list-grid parts" data-said>
      <table aria-label={named}>
        <colgroup>
          <col className="pick" />
          <col className="part-name" />
          <col className="part-type hide-narrow" />
          <col />
          {from ? <col className="part-from hide-narrow" /> : null}
          {held ? <col className="part-needs hide-narrow" /> : null}
        </colgroup>
        <thead>
          <tr>
            <th className="pick" />
            <th className="title"><span>{t("Name")}</span></th>
            <th className="hide-narrow"><span>{t("Type")}</span></th>
            <th><span>{t("Meaning")}</span></th>
            {from ? <th className="hide-narrow"><span>{t("From")}</span></th> : null}
            {held ? <th className="hide-narrow"><span>{t("Clearance")}</span></th> : null}
          </tr>
        </thead>
        {shown.map((g) => (
          <tbody key={g.title}>
            <tr className="part-group"><td className="pick" /><th colSpan={span - 1} scope="rowgroup">{g.title}<small>{formatNumber(g.parts.length)}</small></th></tr>
            {g.parts.map((p) => (
              <tr key={p.at} className="clickable" data-part={p.at} onClick={p.onOpen}>
                <td className="pick" />
                <td className="title">{p.icon}<button type="button" onClick={(e) => { e.stopPropagation(); p.onOpen(); }}>{p.title}</button></td>
                <td className="hide-narrow">{p.type}</td>
                <td className="same" title={p.meaning}>{p.meaning}</td>
                {from ? <td className="hide-narrow same">{p.from}</td> : null}
                {held ? <td className="hide-narrow">{needs(p) ? <span className="ontology-lock"><IconLock size={12} aria-hidden="true" />{needs(p)}</span> : null}</td> : null}
              </tr>
            ))}
            <WithheldRows groups={g.withheld} kind={g.kind} span={span} />
          </tbody>
        ))}
      </table>
    </div>
  );
}

function Properties({ me, info, withheld }: { me: Me; info: TypeMap; withheld: Record<string, Withheld> }) {
  const open = useOpenPart();
  const glyphOf = useTypeGlyphs(me);
  const values = info.values ?? [];
  const links = info.links ?? [];
  // Most values are a column of the type's own table, which the page names once. Its column is all there is to say then.
  const table = (f?: From) => (f ? `${f.source} · ${f.table}` : "");
  const sources = info.sources ?? [];
  const own = sources.length ? table(values.find((v) => v.from[0]?.source === sources[0].source)?.from[0]) : "";
  const from = (v: (typeof values)[number]) => {
    const f = v.from[0];
    const words = fromWords(v.from, v.written_by);
    return f?.column && table(f) === own ? <span className="source" title={words.text}>{f.column}</span> : words.source ? <span className="source" title={words.text}>{words.text}</span> : words.text;
  };
  return (
    <PartTable
      label={t("Properties")}
      info={info}
      groups={[
        { title: t("Values"), kind: "values", withheld: withheld.values, parts: values.map((v) => ({ at: `value:${v.name}`, icon: kindIcon(v.type), title: label(v.name, v.unit), type: typeWords(v.type, v.values), meaning: v.meaning, from: from(v), needs: v.needs, onOpen: () => open(`value:${v.name}`) })) },
        { title: t("Links"), kind: "links", withheld: withheld.links, parts: links.map((l) => { const Glyph = glyphOf(l.to); return { at: `link:${l.name}`, icon: <Glyph size={14} aria-hidden="true" />, title: label(l.name), type: l.many ? t("Many {types}", { types: lower(typePlural(l.to)) }) : t("One {type}", { type: lower(typeLabel(l.to)) }), meaning: l.meaning, needs: l.needs, onOpen: () => navigate(typePath(l.to)) }; }) },
      ]}
    />
  );
}

function approvalWords(approval: Approval): string {
  const one = (n: number) => (n === 0 ? t("None") : n <= 2 ? t("1 approver") : t("2 approvers"));
  if (approval.cases) {
    return approval.cases
      .map((c, i) => (c.when ? t("{who} when {when}", { who: one(c.eyes), when: conditionWords(c.when) }) : i > 0 ? t("otherwise {who}", { who: lower(one(c.eyes)) }) : one(c.eyes)))
      .join(", ");
  }
  if (approval.by_level) return Object.entries(approval.by_level).map(([level, n]) => `${capital(level)}: ${lower(one(n))}`).join(", ");
  return one(approval.eyes ?? 0);
}

const overWords = (name: string, over: "set" | "record") => (over === "set" ? t("Across {types}", { types: lower(typePlural(name)) }) : t("Per {type}", { type: lower(typeLabel(name)) }));
const kindWords = (r: { kind: string; severity?: string | null }) => (r.kind === "flag" ? (r.severity ? t("Signal · {severity}", { severity: r.severity }) : t("Signal")) : t("Check"));

/** Opens a part's sheet, or closes it, keeping the tab the page is on. */
function useOpenPart(): (part?: string) => void {
  const search = useSearch();
  return (part) => {
    const next = new URLSearchParams(search);
    if (part) next.set("sheet", part);
    else next.delete("sheet");
    const said = next.toString();
    replace(`${window.location.pathname}${said ? `?${said}` : ""}`);
  };
}

/** Everything about the part the address names: what it means, and its facts a line each. */
function PartSheet({ name, info }: { name: string; info: TypeMap }) {
  const open = useOpenPart();
  const [kind, part] = (useSearch().get("sheet") ?? "").split(":");
  const fields = (paths: string[]) => capital(andList(paths.map((p) => lower(label(p.replace(/^params\./, "").replace(/\./g, " "))))));
  const facts: [string, ReactNode][] = [];
  let title = "";
  let meaning = "";
  let icon = <IconTag size={16} aria-hidden="true" />;
  const value = kind === "value" ? info.values?.find((v) => v.name === part) : undefined;
  const measure = kind === "measure" ? info.measures?.find((m) => m.name === part) : undefined;
  const rule = kind === "rule" ? info.rules?.find((r) => r.name === part) : undefined;
  const action = kind === "action" ? info.actions?.find((a) => a.name === part) : undefined;
  if (value) {
    title = label(value.name, value.unit);
    meaning = value.meaning;
    const from = fromWords(value.from, value.written_by);
    const oneOf = Array.isArray(value.values) ? value.values : Object.keys(value.values ?? {});
    facts.push([t("Type"), typeWords(value.type, value.values)]);
    if (oneOf.length) facts.push([t("One of"), oneOf.map((o) => label(o)).join(", ")]);
    facts.push([t("From"), from.source ? <span className="source">{from.text}</span> : from.text]);
    if (from.how) facts.push([t("Read as"), <span className="source">{from.how}</span>]);
    facts.push([t("Clearance"), needWords(value.needs ?? info.needs)]);
  } else if (measure) {
    title = label(measure.name, measure.unit);
    meaning = measure.meaning;
    icon = <IconMathFunction size={16} aria-hidden="true" />;
    facts.push([t("Over"), overWords(name, measure.over)], [t("Clearance"), needWords(measure.needs ?? info.needs)]);
  } else if (rule) {
    title = label(rule.name);
    meaning = rule.meaning;
    icon = <IconFlag size={16} aria-hidden="true" />;
    facts.push([t("Kind"), kindWords(rule)]);
  } else if (action) {
    title = label(action.name);
    meaning = action.meaning;
    icon = <IconBolt size={16} aria-hidden="true" />;
    if (action.use_when) facts.push([t("When"), action.use_when]);
    facts.push([t("Approval"), approvalWords(action.approval)], [t("Clearance"), needWords(action.runs_at)]);
    for (const s of action.sends) facts.push([t("Sends to {system}", { system: label(s.system) }), <>{s.fields.length ? fields(s.fields) : "—"}{s.fields_withheld ? <span className="quiet"> {t("+{n} withheld", { n: s.fields_withheld })}</span> : null}</>]);
    if (action.afterwards.length) facts.push([t("Afterwards"), t("Sets {values}", { values: andList(action.afterwards.map((p) => lower(label(p)))) })]);
    facts.push([t("Undo"), action.undo ? label(action.undo) : t("Not reversible")]);
  } else {
    return null;
  }
  return (
    <SideSheet key={`${kind}:${part}`} mark={<span className="glyph brand">{icon}</span>} title={<span data-said>{title}</span>} label={title} onClose={() => open()}>
      {meaning ? <p className="soft small mt-1" data-said>{meaning}</p> : null}
      <dl className="pairs" data-said>
        {facts.map(([what, said]) => (
          <Fragment key={what}><dt>{what}</dt><dd>{said}</dd></Fragment>
        ))}
      </dl>
    </SideSheet>
  );
}

function Logic({ me, name, info, withheld }: { me: Me; name: string; info: TypeMap; withheld: Record<string, Withheld> }) {
  const open = useOpenPart();
  const measures = info.measures ?? [];
  const rules = info.rules ?? [];
  const actions = info.actions ?? [];
  if (!measures.length && !rules.length && !actions.length && !withheld.measures && !withheld.rules && !withheld.actions) {
    return <EmptyState>{t("No measures, rules or actions.")}</EmptyState>;
  }
  const type = me.catalog.types.find((x) => x.name === name);
  const measured = (over: "set" | "record") =>
    measures.filter((m) => m.over === over).map((m) => {
      const kind = type ? kindOf(resolve(me, type, m.name)) : "";
      return { at: `measure:${m.name}`, icon: kind ? kindIcon(kind) : <IconMathFunction size={14} aria-hidden="true" />, title: label(m.name, m.unit), type: kind ? typeWords(kind) : t("Measure"), meaning: m.meaning, needs: m.needs, onOpen: () => open(`measure:${m.name}`) };
    });
  return (
    <PartTable
      label={t("Logic")}
      info={info}
      groups={[
        { title: overWords(name, "record"), kind: "measures", withheld: withheld.measures, parts: measured("record") },
        { title: overWords(name, "set"), kind: "measures", parts: measured("set") },
        { title: t("Rules"), kind: "rules", withheld: withheld.rules, parts: rules.map((r) => ({ at: `rule:${r.name}`, icon: <IconFlag size={14} aria-hidden="true" />, title: label(r.name), type: r.kind === "flag" ? <span className={`sig ${r.severity ?? "low"}`}><i aria-hidden="true" />{t("Signal")}</span> : kindWords(r), meaning: r.meaning, onOpen: () => open(`rule:${r.name}`) })) },
        { title: t("Actions"), kind: "actions", withheld: withheld.actions, parts: actions.map((x) => ({ at: `action:${x.name}`, icon: <IconBolt size={14} aria-hidden="true" />, title: label(x.name), type: <span title={approvalWords(x.approval)}>{approvalWords(x.approval)}</span>, meaning: x.meaning, needs: x.runs_at, onOpen: () => open(`action:${x.name}`) })) },
      ]}
    />
  );
}

/** A long list of names, shortened to its first few and how many more. */
function shortList(names: string[], most = 3): string[] {
  return names.length <= most ? names : [...names.slice(0, most), t("{n} more", { n: names.length - most })];
}

type Column = NonNullable<TypeMap["matrix"]>["columns"][number];

/** Parts that ask for the same clearance, by name: the first few, and how many more. */
function partNames(columns: Column[]): string {
  const names = shortList(columns.flatMap((c) => c.parts.map((p) => lower(label(p.name)))));
  const held = columns.reduce((n, c) => n + c.withheld, 0);
  return [names.length ? andList(names) : "", held ? t("+{n} withheld", { n: held }) : ""].filter(Boolean).join(", ");
}

/** What one clearance sees of the type, said by whichever is shorter: what it sees, or what it doesn't. */
function seesWords(columns: Column[], sees: boolean[]): string {
  const [seen, not] = [columns.filter((_, i) => sees[i]), columns.filter((_, i) => !sees[i])];
  if (!not.length) return t("Everything");
  if (!seen.length) return t("Nothing");
  const size = (of: Column[]) => of.reduce((n, c) => n + c.parts.length + c.withheld, 0);
  return size(not) <= size(seen) ? t("All but {names}", { names: partNames(not) }) : t("Only {names}", { names: partNames(seen) });
}

/** Three columns that line up from one of the Access tab's tables to the next. */
function AccessTable({ label: named, heads, children }: { label: string; heads: [string, string, string?]; children: ReactNode }) {
  return (
    <div className="list-grid parts access" data-said>
      <table aria-label={named}>
        <colgroup>
          <col className="pick" />
          <col className="access-what" />
          <col />
          <col className="access-people" />
        </colgroup>
        <thead>
          <tr>
            <th className="pick" />
            <th className="title"><span>{heads[0]}</span></th>
            <th><span>{heads[1]}</span></th>
            <th className="n"><span>{heads[2]}</span></th>
          </tr>
        </thead>
        <tbody>{children}</tbody>
      </table>
    </div>
  );
}

/** Who sees what of the type: what each clearance covers, then the clearances people hold and what each of them sees. */
function Access({ me, info }: { me: Me; info: TypeMap }) {
  const { columns, rows } = info.matrix ?? { columns: [], rows: [] };
  const raised = info.raised ?? [];
  const held = rows.filter((r) => r.people > 0 || r.you);
  return (
    <>
      {columns.length ? (
        <AccessTable label={t("Who sees what")} heads={[t("What"), t("Clearance"), t("People")]}>
          {columns.map((c, i) => (
            <tr key={needWords(c.needs)}>
              <td className="pick" />
              <td className="title" title={capital(andList(c.parts.map((p) => lower(label(p.name)))))}>{capital(partNames([c]))}</td>
              <td><span className="ontology-lock"><IconLock size={12} aria-hidden="true" />{needWords(c.needs)}</span></td>
              <td className="n">{formatNumber(rows.reduce((n, r) => n + (r.sees[i] ? r.people : 0), 0))}</td>
            </tr>
          ))}
        </AccessTable>
      ) : null}
      {held.length ? (
        <AccessTable label={t("Clearances people hold")} heads={[t("Clearance"), t("Sees"), t("People")]}>
          {held.map((r) => (
            <tr key={`${r.level}|${r.compartments.join(",")}`} data-you={r.you ? "" : undefined}>
              <td className="pick" />
              <td className="title">
                {needWords({ level: r.level, compartments: r.compartments })}
                {r.you ? <small>{t("You")}</small> : null}
              </td>
              <td>{seesWords(columns, r.sees)}</td>
              <td className="n">{formatNumber(r.people)}</td>
            </tr>
          ))}
        </AccessTable>
      ) : null}
      {raised.length ? (
        <AccessTable label={t("Raised clearance")} heads={[t("Raised clearance"), t("When")]}>
          {raised.map((r) => (
            <tr key={`${r.to ?? ""}|${r.from_link ?? ""}|${r.when ?? ""}`}>
              <td className="pick" />
              <td className="title">{r.to ? capital(r.to) : t("As secret as its {link}", { link: r.from_link ? lower(label(r.from_link)) : t("linked record") })}</td>
              <td>{r.when ? conditionWords(r.when) : t("Always")}</td>
              <td className="n" />
            </tr>
          ))}
        </AccessTable>
      ) : null}
      {me.may_manage ? <Link className="access-more" href="/settings?tab=access">{t("Manage access in Settings")}</Link> : null}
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
      if (same) same.label = `${same.label}, ${lower(label(l.name))}`;
      else edges.push({ from: name, to: l.to, label: lower(label(l.name)), arrow: !l.many });
    }
    return { nodes, edges };
  }, [name, info.records, links]);
  const held = (withheld.links ?? []).reduce((n, g) => n + g.count, 0);
  return (
    <>
      {graph.nodes.length > 1 ? <TypeGraph me={me} nodes={graph.nodes} edges={graph.edges} focus={name} height={360} label={t("Relations")} /> : <EmptyState>{t("No links.")}</EmptyState>}
      {held ? (
        <div className="card">
          {(withheld.links ?? []).map((g, i) => (
            <div className="ontology-held-line" key={i} data-withheld="">
              <IconLock size={14} aria-hidden="true" />
              {t("{parts} withheld · requires {needs}", { parts: plural(g.count, t("link"), t("links")), needs: needWords(g.needs) })}
            </div>
          ))}
        </div>
      ) : null}
    </>
  );
}
