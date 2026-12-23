// Inline child grids: a record's parts, such as an invoice's lines or a project's tasks, as a grid on its dossier
// and in the dialog that makes it. Type in the empty row and Tab across; Enter saves the row by the pack's own action
// that adds one, and a saved row that's changed saves by its own edit when it's left. × takes a row off by the pack's
// remove action. Each is its own action, guard check and audit line, through `save_parts`. Totals follow as you type.
// What the reader may not read isn't a column, what they may not run isn't offered, and a frozen record's grid is only
// read. Nothing here knows what a part is: the grid's columns and actions come from `parts`.

import { useEffect, useRef, useState, type FocusEvent, type KeyboardEvent } from "react";
import { IconLock, IconX } from "@tabler/icons-react";
import { tool } from "../api";
import { describe, useLoad } from "../load";
import { formatAmount, formatDate, formatNumber, label, lower } from "../format";
import { t } from "../i18n";
import { Button, TextInput } from "../ui";
import { Value } from "./Value";

export type GridColumn = { path: string; kind?: string; meaning?: string; unit?: string; values?: string[] | Record<string, string>; required?: boolean; add: boolean; edit: boolean };
type GridAction = { action: string; params: Record<string, { type: string; required?: boolean }> };
export type Grid = {
  link: string;
  label?: string | null;
  type: string;
  columns: GridColumn[];
  add: GridAction | null;
  edit: GridAction | null;
  remove: { action: string } | null;
  total: { of: string[] } | { withheld: true } | null;
  frozen: false | { at: string; number?: string | null };
  rows: { object: string; values: Record<string, unknown> }[];
  more?: boolean;
};
export type Parts = { object?: string; type: string; grids: Grid[] };

/** One row as the grid holds it: each cell as the text typed, what it was when last saved, and where its save is. */
export type GridRow = { key: string; object?: string; cells: Record<string, string>; saved: Record<string, string>; read: Record<string, unknown>; saving?: boolean; error?: string };

type Saved = { done: { at: number; do: string; row?: string | null; state?: string }[]; refused: { at: number; message: string; fix?: string } | null };

const isMoney = (v: unknown): v is { amount: unknown; currency: string } => typeof v === "object" && v !== null && "amount" in v && "currency" in v;
const isWithheld = (v: unknown) => typeof v === "object" && v !== null && "withheld" in v;

/** A value from Sepia as a cell holds it. */
function asCell(value: unknown): string {
  if (value === null || value === undefined || isWithheld(value)) return "";
  if (isMoney(value)) return String(value.amount);
  return String(value);
}

/** A number as it was typed, in either locale's way: "1,800.00", "1.800,00" and "95,5" all read. */
export function typedNumber(raw: string): number | undefined {
  let s = raw.trim().replace(/\s/g, "");
  if (s === "") return undefined;
  if (s.includes(",") && s.includes(".")) s = s.lastIndexOf(",") > s.lastIndexOf(".") ? s.replace(/\./g, "").replace(",", ".") : s.replace(/,/g, "");
  else if (s.includes(",")) s = s.replace(",", ".");
  const n = Number(s);
  return Number.isFinite(n) ? n : undefined;
}

/** A cell's text as the action takes it, or undefined for nothing given. */
function given(kind: string | undefined, raw: string, currency: string): unknown {
  if (raw.trim() === "") return undefined;
  switch (kind) {
    case "integer":
      return typedNumber(raw) === undefined ? raw : Math.round(typedNumber(raw)!);
    case "decimal":
      return typedNumber(raw) ?? raw;
    case "money":
      return { amount: typedNumber(raw) ?? raw, currency };
    case "boolean":
      return raw === "true";
    default:
      return raw;
  }
}

/** Each row's total: the grid's total columns multiplied. Undefined while one is empty. */
export function rowTotal(row: GridRow, of: string[]): number | undefined {
  let product = 1;
  for (const c of of) {
    const n = typedNumber(row.cells[c] ?? "");
    if (n === undefined) return undefined;
    product *= n;
  }
  return product;
}

export function rowsOf(grid: Grid): GridRow[] {
  return grid.rows.map((r) => {
    const cells = Object.fromEntries(grid.columns.map((c) => [c.path, asCell(r.values[c.path])]));
    return { key: r.object, object: r.object, cells, saved: { ...cells }, read: r.values };
  });
}

