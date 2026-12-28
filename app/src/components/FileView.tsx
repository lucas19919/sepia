// Making a record from what a file says: each value beside where it stands on the page, to change or accept. Nothing is
// made until then, and the page's text is only ever shown as text.

import { useEffect, useRef, useState, type ReactNode } from "react";
import { tool } from "../api";
import { label, levelName, lower, momentOf, typeLabel, idOf } from "../format";
import { t } from "../i18n";
import { useLoad, useTry } from "../load";
import { Combobox, useToast } from "../ui";
import { plainText } from "../values";
import { ParamInput, givenValue } from "./Actions";
import { Decision, Unread } from "./Decision";
import type { DroppedFile, FileField } from "./PdfDrop";
import { isoDay } from "./QuickEdit";
import { Value } from "./Value";

/** What a person changed in a field: the text its input holds, a currency beside an amount, and a record's name. */
type Edit = { text: string; currency: string; title?: string };

const amountOf = (v: unknown): { amount: unknown; currency: string } | undefined => (v && typeof v === "object" && "amount" in v ? (v as { amount: unknown; currency: string }) : undefined);

/** A moment as an input of type datetime-local holds it, in the reader's own zone. */
const localTime = (at: Date): string => `${isoDay(at)}T${String(at.getHours()).padStart(2, "0")}:${String(at.getMinutes()).padStart(2, "0")}`;

/** A field's value as its input holds it. */
function asText(f: FileField): Edit {
  const money = amountOf(f.value);
  if (money) return { text: String(money.amount), currency: money.currency };
  if (f.value === null || f.value === undefined) return { text: "", currency: "" };
  return { text: f.type === "timestamp" ? localTime(momentOf(String(f.value))) : String(f.value), currency: "" };
}

/** Choosing the record a field is for, by its name, among all those the person may read. */
function RecordPick({ of, value, title, onChange }: { of: string; value: string; title?: unknown; onChange: (object: string, title: string) => void }) {
  const [typed, setTyped] = useState("");
  const [text, setText] = useState("");
  useEffect(() => {
    const soon = window.setTimeout(() => setText(typed.trim()), 250);
    return () => window.clearTimeout(soon);
  }, [typed]);
  const listed = useLoad<{ records: { object: string; title: unknown }[] }>(() => tool("query", { type: of, limit: 50, ...(text ? { text } : {}) }), [of, text]);
  // Two of the same name are told apart by their ids.
  const found = (listed.data?.records ?? []).map((r) => ({ value: r.object, label: plainText(r.title) || r.object }));
  const options: { value: string; label: string; hint?: string }[] = found.map((o) => (found.some((x) => x !== o && x.label === o.label) ? { ...o, hint: idOf(o.value) } : o));
  if (value && !options.some((o) => o.value === value)) options.unshift({ value, label: plainText(title) || value });
  return <Combobox value={value} onChange={(object) => onChange(object, options.find((o) => o.value === object)?.label ?? object)} onSearch={setTyped} options={options} placeholder={t("Choose one")} aria-label={typeLabel(of)} />;
}

/** How a field was read, in a line under it once it's picked. */
function whyOf(f: FileField, edited: boolean, file: DroppedFile): string {
  if (edited) return t("Changed by you.");
  const sure = f.sure === null || f.sure === undefined ? "" : ` ${t("{n}% sure.", { n: Math.round(f.sure * 100) })}`;
  if (f.value === null || f.value === undefined) {
    if (f.matched && f.words) return t("“{words}” isn't the name of just one {type}. Choose it here.", { type: lower(typeLabel(f.of ?? "")), words: f.words });
    return file.why ? t("The page doesn't label it.") : t("Not on the file");
  }
  if (f.matched) return `${t("Matched to a {type} you have.", { type: lower(typeLabel(f.of ?? "")) })}${sure}`;
  if (f.by === "model" || f.check) return `${t("Worked out from “{words}”.", { words: f.words ?? "" })}${sure}`;
  return t("Read word for word.");
}

/** A page's text with the passages read from it marked. */
function Sheet({ page, text, fields, on, onPick }: { page: number; text: string; fields: FileField[]; on?: string; onPick: (name: string) => void }) {
  const chars = Array.from(text);
  const marks = fields
    .filter((f) => f.page === page && f.start !== null && f.start !== undefined && f.end !== null && f.end !== undefined)
    .sort((a, b) => a.start! - b.start! || b.end! - a.end!);
  const parts: ReactNode[] = [];
  let from = 0;
  for (const f of marks) {
    // Two fields read from the same words share the first one's mark.
    if (f.start! < from) continue;
    parts.push(chars.slice(from, f.start!).join(""));
    parts.push(<mark key={f.name} className={on === f.name ? "pdf-q on" : "pdf-q"} data-q={f.name} onClick={() => onPick(f.name)}>{chars.slice(f.start!, f.end!).join("")}</mark>);
    from = f.end!;
  }
  parts.push(chars.slice(from).join(""));
  return <article className="pdf-sheet" aria-label={t("Page {n}", { n: page })} data-said>{parts}</article>;
}

