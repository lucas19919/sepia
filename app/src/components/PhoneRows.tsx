// A table on a phone, where columns side by side would run off the screen: a row of two lines for each of its rows, its
// name over the next things worth knowing, and its number at the end. The first line of the card picks them all, and says
// what the numbers are, which is also what sorts them.

import { Fragment, type KeyboardEvent, type ReactNode } from "react";
import { IconArrowDown, IconArrowUp, IconCheck } from "@tabler/icons-react";
import { t } from "../i18n";
import { Checkbox, Menu } from "../ui";

/** A value of a row: what it's called, and what it is, or nothing when the row has none. `named` when the value alone
 * doesn't say what it is, as a date or a number doesn't. */
type PhoneValue = { key: string; label: string; number?: boolean; named?: boolean; shown: ReactNode };

type PhoneSort = { by?: string; descending?: boolean; options: { key: string; label: string }[]; onSort: (key: string) => void };

export function PhoneRows<T>({ label, rows, rowKey, rowName, group, renderHeading: headed, title, values, picks, held, open, onOpen, foot, sort, attr, busy }: {
  /** What the rows are, for a screen reader. */
  label?: string;
  rows: T[];
  rowKey: (row: T) => string;
  rowName: (row: T) => string;
  /** The heading a row stands under, for rows in parts that already come in order. */
  group?: (row: T) => string;
  /** What a heading's line holds in place of its name. */
  renderHeading?: (name: string, rows: T[]) => ReactNode;
  title: (row: T) => ReactNode;
  values: (row: T) => PhoneValue[];
  picks?: { picked: string[]; onPick: (keys: string[]) => void };
  held?: boolean;
  open?: string;
  onOpen?: (row: T) => void;
  /** A last heading, for rows that aren't shown until it's pressed. */
  foot?: ReactNode;
  sort?: PhoneSort;
  /** The attribute a row says its key in. */
  attr?: string;
  /** Others were asked for, and these stay until they're here. */
  busy?: boolean;
}) {
  const keys = rows.map(rowKey);
  const picked = picks?.picked ?? [];
  const sorted = sort?.options.find((o) => o.key === sort.by);
  // The number at the end is the one the rows are sorted by, or the last there is. It's the same one down the card.
  const shown = rows.map((row) => values(row).filter((v) => v.shown !== null && v.shown !== undefined));
  const numbers = (rows[0] === undefined ? [] : values(rows[0])).filter((v) => v.number && shown.some((all) => all.some((x) => x.key === v.key)));
  const last = numbers.find((v) => v.key === sort?.by) ?? numbers.at(-1);
  const heads = sorted?.label ?? last?.label;
  // Sorted by something else, the number at the end says what it is itself.
  const ends = sorted && last && last.key !== sorted.key ? last.label : undefined;
  return (
    <div className="card rows phone-rows" aria-label={label} aria-busy={busy || undefined}>
      {picks || sort?.options.length || heads ? (
        <div className="phone-rows-head">
          {picks ? (
            <Checkbox aria-label={t("Select all shown")} disabled={held} checked={keys.every((key) => picked.includes(key)) ? true : keys.some((key) => picked.includes(key)) ? "mixed" : false} onChange={(on) => picks.onPick(on ? [...new Set([...picked, ...keys])] : picked.filter((key) => !keys.includes(key)))} />
          ) : null}
          {sort?.options.length ? (
            <Menu
              align="end"
              label={t("Sort by")}
              trigger={
                <button type="button" className="phone-sort" aria-label={heads ? t("Sort by {name}", { name: heads }) : t("Sort by")}>
                  {heads ?? t("Sort by")}
                  {sorted ? sort.descending ? <IconArrowDown size={12} aria-hidden="true" /> : <IconArrowUp size={12} aria-hidden="true" /> : null}
                </button>
              }
              items={sort.options.map((o) => ({ label: o.label, icon: o.key === sort.by ? <IconCheck size={16} aria-hidden="true" /> : <span />, onSelect: () => sort.onSort(o.key) }))}
            />
          ) : heads ? (
            <span className="phone-sort">{heads}</span>
          ) : null}
          {ends ? <span className="phone-sort">{ends}</span> : null}
        </div>
      ) : null}
      {rows.map((row, at) => {
        const key = rowKey(row);
        const all = shown[at] ?? [];
        const end = all.find((v) => v.key === last?.key);
        const under = all.filter((v) => v !== end).sort((a, b) => Number(Boolean(a.number)) - Number(Boolean(b.number)));
        // One that carries its name fills the line, and two short ones share it.
        const line = under[0]?.named || under[0]?.number || under[1]?.named || under[1]?.number ? under.slice(0, 1) : under.slice(0, 2);
        const go = onOpen && (() => onOpen(row));
        const heading = group?.(row);
        const drawn = (
          <div className={`row phone-row${picked.includes(key) ? " on" : ""}${open === key ? " in-sheet" : ""}`} {...(attr ? { [attr]: key } : {})}>
            {picks ? <Checkbox aria-label={t("Select")} checked={picked.includes(key)} disabled={held} onChange={(on) => picks.onPick(on ? [...picked, key] : picked.filter((k) => k !== key))} /> : null}
            <div
              className="phone-row-open"
              {...(go ? {
                role: "button",
                tabIndex: 0,
                "aria-label": rowName(row),
                onClick: go,
                onKeyDown: (e: KeyboardEvent) => {
                  if (e.key !== "Enter" && e.key !== " ") return;
                  e.preventDefault();
                  go();
                },
              } : {})}
            >
              <span className="grow">
                <span className="row-title truncate block">{title(row)}</span>
                {line[0] ? (
                  <span className="row-sub truncate block">
                    {line.map((v, i) => (
                      <span key={v.key}>{i ? " · " : null}{v.number || v.named ? `${v.label} ` : null}{v.shown}</span>
                    ))}
                  </span>
                ) : null}
              </span>
              {end ? <span className="phone-row-end num">{end.shown}</span> : null}
            </div>
          </div>
        );
        return (
          <Fragment key={key}>
            {heading !== undefined && (at === 0 || group!(rows[at - 1]) !== heading) ? <div className="phone-rows-part">{headed ? headed(heading, rows.filter((other) => group!(other) === heading)) : heading}</div> : null}
            {drawn}
          </Fragment>
        );
      })}
      {foot ? <div className="phone-rows-part">{foot}</div> : null}
    </div>
  );
}
