// A dossier's sections: its measures, its values with where each came from, and its links.

import { Fragment, useState, type ReactNode } from "react";
import { tool, type Me, type TypeInfo } from "../api";
import { describe } from "../load";
import { Link } from "../router";
import { formatDate, formatStamp, label, plural, typeLabel, typePlural } from "../format";
import { t } from "../i18n";
import { IconX } from "@tabler/icons-react";
import { SheetLink, Value } from "../components/Value";
import { Badge, Button, Field, Popover, TextInput } from "../ui";
import { SourceMark } from "../components/Quote";
import { DocumentSays, plainText } from "../components/FactView";
import { Withheld } from "../components/RecordParts";
import type { ValueSource, Measure, ActionRecord, OtherName, SemanticObject } from "./DossierTypes";

export { plainText };

/** The app's words with each `{blank}` filled by a node, such as a value, where the reader's language puts it. */
export function fill(text: string, parts: Record<string, ReactNode>): ReactNode {
  return text.split(/\{(\w+)\}/).map((piece, i) => <Fragment key={i}>{i % 2 ? parts[piece] : piece}</Fragment>);
}

/** "1 value withheld" */
function withheldLine(n: number | undefined, one: string, many: string): ReactNode {
  if (!n) return null;
  return (
    <Withheld className="dossier-withheld">{t("{count} withheld", { count: plural(n, one, many) })}</Withheld>
  );
}

/** Where one value came from, as the binding read it: its table and column, or that it was worked out. */
function sourceText(s: ValueSource | undefined): string {
  if (!s) return "";
  const table = s.table ? s.table.split(".").pop() : undefined;
  if (s.column) return table ? `${table}.${s.column}` : `${s.system}: ${s.column}`;
  if (s.worked_out) return t("{name} (computed)", { name: table ?? s.system });
  return s.system;
}

/** Where a number came from, one click away: the read that gives it, and the part it's cited by. */
function Cited({ measure, children }: { measure: Measure; children: ReactNode }) {
  const read = measure.read.tool === "compute" ? t("Computed by {name}", { name: String(measure.read.args.function) }) : t("Count of {name}", { name: String(measure.read.args.link) });
  return (
    <Popover
      trigger={
        <button type="button" className="dossier-figure" aria-label={t("{name}: source", { name: label(measure.name, measure.unit) })}>
          {children}
        </button>
      }
    >
      <div className="dossier-cite">
        <b>{label(measure.name, measure.unit)}</b>
        <p className="soft small">{measure.meaning}</p>
        <p className="meta">{read}</p>
        <p className="source">{measure.part}</p>
      </div>
    </Popover>
  );
}

/** A share from 0 to 1, as a percentage, or a dash when there's nothing to share. */
function percent(share: number | null): string {
  return share === null || share === undefined ? "–" : `${Math.round(share * 100)}%`;
}

/** An agent's record for each action it proposed: how often a person approved it, and how often the signals on its
 * records closed after its write was done. */
function ByAction({ records }: { records: ActionRecord[] }) {
  return (
    <div className="table-wrap mt-2">
    <table className="table data" aria-label={t("Its record for each action")} data-by-action>
      <thead>
        <tr>
          <th>{t("Action")}</th>
          <th>{t("Proposed")}</th>
          <th>{t("Approved")}</th>
          <th>{t("Autonomous")}</th>
          <th>{t("Done")}</th>
          <th>{t("Signals closed")}</th>
        </tr>
      </thead>
      <tbody>
        {records.map((a) => (
          <tr key={a.action} data-action={a.action}>
            <td title={a.meaning ?? undefined}>{label(a.action.slice(a.action.indexOf(".") + 1))}</td>
            <td>{a.decision_count}</td>
            <td>{percent(a.approval_rate)}</td>
            <td>{a.alone_count}</td>
            <td>{a.done_count}</td>
            <td>{percent(a.closed_rate)}</td>
          </tr>
        ))}
      </tbody>
    </table>
    </div>
  );
}

/** Split an entity's computed measures into:
 * - up to 4 hero KPI figures that have a value (numeric/money/date/count, excluding redundant `label`),
 * - active boolean status chips (`true` flags like Late / Production at risk),
 * - and overflow measures (5th+ computed values and non-true booleans) that belong in the Details card. */