const dirty = (row: GridRow) => !row.object || Object.keys(row.cells).some((k) => row.cells[k] !== row.saved[k]);
const blank = (grid: Grid): GridRow => ({ key: crypto.randomUUID(), cells: Object.fromEntries(grid.columns.map((c) => [c.path, ""])), saved: {}, read: {} });

function enumValues(c: GridColumn): string[] {
  return Array.isArray(c.values) ? c.values : c.values ? Object.keys(c.values) : [];
}

/** The currency a grid's money is in: its rows', or what's typed beside it. */
function currencyOf(grid: Grid): string {
  for (const r of grid.rows) for (const v of Object.values(r.values)) if (isMoney(v)) return v.currency;
  return "";
}

/** The values of a row an action takes: each cell it changes, as typed, that it takes. */
export function changeOf(grid: Grid, row: GridRow, action: GridAction, currency: string, all: boolean): Record<string, unknown> {
  const out: Record<string, unknown> = {};
  for (const c of grid.columns) {
    if (!(c.path in action.params)) continue;
    if (!all && row.cells[c.path] === row.saved[c.path]) continue;
    const v = given(c.kind, row.cells[c.path] ?? "", currency);
    if (v !== undefined) out[c.path] = v;
  }
  return out;
}

/** What a saved row's run came to, as the person reads it, when it didn't go ahead at once. */
function waitingText(state?: string): string | undefined {
  return state === "waiting" ? t("Waiting for approval.") : undefined;
}

/** A grid's rows, saved or not, as a table: editable where the reader may change them, read-only otherwise. */
/** A column's width class: numbers, choices and dates take what they need, and text shares the rest. */
function widthOf(c: GridColumn): string | undefined {
  if (c.kind === "money") return "num pg-w-money";
  if (c.kind === "integer" || c.kind === "decimal") return "num pg-w-num";
  if (c.kind === "date" || c.kind === "datetime" || enumValues(c).length > 0) return "pg-w-pick";
  return undefined;
}

