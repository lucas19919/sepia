// A table of rows already read, drawn and used as a list in Explore is: a click on a head sorts by it, a click on a row
// opens it beside the table, and rows can be picked. Every table in Decisions that isn't of records is one.

import { Fragment, useMemo, useRef, useState, type KeyboardEvent, type MouseEvent, type ReactNode } from "react";
import { IconArrowDown, IconArrowUp } from "@tabler/icons-react";
import { useAcross } from "../across";
import { formatNumber } from "../format";
import { t } from "../i18n";
import { usePhone } from "../phone";
import { Checkbox, EmptyState } from "../ui";
import { PhoneRows } from "./PhoneRows";

export type Col<T> = {
  key: string;
  label: string;
  number?: boolean;
  cell: (row: T) => ReactNode;
  /** What the column sorts by, when it can be. */
  by?: (row: T) => string | number | undefined;
  /** The label is the model's word, not the app's. */
  said?: boolean;
};

/** What makes a whole row open something, but for the links and buttons in it. */
const opens = (go: () => void) => ({
  tabIndex: 0,
  onClick: (e: MouseEvent<HTMLTableRowElement>) => {
    if (e.target instanceof Node && !e.currentTarget.contains(e.target)) return;
    if (e.target instanceof Element && e.target.closest("a, button")) return;
    go();
  },
  onKeyDown: (e: KeyboardEvent<HTMLTableRowElement>) => {
    if ((e.key !== "Enter" && e.key !== " ") || e.target !== e.currentTarget) return;
    e.preventDefault();
    go();
  },
});