function splitMeasures(r: SemanticObject, type?: TypeInfo) {
  const raw = (r.measures?.measures ?? []).filter((m) => m.name !== "label");
  const first = type?.shows_first?.measures ?? [];
  const ordered = [
    ...first.map((name) => raw.find((m) => m.name === name)).filter((m): m is Measure => !!m),
    ...raw.filter((m) => !first.includes(m.name)),
  ];
  const isBool = (m: Measure) => m.returns === "boolean" || typeof m.value === "boolean";
  const none = (m: Measure) => m.value === null || m.value === undefined;
  const nonBooleans = ordered.filter((m) => !isBool(m) && !none(m));
  const booleans = ordered.filter(isBool);
  return {
    hero: nonBooleans.slice(0, 4),
    trueChips: booleans.filter((m) => m.value === true),
    overflow: [...nonBooleans.slice(4), ...ordered.filter((m) => !isBool(m) && none(m)), ...booleans.filter((m) => m.value !== true)],
  };
}

function chipLabel(name: string): string {
  const text = label(name);
  return text.startsWith("Is ") ? text.slice(3, 4).toUpperCase() + text.slice(4) : text;
}

export function MeasuresSection({ r, type }: { r: SemanticObject; type?: TypeInfo }) {
  const { hero, trueChips } = splitMeasures(r, type);
  if (hero.length === 0 && trueChips.length === 0 && !r.measures?.by_action?.length && !r.measures?.withheld) return null;
  return (
    <section className="section" aria-label={t("Measures")} data-section="measures">
      {hero.length > 0 ? (
        <div className="dossier-figures">
          {hero.map((m) => (
            <Cited key={m.name} measure={m}>
              <div className="figure-label">{label(m.name, m.unit)}</div>
              <div className="figure-value">
                <Value value={m.value} unit={m.unit} />
              </div>
            </Cited>
          ))}
        </div>
      ) : null}
      {trueChips.length > 0 ? (
        <div className="dossier-chips" aria-label={t("Status")}>
          {trueChips.map((m) => {
            const read = m.read.tool === "compute" ? t("Computed by {name}", { name: String(m.read.args.function) }) : t("Count of {name}", { name: String(m.read.args.link) });
            return (
              <Popover
                key={m.name}
                trigger={
                  <button type="button" className="dossier-chip" aria-label={t("{name}: source", { name: label(m.name) })}>
                    {chipLabel(m.name)}
                  </button>
                }
              >
                <div className="dossier-cite">
                  <b>{label(m.name)}</b>
                  <p className="soft small">{m.meaning}</p>
                  <p className="meta">{read}</p>
                  <p className="source">{m.part}</p>
                </div>
              </Popover>
            );
          })}
        </div>
      ) : null}
      {r.measures?.by_action?.length ? <ByAction records={r.measures.by_action} /> : null}
      {withheldLine(r.measures?.withheld, t("measure"), t("measures"))}
      {r.measures?.shows === "today" ? <p className="meta mt-2" data-today>{t("Computed from current data.")}</p> : null}
    </section>
  );
}

/** What else a record is called, behind its name: people add one, or take one off, and search and documents know it by it. */
function OtherNames({ object, names, onChanged }: { object: string; names: OtherName[]; onChanged: () => void }) {
  const [name, setName] = useState("");
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string>();
  const change = async (args: { name: string; remove?: boolean }) => {
    setBusy(true);
    setProblem(undefined);
    try {
      await tool("set_other_name", { object, ...args });
      setName("");
      onChanged();
    } catch (error) {
      setProblem(describe(error));
    } finally {
      setBusy(false);
    }
  };
  return (
    <form className="other-names" onSubmit={(e) => { e.preventDefault(); if (name.trim()) void change({ name }); }}>
      {names.map((n) => (
        <span className="btn-row" key={plainText(n.name)}>
          <span className="grow">{plainText(n.name)}</span>
          <Button variant="ghost" size="s" type="button" disabled={busy} label={t("Remove {name}", { name: plainText(n.name) })} icon={<IconX size={14} aria-hidden="true" />} onClick={() => change({ name: plainText(n.name), remove: true })} />
        </span>
      ))}
      <Field label={t("Also called")}>
        <TextInput value={name} maxLength={120} onChange={(e) => setName(e.target.value)} />
      </Field>
      {name.trim() ? <Button size="s" type="submit" disabled={busy}>{t("Add")}</Button> : null}
      {problem ? <p className="small" role="alert">{problem}</p> : null}
    </form>
  );
}