export function PartTable({ grid, rows, setRows, mode, currency, onSave, onRemove }: {
  grid: Grid;
  rows: GridRow[];
  setRows: (change: (rows: GridRow[]) => GridRow[]) => void;
  /** On a record, each row saves as it's left; in a dialog, the rows are saved with the record. */
  mode: "record" | "draft";
  currency: string;
  onSave?: (row: GridRow) => Promise<boolean>;
  onRemove?: (row: GridRow) => void;
}) {
  const table = useRef<HTMLTableElement>(null);
  // The empty row keeps one key while it's typed into, so its field isn't drawn again under the cursor, and the row it
  // becomes takes that key.
  const [blankKey, setBlankKey] = useState(() => crypto.randomUUID());
  const canAdd = Boolean(grid.add) && !grid.frozen;
  const canEdit = Boolean(grid.edit) && !grid.frozen;
  const canRemove = !grid.frozen && (mode === "draft" ? canAdd : Boolean(grid.remove));
  // In a dialog, a row already saved on the record it made is only read.
  const editable = (row: GridRow, c: GridColumn) => (row.object ? mode === "record" && canEdit && c.edit : canAdd && c.add);
  const shown = canAdd ? [...rows, { ...blank(grid), key: blankKey }] : rows;
  const totals = grid.total && "of" in grid.total ? grid.total.of : null;
  const moneyTotal = totals?.some((c) => grid.columns.find((x) => x.path === c)?.kind === "money");
  const amount = (n: number) => (moneyTotal ? formatAmount(n, currency || "") : formatNumber(n));
  const sum = totals ? rows.reduce((s, r) => s + (rowTotal(r, totals) ?? 0), 0) : 0;
  const pending = mode === "record" && rows.some((r) => dirty(r));
  const ends = canEdit || canAdd || canRemove;

  const focus = (row: number, path?: string) =>
    requestAnimationFrame(() => {
      const at = table.current?.querySelector<HTMLElement>(path ? `[data-row="${row}"][data-col="${path}"]` : `[data-row="${row}"][data-col]`);
      at?.focus();
    });

  const type = (i: number, path: string, value: string) => {
    if (i >= rows.length) {
      if (value === "") return;
      const key = blankKey;
      setBlankKey(crypto.randomUUID());
      setRows((all) => [...all, { ...blank(grid), key, cells: { ...blank(grid).cells, [path]: value } }]);
      return;
    }
    setRows((all) => all.map((r, n) => (n === i ? { ...r, cells: { ...r.cells, [path]: value }, error: undefined } : r)));
  };

  const key = async (e: KeyboardEvent<HTMLElement>, i: number) => {
    if (e.key === "Enter") {
      e.preventDefault();
      if (i >= rows.length) return;
      if (mode === "record" && dirty(rows[i]) && onSave) {
        if (await onSave(rows[i])) focus(i + 1);
        return;
      }
      focus(i + 1);
    } else if (e.key === "Escape" && mode === "record" && i < rows.length && dirty(rows[i])) {
      e.preventDefault();
      e.stopPropagation();
      setRows((all) => (all[i].object ? all.map((r, n) => (n === i ? { ...r, cells: { ...r.saved }, error: undefined } : r)) : all.filter((_, n) => n !== i)));
    }
  };

  // A changed row saves as soon as it's left, for another row or anything else.
  const left = (e: FocusEvent<HTMLElement>, i: number) => {
    if (mode !== "record" || !onSave || i >= rows.length) return;
    const to = e.relatedTarget as HTMLElement | null;
    if (to?.closest(`tr[data-index="${i}"]`)) return;
    const row = rows[i];
    if (dirty(row) && !row.saving && !row.error) void onSave(row);
  };

  const cell = (row: GridRow, i: number, c: GridColumn) => {
    const isNew = i >= rows.length;
    if (!editable(row, c)) {
      const read = row.read[c.path];
      return <span className="pg-read">{isWithheld(read) ? <Value value={read} /> : read !== undefined && read !== null && read !== "" ? shownValue(c, read) : row.cells[c.path] ? shownText(c, row.cells[c.path]) : ""}</span>;
    }
    const common = {
      "data-row": i,
      "data-col": c.path,
      "aria-label": label(c.path, c.unit),
      onKeyDown: (e: KeyboardEvent<HTMLElement>) => void key(e, i),
      onBlur: (e: FocusEvent<HTMLElement>) => left(e, i),
    };
    const values = enumValues(c);
    if (values.length > 0) {
      return (
        <select {...common} value={row.cells[c.path] ?? ""} onChange={(e) => type(i, c.path, e.target.value)}>
          <option value="">{c.required ? "" : "—"}</option>
          {values.map((v) => <option key={v} value={v}>{label(v)}</option>)}
        </select>
      );
    }
    const numeric = ["integer", "decimal", "money"].includes(c.kind ?? "");
    return (
      <input
        {...common}
        type={c.kind === "date" ? "date" : "text"}
        inputMode={numeric ? "decimal" : undefined}
        value={row.cells[c.path] ?? ""}
        placeholder={isNew && c === grid.columns.find((x) => x.add) ? t("Add a row") : undefined}
        onChange={(e) => type(i, c.path, e.target.value)}
      />
    );
  };

  return (
    <>
      <table className="pg" ref={table} data-grid={grid.link}>
        <thead>
          <tr>
            <th className="pg-gut" aria-hidden="true" />
            {grid.columns.map((c) => (
              <th key={c.path} className={widthOf(c)} title={c.meaning}>{label(c.path, c.unit)}</th>
            ))}
            {totals ? <th className="num pg-w-sum">{t("Subtotal")}</th> : null}
            {ends ? <th className="pg-end" aria-hidden="true" /> : null}
          </tr>
        </thead>
        <tbody>
          {shown.map((row, i) => {
            const isNew = i >= rows.length;
            const total = totals ? rowTotal(row, totals) : undefined;
            const mark = row.saving ? <span className="pg-saving">…</span> : row.error ? "!" : mode === "record" && !isNew && dirty(row) ? <span className="pg-dot" title={t("Not saved")} /> : isNew ? "" : i + 1;
            return [
              <tr key={row.key} data-index={i} data-row-of={row.object ?? ""} className={[isNew ? "pg-new" : "", row.error ? "pg-err" : ""].join(" ").trim() || undefined}>
                <td className="pg-gut">{mark}</td>
                {grid.columns.map((c) => (
                  <td key={c.path} className={["integer", "decimal", "money"].includes(c.kind ?? "") ? "num" : undefined}>{cell(row, i, c)}</td>
                ))}
                {totals ? <td className="num"><span className="pg-read">{total === undefined || (isNew && !Object.values(row.cells).some(Boolean)) ? "" : amount(total)}</span></td> : null}
                {ends ? (
                  <td className="pg-end">
                    {!isNew && canRemove && (mode === "record" || !row.object) ? (
                      <Button variant="ghost" className="pg-x" icon={<IconX size={16} aria-hidden="true" />} label={t("Remove row")} onClick={() => onRemove?.(row)} data-remove={row.object ?? row.key} />
                    ) : null}
                  </td>
                ) : null}
              </tr>,
              row.error ? (
                <tr key={`${row.key}-error`} className="pg-err-row">
                  <td colSpan={grid.columns.length + (totals ? 1 : 0) + (ends ? 2 : 1)}>
                    <div className="pg-err-line" role="alert">{row.error}</div>
                  </td>
                </tr>
              ) : null,
            ];
          })}
        </tbody>
      </table>
      {grid.total ? (
        <dl className="pg-totals" data-total>
          <dt className="pg-sum">{t("Total")}</dt>
          <dd className="pg-sum">{"withheld" in grid.total ? <span className="withheld">{t("Withheld")}</span> : amount(sum)}</dd>
          {pending ? <><dt /><dd className="meta">{t("Includes rows not saved yet")}</dd></> : null}
        </dl>
      ) : null}
      {grid.more ? <p className="quiet t-s">{t("Showing the first 500 rows.")}</p> : null}
    </>
  );
}