export function RowsTable<T>({ label, rows, cols, rowKey, rowName, group, renderHeading: headed, uncounted, open, onOpen, picks, held, empty, foot, fill, attr = "data-row" }: {
  /** What the table lists, for a screen reader. */
  label?: string;
  rows: T[];
  cols: Col<T>[];
  rowKey: (row: T) => string;
  /** A row's name, for a screen reader. */
  rowName: (row: T) => string;
  /** The heading a row stands under, for a table in parts. Sorting it sorts each part. */
  group?: (row: T) => string;
  /** What a heading's row holds in place of its name and how many stand under it. */
  renderHeading?: (name: string, rows: T[]) => ReactNode;
  /** A heading says only its name, where how many stand under it means nothing. */
  uncounted?: boolean;
  open?: string;
  /** What a row opens, when it opens anything. */
  onOpen?: (row: T) => void;
  picks?: { picked: string[]; onPick: (keys: string[]) => void };
  held?: boolean;
  empty: ReactNode;
  /** A last heading, for rows that aren't shown until it's pressed. */
  foot?: ReactNode;
  /** It takes the page's height and scrolls inside it, as a list in Explore does. */
  fill?: boolean;
  /** The attribute a row says its key in. */
  attr?: string;
}) {
  const [sort, setSort] = useState<{ key: string; down: boolean }>();
  const phone = usePhone();
  const box = useRef<HTMLDivElement>(null);
  const across = useAcross(box, `${phone} ${rows.length === 0}`);
  const sortBy = (c: Col<T>) => setSort((s) => (s?.key === c.key ? { key: c.key, down: !s.down } : { key: c.key, down: !!c.number }));
  const by = cols.find((c) => c.key === sort?.key)?.by;
  const shown = useMemo(() => {
    const headings = group ? [...new Set(rows.map(group))] : [];
    if (!sort || !by) return group ? [...rows].sort((a, b) => headings.indexOf(group(a)) - headings.indexOf(group(b))) : rows;
    const at = (row: T) => by(row);
    return [...rows].sort((a, b) => {
      const part = group ? headings.indexOf(group(a)) - headings.indexOf(group(b)) : 0;
      if (part) return part;
      const [x, y] = [at(a), at(b)];
      // Rows with nothing to sort by come last either way.
      if (x === undefined || y === undefined) return x === y ? 0 : x === undefined ? 1 : -1;
      const order = typeof x === "number" && typeof y === "number" ? x - y : String(x).localeCompare(String(y), undefined, { numeric: true });
      return sort.down ? -order : order;
    });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [rows, sort?.key, sort?.down]);
  if (rows.length === 0) return <EmptyState>{empty}</EmptyState>;
  const keys = shown.map(rowKey);
  const every = picks ? keys.every((key) => picks.picked.includes(key)) : false;
  const some = picks ? keys.some((key) => picks.picked.includes(key)) : false;
  if (phone) {
    return (
      <PhoneRows
        label={label}
        rows={shown}
        rowKey={rowKey}
        rowName={rowName}
        group={group}
        renderHeading={headed}
        title={(row) => cols[0].cell(row)}
        values={(row) => cols.slice(1).map((c) => ({ key: c.key, label: c.label, number: c.number, shown: c.cell(row) }))}
        picks={picks}
        held={held}
        open={open}
        onOpen={onOpen}
        foot={foot}
        attr={attr}
        sort={{ by: sort?.key, descending: sort?.down, options: cols.filter((c) => c.by).map((c) => ({ key: c.key, label: c.label })), onSort: (key) => sortBy(cols.find((c) => c.key === key)!) }}
      />
    );
  }
  return (
    <div ref={box} className={fill ? "list-grid" : "list-grid table-wrap"}>
      <table className="fits" style={fill && across ? { width: across } : undefined} aria-label={label}>
        <thead>
          <tr>
            {picks ? (
              <th className="pick">
                <Checkbox aria-label={t("Select all shown")} disabled={held} checked={every ? true : some ? "mixed" : false} onChange={(on) => picks.onPick(on ? [...new Set([...picks.picked, ...keys])] : picks.picked.filter((key) => !keys.includes(key)))} />
              </th>
            ) : null}
            {cols.map((c, i) => (
              <th
                key={c.key}
                data-said={c.said ? true : undefined}
                className={[i === 0 ? "title" : "", sort?.key === c.key ? "sorted" : "", c.number ? "n" : ""].filter(Boolean).join(" ") || undefined}
                aria-sort={sort?.key === c.key ? (sort.down ? "descending" : "ascending") : undefined}
              >
                {c.by ? (
                  <button type="button" onClick={() => sortBy(c)}>
                    <span>{c.label}</span>
                    {sort?.key === c.key ? (sort.down ? <IconArrowDown size={12} aria-hidden="true" /> : <IconArrowUp size={12} aria-hidden="true" />) : null}
                  </button>
                ) : <span>{c.label}</span>}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {shown.map((row, at) => {
            const key = rowKey(row);
            const picked = picks?.picked.includes(key);
            const heading = group?.(row);
            const heads = heading !== undefined && (at === 0 || group!(shown[at - 1]) !== heading);
            const line = (
              <tr
                className={[onOpen ? "clickable" : "", picked ? "picked" : "", open === key ? "in-sheet" : ""].filter(Boolean).join(" ") || undefined}
                role="row"
                aria-label={rowName(row)}
                aria-current={open === key ? "true" : undefined}
                {...{ [attr]: key }}
                {...(onOpen ? opens(() => onOpen(row)) : {})}
              >
                {picks ? (
                  <td className="pick" onClick={(e) => e.stopPropagation()}>
                    <Checkbox aria-label={t("Select")} checked={!!picked} disabled={held} onChange={(on) => picks.onPick(on ? [...picks.picked, key] : picks.picked.filter((x) => x !== key))} />
                  </td>
                ) : null}
                {cols.map((c, i) => (
                  <td key={c.key} className={[i === 0 ? "title" : "", c.number ? "n" : ""].filter(Boolean).join(" ") || undefined}>{c.cell(row)}</td>
                ))}
              </tr>
            );
            return (
              <Fragment key={key}>
                {heads ? <tr className="heading"><th colSpan={cols.length + (picks ? 1 : 0)} scope="rowgroup">{headed ? headed(heading, shown.filter((other) => group!(other) === heading)) : heading}{uncounted || headed ? null : <small>{formatNumber(shown.filter((other) => group!(other) === heading).length)}</small>}</th></tr> : null}
                {line}
              </Fragment>
            );
          })}
          {foot ? <tr className="heading"><th colSpan={cols.length + (picks ? 1 : 0)}>{foot}</th></tr> : null}
        </tbody>
      </table>
    </div>
  );
}