export function FileView({ id, eyebrow, onDecided, onSignedOut }: { id: number; eyebrow: ReactNode; onDecided: () => void; onSignedOut: () => void }) {
  const read = useLoad<DroppedFile>(() => tool("dropped_files", { id }), [id], onSignedOut);
  const [on, setOn] = useState<string>();
  const [edits, setEdits] = useState<Record<string, Edit>>({});
  const setEdit = (name: string, edit: Edit) => setEdits((all) => ({ ...all, [name]: edit }));
  const { busy, problem, attempt } = useTry();
  const pages = useRef<HTMLDivElement>(null);
  const toast = useToast();
  const f = read.data;
  if (!f) return <Unread problem={read.problem} />;
  const fields = f.fields ?? [];
  const type = lower(typeLabel(f.type ?? ""));
  const missing = fields.filter((x) => x.required && !(edits[x.name] ?? asText(x)).text.trim());
  const pick = (name: string) => {
    const now = on === name ? undefined : name;
    setOn(now);
    if (now) pages.current?.querySelector(`[data-q="${CSS.escape(now)}"]`)?.scrollIntoView({ behavior: "smooth", block: "nearest" });
  };
  const make = () =>
    void attempt(async () => {
      const params = Object.fromEntries(Object.entries(edits).map(([name, e]) => [name, givenValue({ type: fields.find((x) => x.name === name)!.type }, e.text, e.currency) ?? null]));
      const ran = (await tool("make_from_file", { id, params })) as { state: string };
      toast({ text: ran.state === "waiting" ? t("Waiting for approval.") : t("{type} made", { type: typeLabel(f.type ?? "") }) });
      onDecided();
    });
  const remove = () =>
    void attempt(async () => {
      await tool("remove_file", { id });
      onDecided();
    });
  return (
    <Decision
      data-file-decision={f.name}
      title={<span data-said>{f.name}</span>}
      from={eyebrow}
      yes={f.type ? { label: t("Make {type}", { type }), disabled: missing.length > 0, run: make } : undefined}
      no={f.mine ? { label: t("Remove"), final: true, run: remove } : undefined}
      note={f.level ? t("Read as {type}. {level}, like the file.", { type, level: levelName(f.level) }) : undefined}
      busy={busy}
      problem={problem}
    >
      <div className="file-two">
        <div className="pdf-fields">
          {fields.map((x) => {
            const edit = edits[x.name];
            const shown = edit ?? asText(x);
            const empty = !shown.text.trim();
            const picked = on === x.name;
            const look = !edit && Boolean(x.check) && (!empty || Boolean(x.matched));
            return (
              <div key={x.name} className={picked ? "pdf-field on" : "pdf-field"} data-field={x.name} data-check={look ? "" : undefined}>
                <button type="button" className="pdf-pick" aria-expanded={picked} onClick={() => pick(x.name)}>
                  <span className="meta">{label(x.name)}</span>
                  {look ? <span className="import-look">{t("Check this")}</span> : empty && x.required ? <span className="import-look">{t("Needed")}</span> : null}
                  {picked ? null : (
                    <span className={empty ? "pdf-value quiet" : "pdf-value"}>
                      {empty ? (x.matched && x.words ? t("Not matched") : f.why ? t("Not read") : t("Not on the file")) : edit ? (x.type === "record" ? <Value value={edit.title ?? edit.text} /> : <Value value={givenValue({ type: x.type }, edit.text, edit.currency)} />) : <Value value={x.title ?? x.value} />}
                    </span>
                  )}
                </button>
                {picked ? (
                  <div className="pdf-edit">
                    {x.type === "record" && x.of ? (
                      <RecordPick of={x.of} value={shown.text} title={edit?.title ?? x.title} onChange={(text, title) => setEdit(x.name, { text, currency: "", title })} />
                    ) : (
                      <ParamInput param={{ name: x.name, type: x.type, meaning: "", required: x.required, values: x.values }} value={shown.text} currency={shown.currency} onChange={(text) => setEdit(x.name, { ...shown, text })} onCurrency={(currency) => setEdit(x.name, { ...shown, currency })} />
                    )}
                    <span className="meta">{whyOf(x, Boolean(edit), f)}</span>
                  </div>
                ) : null}
              </div>
            );
          })}
        </div>
        <div className="pdf-doc" ref={pages}>
          {(f.pages ?? []).map((p) => <Sheet key={p.page} page={p.page} text={p.text} fields={fields} on={on} onPick={pick} />)}
        </div>
      </div>
    </Decision>
  );
}