function shownValue(c: GridColumn, v: unknown) {
  if (c.kind === "enum" && typeof v === "string") return label(v);
  if (c.kind === "date" && typeof v === "string") return formatDate(v);
  return <Value value={v} />;
}

function shownText(c: GridColumn, v: string) {
  if (c.kind === "enum") return label(v);
  return v;
}

/** The currency typed beside a grid whose money it doesn't know yet. */
function CurrencyInput({ value, onChange }: { value: string; onChange: (v: string) => void }) {
  return <TextInput className="money-currency pg-currency" value={value} onChange={(e) => onChange(e.target.value.toUpperCase().slice(0, 3))} placeholder="EUR" maxLength={3} aria-label={t("Currency")} />;
}

/** One grid on a record: each row saved as it's left, through the pack's own actions. */
function RecordGrid({ object, grid, onChanged }: { object: string; grid: Grid; onChanged: () => void }) {
  const [rows, setRows] = useState<GridRow[]>(() => rowsOf(grid));
  const [currency, setCurrency] = useState(() => currencyOf(grid) || "EUR");
  const [said, setSaid] = useState<string>();
  // The rows as they are now, and those being saved, so a row left as Enter saves it is saved once.
  const latest = useRef(rows);
  latest.current = rows;
  const inFlight = useRef(new Set<string>());
  // A fresh read replaces the rows, unless one is being typed into or saved.
  useEffect(() => {
    setRows((now) => (now.some((r) => dirty(r) || r.saving) ? now : rowsOf(grid)));
  }, [grid]);

  const save = async (changes: Record<string, unknown>[]): Promise<Saved> =>
    (await tool("save_parts", { object, link: grid.link, changes, reason: t("Saved in its grid."), key: crypto.randomUUID() })) as Saved;

  const onSave = async (given: GridRow): Promise<boolean> => {
    const row = latest.current.find((r) => r.key === given.key) ?? given;
    if (inFlight.current.has(row.key)) return false;
    if (!dirty(row)) return true;
    const action = row.object ? grid.edit : grid.add;
    if (!action) return false;
    const values = changeOf(grid, row, action, currency, !row.object);
    if (row.object && Object.keys(values).length === 0) {
      setRows((all) => all.map((r) => (r.key === row.key ? { ...r, cells: { ...r.saved } } : r)));
      return true;
    }
    setRows((all) => all.map((r) => (r.key === row.key ? { ...r, saving: true, error: undefined } : r)));
    inFlight.current.add(row.key);
    try {
      const result = await save([{ do: row.object ? "edit" : "add", row: row.object, values }]);
      if (result.refused) {
        const why = [result.refused.message, result.refused.fix && !result.refused.fix.includes("`") ? result.refused.fix : ""].filter(Boolean).join(" ");
        setRows((all) => all.map((r) => (r.key === row.key ? { ...r, saving: false, error: why } : r)));
        return false;
      }
      const done = result.done[0];
      setRows((all) => all.map((r) => (r.key === row.key ? { ...r, saving: false, object: done?.row ?? r.object, saved: { ...row.cells }, read: {} } : r)));
      setSaid(waitingText(done?.state) ?? (row.object ? t("Saved.") : t("Added.")));
      onChanged();
      return true;
    } catch (error) {
      setRows((all) => all.map((r) => (r.key === row.key ? { ...r, saving: false, error: describe(error) } : r)));
      return false;
    } finally {
      inFlight.current.delete(row.key);
    }
  };

  const onRemove = async (row: GridRow) => {
    if (!row.object) {
      setRows((all) => all.filter((r) => r.key !== row.key));
      return;
    }
    setRows((all) => all.map((r) => (r.key === row.key ? { ...r, saving: true, error: undefined } : r)));
    try {
      const result = await save([{ do: "remove", row: row.object }]);
      if (result.refused) {
        setRows((all) => all.map((r) => (r.key === row.key ? { ...r, saving: false, error: result.refused!.message } : r)));
        return;
      }
      setRows((all) => all.filter((r) => r.key !== row.key));
      setSaid(waitingText(result.done[0]?.state) ?? t("Removed. It stays on the history."));
      onChanged();
    } catch (error) {
      setRows((all) => all.map((r) => (r.key === row.key ? { ...r, saving: false, error: describe(error) } : r)));
    }
  };

  const editable = !grid.frozen && Boolean(grid.add || grid.edit);
  const moneyIn = grid.columns.some((c) => c.kind === "money" && (c.add || c.edit));
  return (
    <section className="card pg-card section" aria-label={grid.label ?? label(grid.link)} data-part-grid={grid.link} data-frozen={grid.frozen ? "" : undefined}>
      <div className="pg-head">
        <h2 className="h3">{grid.label ?? label(grid.link)}</h2>
        {said ? <span className="quiet t-s" role="status">{said}</span> : null}
        <span className="grow" />
        {editable ? <span className="meta">{t("Tab next · Enter save row · Esc undo row")}</span> : null}
        {editable && moneyIn && !currencyOf(grid) ? <CurrencyInput value={currency} onChange={setCurrency} /> : null}
      </div>
      {grid.frozen ? (
        <div className="pg-lock" data-locked>
          <IconLock size={16} aria-hidden="true" />
          {grid.frozen.number
            ? t("Finalized as {number} on {date}. Its {rows} are frozen.", { number: grid.frozen.number, date: formatDate(grid.frozen.at), rows: lower(grid.label ?? label(grid.link)) })
            : t("Finalized on {date}. Its {rows} are frozen.", { date: formatDate(grid.frozen.at), rows: lower(grid.label ?? label(grid.link)) })}
        </div>
      ) : null}
      {rows.length === 0 && !grid.add ? <p className="quiet small mb-0">{t("None yet.")}</p> : <PartTable grid={grid} rows={rows} setRows={setRows} mode="record" currency={currency} onSave={onSave} onRemove={(r) => void onRemove(r)} />}
    </section>
  );
}