/** `names` reads the record again once its other names change. Without it, nobody may change them here. */
export function ValuesSection({ r, type, me, object, names }: { r: SemanticObject; type?: TypeInfo; me: Me; object: string; names?: () => void }) {
  const [showSources, setShowSources] = useState(false);
  const values = r.values?.values ?? [];
  const { overflow } = splitMeasures(r, type);
  if (values.length === 0 && overflow.length === 0 && !r.values?.withheld) return null;
  const toConfirm = values.filter((v) => v.read_from?.state === "to_confirm").length;

  return (
    <section className="section" aria-label={t("Values")} data-section="values">
      <div className="section-head">
        <h2 className="h2">{t("Values")}</h2>
        {toConfirm ? <Badge tone="decide" data-to-confirm-count>{t("{count} to confirm", { count: toConfirm })}</Badge> : null}
        <span className="grow" />
        <Button variant="ghost" size="s" aria-pressed={showSources} onClick={() => setShowSources((s) => !s)}>
          {showSources ? t("Hide sources") : t("Sources")}
        </Button>
      </div>
      <div className="card dossier-kv">
        {values.map((v) => {
          const src = sourceText(v.source);
          const changed = v.first_read ? t("First read") : v.changed_at ? formatStamp(v.changed_at) : "";
          const read = v.read_from;
          const waiting = read?.state === "to_confirm";
          const inner = (
            <>
              <span className="meta">{label(v.name, v.unit)}</span>
              <span className="dossier-kv-value">
                {v.erased ? (
                  <span className="erased" data-erased>{t("Erased")}</span>
                ) : waiting ? (
                  // Read from a document and not confirmed yet: what was read, marked until a person decides it.
                  <span className="read-value" data-to-confirm>
                    <Value value={read?.value} unit={v.unit} />
                  </span>
                ) : (
                  <Value value={v.value} unit={v.unit} values={type?.members.find((m) => m.name === v.name)?.values} />
                )}
              </span>
              {showSources && (src || changed) ? (
                <span className="dossier-kv-source">
                  {src ? <span className="source">{src}</span> : null}
                  {src && changed ? " · " : null}
                  {changed}
                </span>
              ) : null}
            </>
          );
          const popover = (trigger: ReactNode) => (
            <Popover
              key={v.name}
              trigger={trigger}
            >
              <div className="dossier-cite">
                <b>{label(v.name, v.unit)}</b>
                {v.meaning ? <p className="soft small">{v.meaning}</p> : null}
                {src ? <p className="source">{src}{v.source?.system ? ` (${v.source.system})` : ""}</p> : null}
                {changed ? <p className="meta">{changed}</p> : null}
                {v.by_source && v.by_source.length > 1 ? (
                  <ul className="dossier-offers" aria-label={t("What each system holds for {name}", { name: label(v.name, v.unit) })}>
                    {v.by_source.map((o) => (
                      <li key={o.row} className="meta">
                        <span className="source">{o.system}</span> <Value value={o.value} unit={v.unit} />
                        {o.won ? <span className="dossier-won"> · {t("used")}</span> : null}
                      </li>
                    ))}
                  </ul>
                ) : null}
                {names && v.name === type?.title ? <OtherNames object={object} names={r.identity.other_names ?? []} onChanged={names} /> : null}
                {waiting ? (
                  <p className="meta">
                    {t("Now")}: <Value value={v.value} unit={v.unit} />
                  </p>
                ) : null}
              </div>
            </Popover>
          );
          const says = v.document_says;
          if (!read && !says) {
            return popover(
              <button type="button" className="dossier-kv-item" data-value={v.name}>
                {inner}
              </button>,
            );
          }
          // A value read from a document carries a mark of where, which opens the document beside the dossier. One a
          // document says otherwise about says what, and leads to where it's decided.
          return (
            <div key={v.name} className={waiting ? "dossier-kv-item quoted to-confirm" : "dossier-kv-item quoted"} data-value={v.name} data-read={read?.state}>
              {popover(
                <button type="button" className="dossier-kv-open">
                  {inner}
                </button>,
              )}
              {says ? <DocumentSays says={says} object={object} unit={v.unit} values={type?.members.find((m) => m.name === v.name)?.values} /> : null}
              {read ? (
                <span className="kv-foot">
                  <SourceMark quote={read.quote} value={v.name} />
                  {waiting ? <Badge tone="decide">{t("To confirm")}</Badge> : null}
                </span>
              ) : null}
            </div>
          );
        })}
        {overflow.map((m) => {
          const read = m.read.tool === "compute" ? t("Computed by {name}", { name: String(m.read.args.function) }) : t("Count of {name}", { name: String(m.read.args.link) });
          return (
            <Popover
              key={`m:${m.name}`}
              trigger={
                <button type="button" className="dossier-kv-item" data-value={m.name}>
                  <span className="meta">{label(m.name, m.unit)}</span>
                  <span className="dossier-kv-value">
                    <Value value={m.value} unit={m.unit} />
                  </span>
                  {showSources ? <span className="dossier-kv-source">{read}</span> : null}
                </button>
              }
            >
              <div className="dossier-cite">
                <b>{label(m.name, m.unit)}</b>
                <p className="soft small">{m.meaning}</p>
                <p className="meta">{read}</p>
                <p className="source">{m.part}</p>
              </div>
            </Popover>
          );
        })}
      </div>
      {r.values?.withheld ? (
        <Withheld className="dossier-withheld">
          {t("{count} withheld", { count: plural(r.values.withheld, t("value"), t("values")) })}
          {me.kind === "person" && !r.as_of ? <AskAccess object={object} /> : null}
        </Withheld>
      ) : null}
    </section>
  );
}

