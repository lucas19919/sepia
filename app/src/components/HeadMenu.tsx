// What a column's head opens: how to put the rows in order, grouping by it, taking it away, and the values it holds, each
// with how many records have it. Clicking values narrows the list and leaves the menu open, so several can be picked.

import { useDeferredValue, useState, type ReactNode } from "react";
import * as RadixMenu from "@radix-ui/react-dropdown-menu";
import { IconCheck, IconEyeOff, IconLayoutList, IconSortAscending, IconSortDescending } from "@tabler/icons-react";
import { tool, type Me, type TypeInfo } from "../api";
import { formatFigure, formatNumber, label } from "../format";
import { t } from "../i18n";
import { pickedRow, rangeWords, stateQuery, togglePick, type ListState, type Pick } from "../listquery";
import { useLoad } from "../load";
import { amountOf, isWithheld, plainText } from "../values";
import { Bone } from "./Loading";
import type { Spread } from "./Spreads";
import type { Column, Signal } from "./TableCells";

/** The set a table shows and how to change it. `fixed` says the page picks the columns, so none can be hidden. */
export type Narrow = { state: ListState; go: (next: ListState) => void; fixed?: boolean };
export type Sort = { by: string; descending: boolean };

/** The most values a menu lists. The rest are found by typing. */
const MOST = 50;
const FEW = 12;

/** The two ways a column goes in order, in words that fit what it holds, the likelier one first. */
function orders(col: Column): { words: string; descending: boolean }[] {
  if (col.kind === "date") return [{ words: t("Newest first"), descending: true }, { words: t("Oldest first"), descending: false }];
  if (col.kind === "number" || col.kind === "money") return [{ words: t("Largest first"), descending: true }, { words: t("Smallest first"), descending: false }];
  if (col.kind === "yes_no") return [{ words: t("Yes first"), descending: true }, { words: t("No first"), descending: false }];
  return [{ words: t("A to Z"), descending: false }, { words: t("Z to A"), descending: true }];
}

export function HeadMenu({ me, type, col, title, narrow, sort, onSort, onHide, signals, weigh, children }: {
  me: Me;
  type: TypeInfo;
  col: Column;
  /** The column that names the records, which is neither grouped by nor hidden. */
  title?: boolean;
  narrow: Narrow;
  sort?: Sort;
  onSort?: (sort: Sort) => void;
  onHide?: () => void;
  signals?: Signal[];
  /** The amount linked records are ranked by, which says more than how many there are. */
  weigh?: string;
  children: ReactNode;
}) {
  const { state, go } = narrow;
  const groups = !title && !["number", "money", "signals"].includes(col.kind) && !col.written;
  const holds = !title && !col.written && col.kind !== "money";
  const grouped = state.group === col.path;
  return (
    <RadixMenu.Root modal={false}>
      <RadixMenu.Trigger asChild>{children}</RadixMenu.Trigger>
      <RadixMenu.Portal>
        <RadixMenu.Content className="ui-popover ui-menu head-menu" align={col.end ? "end" : "start"} sideOffset={4} collisionPadding={8} aria-label={col.head}>
          {onSort && col.kind !== "signals" && !col.written
            ? orders(col).map((o) => (
              <Item key={o.words} icon={o.descending ? <IconSortDescending size={16} /> : <IconSortAscending size={16} />} on={sort?.by === col.path && sort.descending === o.descending} onSelect={() => onSort({ by: col.path, descending: o.descending })}>{o.words}</Item>
            ))
            : null}
          {groups ? <Item icon={<IconLayoutList size={16} />} on={grouped} onSelect={() => go({ ...state, group: grouped ? undefined : col.path })}>{t("Group")}</Item> : null}
          {onHide ? <Item icon={<IconEyeOff size={16} />} onSelect={onHide}>{t("Hide")}</Item> : null}
          {holds ? <Held me={me} type={type} col={col} narrow={narrow} signals={signals} weigh={col.kind === "link" ? weigh : undefined} /> : null}
        </RadixMenu.Content>
      </RadixMenu.Portal>
    </RadixMenu.Root>
  );
}

function Item({ icon, on, onSelect, children }: { icon: ReactNode; on?: boolean; onSelect: () => void; children: ReactNode }) {
  return (
    <RadixMenu.Item className="ui-option" onSelect={onSelect}>
      <span className="ui-option-icon">{icon}</span>
      <span className="ui-option-text">{children}</span>
      {on ? <span className="ui-option-check"><IconCheck size={16} aria-hidden="true" /></span> : null}
    </RadixMenu.Item>
  );
}

type Line = { key: string; words: ReactNode; size: number; says: string; on: boolean; pick?: () => void };