/** A record's grids, on its dossier. `round` reads them again, such as after it's finalized. */
export function PartGrids({ object, round, onChanged }: { object: string; round: number; onChanged: () => void }) {
  const parts = useLoad<Parts>(() => tool("parts", { object }) as Promise<Parts>, [object, round], undefined, { fresh: true });
  if (!parts.data?.grids.length) return null;
  return (
    <>
      {parts.data.grids.map((g) => (
        <RecordGrid
          key={`${object}:${g.link}`}
          object={object}
          grid={g}
          onChanged={() => {
            parts.reload();
            onChanged();
          }}
        />
      ))}
    </>
  );
}

/** The grids of a record about to be made, as its dialog holds them: rows typed before it exists, saved after it. */
export type Drafts = { grids: Grid[]; rows: Record<string, GridRow[]>; currency: string };

export function useDraftGrids(type: string | undefined): [Drafts, (change: (d: Drafts) => Drafts) => void] {
  const parts = useLoad<Parts | null>(() => (type ? (tool("parts", { type }) as Promise<Parts>).catch(() => null) : Promise.resolve(null)), [type], undefined, { fresh: true });
  const [drafts, setDrafts] = useState<Drafts>({ grids: [], rows: {}, currency: "EUR" });
  useEffect(() => {
    const grids = (parts.data?.grids ?? []).filter((g) => g.add);
    setDrafts((d) => ({ ...d, grids, rows: Object.fromEntries(grids.map((g) => [g.link, d.rows[g.link] ?? []])) }));
  }, [parts.data]);
  return [drafts, setDrafts];
}

