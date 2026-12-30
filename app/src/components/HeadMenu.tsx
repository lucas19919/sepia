// What a column's head opens: how to put the rows in order, grouping by it, taking it away, and the values it holds, each
// with how many records have it. Clicking values narrows the list and leaves the menu open, so several can be picked.

import { useDeferredValue, useState, type ReactNode } from "react";
import * as RadixMenu from "@radix-ui/react-dropdown-menu";
import { IconCheck, IconEyeOff, IconLayoutList, IconSortAscending, IconSortDescending } from "@tabler/icons-react";
import type { Me, TypeInfo } from "../api";
import { formatNumber } from "../format";
import { useHeld, type HeldLine } from "../held";
import { t } from "../i18n";
import type { ListState } from "../listquery";
import { Bone } from "./Loading";
import type { Column, Signal } from "./TableCells";

/** The set a table shows and how to change it. `fixed` says the page picks the columns, so none can be hidden. */
export type Narrow = { state: ListState; go: (next: ListState) => void; fixed?: boolean };
export type Sort = { by: string; descending: boolean };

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
          {holds ? <HeldValues me={me} type={type} col={col} narrow={narrow} signals={signals} weigh={col.kind === "link" ? weigh : undefined} /> : null}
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

/** The values a column holds, to narrow the list by. */
function HeldValues({ me, type, col, narrow, signals, weigh }: { me: Me; type: TypeInfo; col: Column; narrow: Narrow; signals?: Signal[]; weigh?: string }) {
  const [typed, setTyped] = useState("");
  const [searched, setSearched] = useState(false);
  const held = useHeld(me, type, col, narrow.state, narrow.go, { find: useDeferredValue(typed.trim()), signals, weigh });
  if (held.none || (held.lines && !held.lines.length && !searched)) return null;
  return (
    <>
      <RadixMenu.Separator className="ui-divider" />
      {searched || held.many ? (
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
      {!held.lines ? <HeldWaiting /> : held.each ? null : (
        <div className="head-values" data-scrolls="">
          {held.lines.map((l) => (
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
              <HeldWords line={l} most={held.most} />
            </RadixMenu.CheckboxItem>
          ))}
          {held.more ? <div className="head-value more">{t("{n} more", { n: formatNumber(held.more) })}</div> : null}
        </div>
      )}
    </>
  );
}

/** One value with how many records have it, over a bar for how many that is. */
export function HeldWords({ line, most }: { line: HeldLine; most: number }) {
  return (
    <>
      <i style={{ width: `${Math.max(1, (Math.abs(line.size) / most) * 100)}%` }} aria-hidden="true" />
      <span data-said>{line.words}</span>
      <b>{line.says}</b>
    </>
  );
}

export function HeldWaiting() {
  return <div className="head-values">{[0, 1, 2, 3].map((i) => <div key={i} className="head-value"><Bone of="value" /></div>)}</div>;
}
