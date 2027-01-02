// What a change touches before it's published: what it breaks, who sees what, and drafting it again in words.

import { useEffect, useState } from "react";
import { ai, type Me } from "../api";
import { Link } from "../router";
import { andList, label, levelName, lower, plural, shortModel } from "../format";
import { Button, Checkbox, Field, Select } from "../ui";
import { k, t } from "../i18n";
import { Block } from "../components/RecordParts";
import { RowsTable, type Col } from "../components/RowsTable";
import { type Used, type Touches, type Change, Capital } from "./ChangeShared";

/** Who'd see a part, before and after, in words. */
function seenBy(s: Touches["sees"][number]): string {
  if (!s.was) return t("new ({level})", { level: String(s.now) });
  if (!s.now) return t("removed");
  return `${s.was} → ${s.now}`;
}

/** Format an assumption entry safely without raw JSON dumps. */
export function formatGuess(g: unknown): string {
  if (typeof g === "string") return g;
  if (g && typeof g === "object") {
    const obj = g as Record<string, unknown>;
    const text = obj.text ?? obj.message ?? obj.guess ?? obj.assumption ?? obj.summary;
    if (typeof text === "string" && text.trim()) return text;
    return Object.entries(obj)
      .filter(([, v]) => v != null && v !== "")
      .map(([k, v]) => `${label(k)}: ${typeof v === "string" ? v : String(v)}`)
      .join(" · ");
  }
  return String(g);
}

/** Said when something the reader isn't cleared for would break: no name and no count, only that it's there. */
export const BREAKS_ABOVE = k("Breaks something you can't see. Someone who can see it has to decide.");

/** One thing a change touches: what it is, why it's here, and where it's looked at. */
type Touched = { id: string; part: string; name: string; why?: string; breaks?: boolean; href?: string };

/** What uses what the change touches, what would break, and who would see more or less, at the reader's clearance. */
export function touchedBy(me: Me, tc: Touches): Touched[] {
  const reads = (what: string[]) => t("reads {what}", { what: andList(what.map(lower)) });
  const owner = (by: string) => (by === me.id ? t("you") : by);
  const used = (part: string, items: Used[]): Touched[] => items.map((u) => ({ id: `${part} ${u.type}.${u.name}`, part, name: u.said, why: reads(u.reads) }));
  const seen = (part: string, more: boolean): Touched[] =>
    tc.sees.filter((s) => (more ? s.more : s.less) > 0).map((s) => ({ id: `${part} ${s.name}`, part, name: s.name, why: `${seenBy(s)} · ${more ? "+" : "−"}${plural(more ? s.more : s.less, t("person"), t("people"))}` }));
  const whys = new Map(tc.breaks.map((b) => [`${b.kind} ${b.id}`, andList(b.why)]));
  return [
    ...seen(t("Gains access"), true),
    ...seen(t("Loses access"), false),
    ...used(t("Measures"), tc.measures),
    ...used(t("Rules"), tc.rules),
    ...used(t("Actions"), tc.actions),
    ...tc.boards.map((b) => ({ id: `board ${b.id}`, part: t("Boards and lists"), name: b.title, why: [owner(b.owner), whys.get(`board ${b.id}`) ?? b.charts.map((ch) => ch.title).join(", ")].join(" · "), breaks: b.charts.some((ch) => ch.breaks) })),
    ...tc.lists.map((l) => ({ id: `list ${l.id}`, part: t("Boards and lists"), name: l.title, why: [owner(l.owner), whys.get(`list ${l.id}`) ?? reads(l.reads)].join(" · "), breaks: l.breaks })),
    ...tc.agents.map((a) => ({ id: `agent ${a.id}`, part: t("Agents"), name: a.id, why: whys.get(`agent ${a.id}`) ?? andList(a.how), breaks: a.breaks, href: `/build/agents/${encodeURIComponent(a.id)}` })),
  ];
}

export function TouchedTable({ touched }: { touched: Touched[] }) {
  const cols: Col<Touched>[] = [
    { key: "name", label: t("Name"), said: true, cell: (x) => (x.href ? <Link href={x.href}>{x.name}</Link> : x.name) },
    { key: "why", label: t("Why"), cell: (x) => <span className="same" title={x.why}>{x.why ? <Capital text={x.why} /> : null}</span> },
    ...(touched.some((x) => x.breaks) ? [{ key: "state", label: t("State"), cell: (x: Touched) => (x.breaks ? <span className="kind alert">{t("Breaks")}</span> : null) }] : []),
  ];
  return <RowsTable label={t("What it touches")} rows={touched} cols={cols} rowKey={(x) => x.id} rowName={(x) => x.name} group={(x) => x.part} empty={t("Nothing else changes.")} attr="data-touched" />;
}

/** Drafting, for a change that hasn't been drafted, or one asked to change. */
export function DraftIt({ c, busy, act }: { c: Change; busy: boolean; act: (body: Record<string, unknown>, said?: string) => void }) {
  const [endpoints, setEndpoints] = useState<{ name: string; model: string; highest_level: string }[]>();
  const [endpoint, setEndpoint] = useState("");
  const [values, setValues] = useState(false);
  useEffect(() => {
    if (!c.may_let_values_through) return;
    ai.endpoints().then((r: { endpoints: { name: string; model: string; highest_level: string }[] }) => setEndpoints(r.endpoints), () => setEndpoints([]));
  }, [c.may_let_values_through]);
  const level = endpoints?.find((e) => e.name === endpoint)?.highest_level;
  const redraft = c.state === "changes_requested";
  return (
    <Block title={redraft ? t("Redraft") : t("Draft")}>
      <div className="block-form sheet-form">
        {c.notes ? <p className="said">{t("Requested changes: {notes}", { notes: c.notes })}</p> : null}
        {c.may_let_values_through && endpoints ? (
          <div className="ui-form">
            <Field label={t("AI model")}>
              <Select value={endpoint} onChange={setEndpoint} options={[{ value: "", label: t("Default") }, ...endpoints.map((e) => ({ value: e.name, label: shortModel(e.model), hint: t("Up to {level}", { level: levelName(e.highest_level) }) }))]} />
            </Field>
            {level && level !== c.top ? <Checkbox checked={values} onChange={setValues} label={t("Include sample values")} hint={t("Audit-logged. Unclassified values are treated as {level}.", { level: levelName(c.top) })} /> : null}
          </div>
        ) : null}
        <div className="sheet-foot">
          <Button variant="primary" disabled={busy} onClick={() => act({ do: "draft", endpoint: endpoint || undefined, allow_samples: values }, t("Drafting started."))}>{redraft ? t("Redraft") : t("Draft")}</Button>
        </div>
      </div>
    </Block>
  );
}