/** The rows typed into a dialog's grids, as each grid's changes, to save once the record is made. */
export function draftChanges(drafts: Drafts): { grid: Grid; rows: GridRow[] }[] {
  return drafts.grids.map((grid) => ({ grid, rows: (drafts.rows[grid.link] ?? []).filter((r) => !r.object && Object.values(r.cells).some(Boolean)) })).filter((g) => g.rows.length > 0);
}

/** Saves a dialog's rows on the record it made, grid by grid and row by row, stopping at the first that's refused.
 *  Each row saved is marked with its record, so pressing Create again adds only the rest. */
export async function saveDrafts(object: string, drafts: Drafts, setDrafts: (change: (d: Drafts) => Drafts) => void, progress: (text: string) => void): Promise<boolean> {
  for (const { grid, rows } of draftChanges(drafts)) {
    const all = drafts.rows[grid.link] ?? [];
    const before = all.filter((r) => r.object).length;
    progress(t("Saving {n} rows…", { n: rows.length }));
    const changes = rows.map((r) => ({ do: "add", values: changeOf(grid, r, grid.add!, drafts.currency, true) }));
    let result: Saved;
    try {
      result = (await tool("save_parts", { object, link: grid.link, changes, reason: t("Saved in its grid."), key: crypto.randomUUID() })) as Saved;
    } catch (error) {
      progress(describe(error));
      return false;
    }
    const made = new Map(result.done.map((d) => [rows[d.at].key, d.row ?? undefined]));
    const refusedKey = result.refused ? rows[result.refused.at]?.key : undefined;
    setDrafts((d) => ({
      ...d,
      rows: { ...d.rows, [grid.link]: (d.rows[grid.link] ?? []).map((r) => (made.has(r.key) ? { ...r, object: made.get(r.key), saved: { ...r.cells }, error: undefined } : r.key === refusedKey ? { ...r, error: result.refused!.message } : r)) },
    }));
    if (result.refused) {
      const saved = before + result.done.length;
      progress(t("Made with {saved} of {n} rows. Fix row {row}, then add the rest.", { saved, n: all.filter((r) => Object.values(r.cells).some(Boolean)).length, row: saved + 1 }));
      return false;
    }
  }
  return true;
}

/** A dialog's grids: rows typed in before the record is made, removed with × and saved with it. */
export function DraftGrids({ drafts, setDrafts }: { drafts: Drafts; setDrafts: (change: (d: Drafts) => Drafts) => void }) {
  if (drafts.grids.length === 0) return null;
  return (
    <>
      {drafts.grids.map((grid) => {
        const rows = drafts.rows[grid.link] ?? [];
        const setRows = (change: (rows: GridRow[]) => GridRow[]) => setDrafts((d) => ({ ...d, rows: { ...d.rows, [grid.link]: change(d.rows[grid.link] ?? []) } }));
        return (
          <div className="pg-draft" key={grid.link} data-part-grid={grid.link}>
            <div className="pg-head">
              <h3 className="h3">{grid.label ?? label(grid.link)}</h3>
              <span className="grow" />
              <span className="meta">{t("Tab next · Enter new row")}</span>
              {grid.columns.some((c) => c.kind === "money" && c.add) ? <CurrencyInput value={drafts.currency} onChange={(currency) => setDrafts((d) => ({ ...d, currency }))} /> : null}
            </div>
            <PartTable grid={grid} rows={rows} setRows={setRows} mode="draft" currency={drafts.currency} onRemove={(row) => (row.object ? undefined : setRows((all) => all.filter((r) => r.key !== row.key)))} />
          </div>
        );
      })}
    </>
  );
}