export function LinksSection({ r, object }: { r: SemanticObject; object: string }) {
  // A link with nothing at its end says nothing.
  const links = (r.links?.links ?? []).filter((l) => l.count > 0);
  if (links.length === 0 && !r.links?.withheld) return null;
  const typeName = object.slice(0, object.indexOf("/"));
  const id = object.slice(object.indexOf("/") + 1);
  return (
    <section className="section" aria-label={t("Linked")} data-section="links">
      <div className="section-head">
        <h2 className="h2">{t("Linked")}</h2>
      </div>
      <div className="dossier-links">
        {links.map((l, i) => {
          // One that leads to records of several types, as a document's do, has no list of its own in Explore.
          const count = l.to ? plural(l.count, typeLabel(l.to).toLowerCase(), typePlural(l.to).toLowerCase()) : plural(l.count, t("record"), t("records"));
          return (
          <div className="card" key={l.link} data-link={l.link} data-shows={l.shows}>
            <div className="group-head">
              <span className={`type t${(i % 3) + 1}`} title={l.meaning}>{label(l.link)}</span>
              {l.to && l.cardinality === "many" && l.count > 0 && !r.as_of ? (
                // The count is a set: it opens in Explore, carried from this record, and is read again there.
                <Link className="meta" href={`/explore/${typeName}/${encodeURIComponent(id)}/${l.link}`} aria-label={t("Open the {name} in Explore", { name: count })}>
                  {count}
                </Link>
              ) : (
                <span className="meta">{count}</span>
              )}
              <span className="grow" />
              {l.shows === "today" ? <span className="meta" title={t("Current link state")}>{t("Current")}</span> : null}
              {l.to && l.cardinality === "many" && l.count > l.first.length && !r.as_of ? (
                <Link className="small" href={`/explore/${typeName}/${encodeURIComponent(id)}/${l.link}`}>{t("All")}</Link>
              ) : null}
            </div>
            {l.first.length > 0 ? (
              <div className="rows dossier-rows">
                {l.first.map((record) => (
                  // Each opens beside this dossier, as a record opens anywhere, and its own dossier is one click further.
                  <SheetLink key={record.object} className="row" object={record.object}>
                    <span className="grow">
                      <Value value={record.title} />
                    </span>
                    {record.from?.since ? <span className="meta" title={record.from.source ? label(record.from.source) : undefined}>{t("since {date}", { date: formatDate(record.from.since) })}</span> : null}
                    <span className="meta">{typeLabel(record.object.slice(0, record.object.indexOf("/")))}</span>
                  </SheetLink>
                ))}
              </div>
            ) : null}
          </div>
          );
        })}
      </div>
      {withheldLine(r.links?.withheld, t("link"), t("links"))}
    </section>
  );
}

/** Asks whoever may manage for access to what's withheld on a record, as work in their inbox. */
function AskAccess({ object }: { object: string }) {
  const [asked, setAsked] = useState(false);
  const [problem, setProblem] = useState<string>();
  if (asked) return <span className="soft"> · {t("Asked.")}</span>;
  return (
    <>
      {" · "}
      <button
        type="button"
        className="link-button"
        onClick={async () => {
          try {
            await tool("ask_access", { object });
            setAsked(true);
          } catch (error) {
            setProblem(describe(error));
          }
        }}
      >
        {t("Ask for access")}
      </button>
      {problem ? <span className="problem"> {problem}</span> : null}
    </>
  );
}
