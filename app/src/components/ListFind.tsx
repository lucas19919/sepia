// The one field a list is found and narrowed in. What narrows the list stands in it as chips, typing finds records among
// what's left, and the button at its end adds a condition. A phone has no room for the chips, so there its button opens
// them from the bottom, with how the values spread.

import { useEffect, useState, type ReactNode } from "react";
import { IconFilter, IconPlus } from "@tabler/icons-react";
import type { Me, TypeInfo } from "../api";
import { lower, typePlural } from "../format";
import { t } from "../i18n";
import { readState, type ListState, type Row } from "../listquery";
import { usePhone } from "../phone";
import { BottomSheet, Button, SearchField } from "../ui";
import { useFilters } from "./Filters";
import { Spreads } from "./Spreads";

/** The one row over an app's table, board or calendar: the field, whose narrowing is kept in the address, between what
 * else the view is set by. */
export function PlaceBar({ me, type, state, go, first, start, children, onSignedOut }: { me: Me; type: TypeInfo; state: ListState; go: (next: ListState) => void; /** The fields the app offers to filter by. */ first?: { path: string }[]; start?: ReactNode; children?: ReactNode; onSignedOut: () => void }) {
  return (
    <div className="list-filters">
      {start}
      <ListFind
        me={me}
        type={type}
        state={state}
        narrowed={(state.rows?.length ?? 0) + (state.cel?.trim() ? 1 : 0)}
        onSearch={(text) => go({ ...readState(new URLSearchParams(window.location.search)), text: text || undefined })}
        onRows={(rows, cel) => go({ ...state, rows, cel: cel ?? state.cel })}
        first={first?.map((f) => f.path)}
        onSignedOut={onSignedOut}
      />
      {children}
    </div>
  );
}

export function ListFind({ me, type, state, onSearch, onRows, lead, narrowed, first, onSignedOut }: {
  me: Me;
  type: TypeInfo;
  state: ListState;
  onSearch: (text: string) => void;
  onRows: (rows: Row[], cel?: string) => void;
  /** Chips for what else narrows the list, such as a signal, before those of its conditions. */
  lead?: ReactNode;
  /** How many things narrow the list, which a phone's button says. */
  narrowed: number;
  /** The fields to filter by that come before all others. */
  first?: string[];
  onSignedOut: () => void;
}) {
  const phone = usePhone();
  const value = state.text ?? "";
  const [typed, setTyped] = useState(value);
  const [open, setOpen] = useState(false);
  useEffect(() => {
    if (typed === value) return;
    const wait = window.setTimeout(() => onSearch(typed.trim()), 300);
    return () => window.clearTimeout(wait);
    // Only when the typing changes.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [typed]);
  const filters = useFilters({
    me,
    type,
    rows: state.rows ?? [],
    cel: state.cel ?? "",
    onChange: onRows,
    first,
    live: { state, go: (next) => onRows(next.rows ?? []) },
    add: phone ? <Button icon={<IconPlus size={16} />}>{t("Condition")}</Button> : <button type="button" className="list-find-add" aria-label={t("Add filter")} title={t("Add filter")}><IconFilter size={16} aria-hidden="true" /></button>,
  });
  return (
    <>
      <SearchField
        className="list-find"
        value={typed}
        onChange={setTyped}
        placeholder={t("Search {name}", { name: lower(typePlural(type.name)) })}
        lead={phone || !narrowed ? null : <span className="list-find-chips">{lead}{filters.chips}</span>}
      >
        {phone ? (
          <button type="button" className="list-find-add" aria-label={t("Filter")} aria-expanded={open} onClick={() => setOpen(true)}>
            <IconFilter size={20} aria-hidden="true" />
            {narrowed ? <span className="explore-badge num" aria-hidden="true">{narrowed}</span> : null}
          </button>
        ) : (
          filters.adder
        )}
      </SearchField>
      {phone ? (
        <BottomSheet open={open} onOpenChange={setOpen} label={t("Filter")}>
          <div className="list-find-sheet">
            <div className="list-find-chips">{lead}{filters.chips}{filters.adder}</div>
            <Spreads me={me} type={type} state={state} by={first} onRows={(rows) => onRows(rows)} onSignedOut={onSignedOut} />
          </div>
        </BottomSheet>
      ) : null}
    </>
  );
}
