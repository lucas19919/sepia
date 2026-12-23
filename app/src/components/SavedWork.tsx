// Saved work, one way for everything saved: keeping a list as its question, sharing it, and exporting its rows. A
// board is shared and its charts exported through the same `share` and `export` calls.
//
// Sharing sends the question, never the rows, so each person reads it again at their own clearance. An export runs
// as the person exporting, says whose view it is, and is on the record.

import { useState } from "react";
import { saved, type KeptList, type QueryArgs, type TypeInfo } from "../api";
import { describe, useLoad } from "../load";
import { label, levelName } from "../format";
import { t } from "../i18n";
import { columnLabel, type ListState, type Row } from "../listquery";
import { csvCell } from "../csv";
import { Button, Checkbox, Dialog, Segmented, TextInput } from "../ui";

/** The list state a kept list's question opens as: its conditions as chips when the app built them, or as written. */
export function stateOf(query: NonNullable<KeptList["query"]>): ListState {
  const ui = query.ui;
  const conditions = ui ? { rows: ui.rows, cel: ui.cel } : { cel: query.filter };
  return { columns: query.fields, ...conditions, via: query.via, flagged: query.flagged, text: query.text, ids: query.ids };
}

/** Keeps the list as it stands, under a name, as its question. */
export function KeepList({ query, onDone }: { query: QueryArgs & { ui?: { rows?: Row[]; cel?: string } }; onDone: (kept?: { id: number; title: string }) => void }) {
  const [title, setTitle] = useState("");
  const [pin, setPin] = useState(false);
  const [problem, setProblem] = useState<string>();
  const keep = async () => {
    try {
      const kept = await saved.keep(title.trim(), query, pin);
      onDone({ id: kept.id, title: title.trim() });
    } catch (error) {
      setProblem(describe(error));
    }
  };
  return (
    <form
      className="keep-list"
      onSubmit={(e) => {
        e.preventDefault();
        if (title.trim()) keep();
      }}
    >
      <input className="ui-input" value={title} onChange={(e) => setTitle(e.target.value)} placeholder={t("Name")} aria-label={t("List name")} autoFocus />
      <Checkbox checked={pin} onChange={setPin} label={t("Pin to Home")} />
      {problem ? <p className="problem">{problem}</p> : null}
      <div className="panel-actions">
        <span className="grow" />
        <Button onClick={() => onDone()}>{t("Cancel")}</Button>
        <Button type="submit" variant="primary" disabled={!title.trim()}>{t("Save")}</Button>
      </div>
    </form>
  );
}

/** Who a list is shared with, and sharing it with another person or team. */
export function ShareList({ list, title, open, onOpenChange }: { list: number; title: string; open: boolean; onOpenChange: (open: boolean) => void }) {
  const opened = useLoad<KeptList | undefined>(() => (open ? saved.open(list) : Promise.resolve(undefined)), [list, open]);
  const [kind, setKind] = useState<"person" | "team">("person");
  const [who, setWho] = useState("");
  const [pin, setPin] = useState(true);
  const [problem, setProblem] = useState<string>();
  const share = async () => {
    setProblem(undefined);
    try {
      await saved.share({ list, ...(kind === "team" ? { team: who.trim() } : { person: who.trim() }), pin });
      setWho("");
      opened.reload();
    } catch (error) {
      setProblem(describe(error));
    }
  };
  const named = kind === "team" ? t("Team ID") : t("Person ID");
  return (
    <Dialog
      open={open}
      onOpenChange={onOpenChange}
      title={t("Share “{name}”", { name: title })}
      footer={
        <>
          <Button onClick={() => onOpenChange(false)}>{t("Done")}</Button>
          <Button variant="primary" disabled={!who.trim()} onClick={share}>{t("Share")}</Button>
        </>
      }
    >
      <div className="btn-row">
        <Segmented aria-label={t("Share with")} value={kind} onChange={setKind} options={[{ value: "person", label: t("Person") }, { value: "team", label: t("Team") }]} />
        <TextInput className="grow" value={who} onChange={(e) => setWho(e.target.value)} placeholder={named} aria-label={named} />
      </div>
      <div className="mt-3"><Checkbox checked={pin} onChange={setPin} label={t("Pin to Home")} /></div>
      {problem ? <p className="problem mt-2" role="alert">{problem}</p> : null}
      {opened.data?.shares?.length ? (
        <div className="card rows mt-3" aria-label={t("Shared with")}>
          {opened.data.shares.map((s) => (
            <div key={s.id} className="row">
              <div className="grow">
                <div className="row-title">{s.person ?? s.team}</div>
                <div className="row-sub">{s.team ? t("Team") : t("Person")}</div>
              </div>
              <Button variant="ghost" onClick={() => saved.share({ list, remove: s.id }).then(opened.reload, opened.reload)}>{t("Stop sharing")}</Button>
            </div>
          ))}
        </div>
      ) : null}
    </Dialog>
  );
}

/** One value as a cell of the exported file. A value the exporter can't read says so, and never looks empty. */
function cellText(value: unknown): string {
  if (value === null || value === undefined) return "";
  if (typeof value !== "object") return String(value);
  if (Array.isArray(value)) return value.map(cellText).join("; ");
  const v = value as Record<string, unknown>;
  if (v.withheld === true) return "[withheld]";
  if ("untrusted_text" in v) return cellText(v.untrusted_text);
  if ("amount" in v && "currency" in v) return `${v.amount} ${v.currency}`;
  if ("first" in v) return `${cellText(v.first)}; …`;
  return JSON.stringify(value);
}

/** Exports a list's rows as the person exporting sees them, to a CSV file whose first line says whose view it is. */
export async function exportRows(type: TypeInfo, what: { list: number } | { query: Record<string, unknown> }, name: string) {
  const got = await saved.export(what);
  const view = got.view;
  const clearance = `${levelName(view.level)}${view.compartments.length ? ` (${view.compartments.join(", ")})` : ""}`;
  const cut = got.more ? `, and only the first ${got.records.length.toLocaleString("en-GB")} of ${got.total.toLocaleString("en-GB")}` : "";
  const whose = `${got.title ?? name}: exported by ${view.by}, at clearance ${clearance}, on ${view.at}. It holds only what ${view.by} may read${cut}.`;
  const head = [label(type.title), ...got.columns.map((c) => columnLabel(c))];
  const lines = [csvCell(whose), "", head.map(csvCell).join(","), ...got.records.map((r) => [cellText(r.title), ...got.columns.map((c) => cellText(r.fields[c]))].map(csvCell).join(","))];
  const blob = new Blob([`${lines.join("\r\n")}\r\n`], { type: "text/csv;charset=utf-8" });
  const link = document.createElement("a");
  link.href = URL.createObjectURL(blob);
  link.download = `${(got.title ?? name).replace(/[^\p{L}\p{N} ._-]+/gu, "").trim() || "list"}.csv`;
  document.body.appendChild(link);
  link.click();
  link.remove();
  window.setTimeout(() => URL.revokeObjectURL(link.href), 1000);
}
