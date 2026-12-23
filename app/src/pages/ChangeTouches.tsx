// What a change touches before it's published: what it breaks, who sees what, and drafting it again in words.

import { useEffect, useState } from "react";
import { ai, type Me } from "../api";
import { Link } from "../router";
import { formatNumber, label, levelName, plural } from "../format";
import { Button, Checkbox, Field, Select } from "../ui";
import { shortModel } from "../components/SetupSpecs";
import { k, t } from "../i18n";
import { type Used, type Touches, type Change, Capital } from "./ChangeShared";

/** A list in words: "a, b and c". */
function andList(items: string[]): string {
  return items.length <= 1 ? items.join("") : `${items.slice(0, -1).join(", ")} ${t("and")} ${items[items.length - 1]}`;
}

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
const BREAKS_ABOVE = k("Breaks something above your clearance. Needs someone cleared for it.");

/** What uses what the change touches, what would break, and who would see more or less, at the reader's clearance. */
export function WhatItTouches({ me, c }: { me: Me; c: Change }) {
  const tc = c.touches;
  const head = <div className="section-head"><h2 className="section-title">{t("Impact")}</h2></div>;
  if (!tc) {
    return (
      <section className="section" aria-label={t("Impact")}>
        {head}
        <p className="soft">{t("Available once the draft is validated.")}</p>
      </section>
    );
  }
  const used = (items: Used[]) => (
    <ul className="touches">
      {items.map((u) => (
        <li key={`${u.type}.${u.name}`}>
          <b>{u.said}</b>
          <span className="meta"> {t("reads {what}", { what: andList(u.reads.map((r) => r.toLowerCase())) })}</span>
        </li>
      ))}
    </ul>
  );
  const owner = (by: string) => (by === me.id ? t("you") : by);
  const more = tc.sees.filter((s) => s.more > 0);
  const less = tc.sees.filter((s) => s.less > 0);
  const empty =
    tc.measures.length === 0 &&
    tc.rules.length === 0 &&
    tc.actions.length === 0 &&
    tc.boards.length === 0 &&
    tc.lists.length === 0 &&
    tc.agents.length === 0 &&
    tc.breaks.length === 0 &&
    !tc.above &&
    tc.more === 0 &&
    tc.less === 0;
  return (
    <section className="section" aria-label={t("Impact")} data-touches>
      {head}
      {empty ? (
        <p className="soft">{t("No downstream impact.")}</p>
      ) : (
        <dl className="pairs">
          {tc.measures.length > 0 ? (
            <>
              <dt>{t("Measures")}</dt>
              <dd>{used(tc.measures)}</dd>
            </>
          ) : null}
          {tc.rules.length > 0 ? (
            <>
              <dt>{t("Rules")}</dt>
              <dd>{used(tc.rules)}</dd>
            </>
          ) : null}
          {tc.actions.length > 0 ? (
            <>
              <dt>{t("Actions")}</dt>
              <dd>{used(tc.actions)}</dd>
            </>
          ) : null}
          {tc.boards.length > 0 || tc.lists.length > 0 ? (
            <>
              <dt>{t("Boards and lists")}</dt>
              <dd>
                <ul className="touches">
                  {tc.boards.map((b) => (
                    <li key={`board ${b.id}`}>
                      <span>{b.title}</span>
                      <span className="meta"> · {t("board")} · {owner(b.owner)}: </span>
                      {b.charts.map((ch, i) => (
                        <span key={ch.id}>
                          {i > 0 ? "; " : ""}
                          {ch.title}
                          {ch.breaks ? <span className="kind alert">{t("Breaks")}</span> : null}
                        </span>
                      ))}
                    </li>
                  ))}
                  {tc.lists.map((l) => (
                    <li key={`list ${l.id}`}>
                      <b>{l.title}</b>
                      <span className="meta"> · {t("list")} · {owner(l.owner)} · {t("reads {what}", { what: andList(l.reads.map((r) => r.toLowerCase())) })}</span>
                      {l.breaks ? <span className="kind alert">{t("Breaks")}</span> : null}
                    </li>
                  ))}
                </ul>
              </dd>
            </>
          ) : null}
          {tc.agents.length > 0 ? (
            <>
              <dt>{t("Agents")}</dt>
              <dd>
                <ul className="touches">
                  {tc.agents.map((a) => (
                    <li key={a.id}>
                      <Link href={`/build/agents/${encodeURIComponent(a.id)}`}>{a.id}</Link>
                      <span className="meta"> {andList(a.how)}</span>
                      {a.breaks ? <span className="kind alert">{t("Breaks")}</span> : null}
                    </li>
                  ))}
                </ul>
              </dd>
            </>
          ) : null}
          {tc.breaks.length > 0 || tc.above ? (
            <>
              <dt>{t("Breaking")}</dt>
              <dd>
                {tc.breaks.length > 0 ? (
                  <ul className="touches" aria-label={t("Breaking changes")}>
                    {tc.breaks.map((b) => <li key={`${b.kind} ${b.id} ${b.name}`}><b>{b.name}</b>: <Capital text={andList(b.why)} />.</li>)}
                  </ul>
                ) : null}
                {tc.above ? <p className="signal" data-breaks-above>{t(BREAKS_ABOVE)}</p> : null}
              </dd>
            </>
          ) : null}
          {tc.more > 0 ? (
            <>
              <dt>{t("Gains access")}</dt>
              <dd>
                <span>{plural(tc.more, t("person"), t("people"))}</span>
                <ul className="touches">{more.map((s) => <li key={s.name}><b>{s.name}</b><span className="meta">: {seenBy(s)} · +{formatNumber(s.more)}</span></li>)}</ul>
              </dd>
            </>
          ) : null}
          {tc.less > 0 ? (
            <>
              <dt>{t("Loses access")}</dt>
              <dd>
                <span>{plural(tc.less, t("person"), t("people"))}</span>
                <ul className="touches">{less.map((s) => <li key={s.name}><b>{s.name}</b><span className="meta">: {seenBy(s)} · −{formatNumber(s.less)}</span></li>)}</ul>
              </dd>
            </>
          ) : null}
        </dl>
      )}
    </section>
  );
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
    <section className="section" aria-label={redraft ? t("Redraft") : t("Draft")}>
      <div className="section-head"><h2 className="section-title">{redraft ? t("Redraft") : t("Draft")}</h2></div>
      {c.notes ? <p className="said">{t("Requested changes: {notes}", { notes: c.notes })}</p> : null}
      {c.may_let_values_through && endpoints ? (
        <div className="ui-form">
          <Field label={t("AI model")}>
            <Select value={endpoint} onChange={setEndpoint} options={[{ value: "", label: t("Default") }, ...endpoints.map((e) => ({ value: e.name, label: shortModel(e.model), hint: t("Up to {level}", { level: levelName(e.highest_level) }) }))]} />
          </Field>
          {level && level !== c.top ? <Checkbox checked={values} onChange={setValues} label={t("Include sample values")} hint={t("Audit-logged. Unclassified values are treated as {level}.", { level: levelName(c.top) })} /> : null}
        </div>
      ) : null}
      <div className="btn-row draft-actions">
        <Button variant="primary" disabled={busy} onClick={() => act({ do: "draft", endpoint: endpoint || undefined, allow_samples: values }, t("Drafting started."))}>{redraft ? t("Redraft") : t("Draft")}</Button>
      </div>
    </section>
  );
}