/** The values a column holds over the set, counted without what's picked of this column, so another can be added. */
function Held({ me, type, col, narrow, signals, weigh }: { me: Me; type: TypeInfo; col: Column; narrow: Narrow; signals?: Signal[]; weigh?: string }) {
  const { state, go } = narrow;
  const [typed, setTyped] = useState("");
  const find = useDeferredValue(typed.trim());
  const rows = state.rows ?? [];
  const rule = col.kind === "signals";
  const query = stateQuery(me, type, rule ? { ...state, flagged: undefined } : { ...state, rows: rows.filter((r) => r.path !== col.path) });
  const asked = rule ? { ...query, columns: [], signals: true } : { ...query, by: [col.path], top: MOST, find: find || undefined, weigh };
  const read = useLoad<{ spreads?: Spread[]; signals?: Signal[] }>(() => (rule && signals && !state.flagged ? Promise.resolve({ signals }) : tool(rule ? "totals" : "spread", asked)), [JSON.stringify(asked)]);
  const spread = read.data?.spreads?.[0];
  const [searched, setSearched] = useState(false);
  const many = searched || (spread?.values?.length ?? 0) > FEW || !!spread?.more;

  if (read.problem || spread?.withheld || spread?.cant_spread) return null;
  const toggle = (pick: Pick) => () => go({ ...state, rows: togglePick(me, type, rows, col.path, pick) });
  const isOn = (pick: Pick) => !!pickedRow(me, type, rows, col.path, pick);
  const lines: Line[] = [
    ...(read.data?.signals ?? []).map((s) => ({ key: s.rule, words: label(s.rule), size: s.count ?? 0, says: formatNumber(s.count ?? 0), on: state.flagged === s.rule, pick: () => go({ ...state, flagged: state.flagged === s.rule ? undefined : s.rule }) })),
    ...(spread?.values ?? []).map((v, i) => {
      const hidden = isWithheld(v.value);
      const pick = v.value === null ? { empty: true } : { value: v.value };
      const amount = amountOf(v.sum);
      const currency = v.sum && typeof v.sum === "object" && "currency" in v.sum ? String(v.sum.currency) : undefined;
      const words = hidden ? t("Withheld") : v.value === null ? t("Empty") : typeof v.value === "boolean" ? (v.value ? t("Yes") : t("No")) : col.kind === "enum" ? label(plainText(v.value)) : plainText(v.title ?? v.value);
      return { key: `${i} ${words}`, words, size: amount ?? v.count, says: amount === undefined ? formatNumber(v.count) : formatFigure(amount, currency), on: !hidden && isOn(pick), pick: hidden ? undefined : toggle(pick) };
    }),
    ...(col.kind === "date" ? [...(spread?.ranges ?? [])].reverse() : (spread?.ranges ?? [])).filter((r) => r.count > 0).map((range) => ({
      key: String(range.from),
      words: rangeWords(spread?.date ? "date" : spread?.whole ? "integer" : "decimal", String(range.from), String(range.to)),
      size: range.count,
      says: formatNumber(range.count),
      on: isOn({ range }),
      pick: toggle({ range }),
    })),
    ...(spread?.empty ? [{ key: "empty", words: t("Empty"), size: spread.empty, says: formatNumber(spread.empty), on: isOn({ empty: true }), pick: toggle({ empty: true }) }] : []),
  ];
  // Names that are each on one record say nothing by being listed, so they're only there to be found.
  const each = col.kind === "text" && !find && lines.length > FEW && lines.every((l) => l.size <= 1);
  const most = Math.max(1, ...lines.map((l) => Math.abs(l.size)));
  if (read.data && !lines.length && !searched) return null;
  return (
    <>
      <RadixMenu.Separator className="ui-divider" />
      {many ? (
        <input
          className="ui-input head-find"
          value={typed}
          placeholder={t("Find a value")}
          aria-label={t("Find a value")}
          onChange={(e) => {
            setSearched(true);
            setTyped(e.target.value);
          }}
          onKeyDown={(e) => {
            // The menu's own keys are left to it. What's typed is for the field.
            if (!["ArrowDown", "ArrowUp", "Escape", "Tab"].includes(e.key)) e.stopPropagation();
          }}
        />
      ) : null}
      {!read.data ? <div className="head-values">{[0, 1, 2, 3].map((i) => <div key={i} className="head-value"><Bone of="value" /></div>)}</div> : each ? null : (
        <div className="head-values" data-scrolls="">
          {lines.map((l) => (
            <RadixMenu.CheckboxItem
              key={l.key}
              className="head-value"
              checked={l.on}
              disabled={!l.pick}
              onSelect={(e) => {
                e.preventDefault();
                l.pick?.();
              }}
            >
              <i style={{ width: `${Math.max(1, (Math.abs(l.size) / most) * 100)}%` }} aria-hidden="true" />
              <span data-said>{l.words}</span>
              <b>{l.says}</b>
            </RadixMenu.CheckboxItem>
          ))}
          {spread?.more ? <div className="head-value more">{t("{n} more", { n: formatNumber(spread.more.values) })}</div> : null}
        </div>
      )}
    </>
  );
}
