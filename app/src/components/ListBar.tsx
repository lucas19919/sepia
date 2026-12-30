// The field a list in Decisions is found and narrowed in, in the page's head as a list's in Explore is: a chip for each
// thing it's narrowed by, the words typed, and the button that offers what else to narrow it by.

import { IconFilter } from "@tabler/icons-react";
import { useState } from "react";
import { formatNumber } from "../format";
import { t } from "../i18n";
import { usePhone } from "../phone";
import { Checkbox, Chip, Popover, SearchField } from "../ui";

type PickOption = { value: string; label: string; count?: number };
/** What a table can be narrowed by: one of its columns, with the values it holds. `single` takes one value at a time,
 * and `fixed` ones are choices of the page's own, offered whatever the rows hold. */
type PickGroup = { id: string; name: string; options: PickOption[]; single?: boolean; fixed?: boolean };
export type Picks = Record<string, string[]>;

export function ListBar({ text, onText, placeholder, groups = [], picks = {}, onPicks }: {
  text: string;
  onText: (text: string) => void;
  placeholder: string;
  groups?: PickGroup[];
  picks?: Picks;
  onPicks?: (picks: Picks) => void;
}) {
  const [open, setOpen] = useState(false);
  const phone = usePhone();
  // Nothing to choose between is no filter, unless it's what the list is narrowed by.
  const offered = groups.filter((g) => g.fixed || g.options.length > 1 || (picks[g.id]?.length ?? 0) > 0);
  const chosen = groups.flatMap((g) => (picks[g.id] ?? []).map((value) => ({ group: g, value, label: g.options.find((o) => o.value === value)?.label ?? value })));
  const toggle = (group: PickGroup, value: string, on: boolean) => {
    const now = picks[group.id] ?? [];
    onPicks?.({ ...picks, [group.id]: on ? (group.single ? [value] : [...now, value]) : now.filter((v) => v !== value) });
  };
  return (
    <SearchField
      className="list-find"
      value={text}
      onChange={onText}
      placeholder={placeholder}
      lead={phone || !chosen.length ? null : (
        <span className="list-find-chips">
          {chosen.map((c) => (
            <Chip key={`${c.group.id} ${c.value}`} onRemove={() => toggle(c.group, c.value, false)} removeLabel={t("Remove {name}", { name: c.label })}>{c.label}</Chip>
          ))}
        </span>
      )}
    >
      {offered.length === 0 ? null : <Popover
        open={open}
        onOpenChange={setOpen}
        align="end"
        width={280}
        trigger={
          <button type="button" className="list-find-add" aria-label={t("Filter")} title={t("Filter")}>
            <IconFilter size={phone ? 20 : 16} aria-hidden="true" />
            {phone && chosen.length ? <span className="explore-badge num" aria-hidden="true">{chosen.length}</span> : null}
          </button>
        }
      >
        <div className="decision-filter">
          {offered.map((g) => (
            <fieldset key={g.id} data-filter={g.id}>
              <legend>{g.name}</legend>
              {g.options.map((o) => (
                <div key={o.value} className="decision-filter-row">
                  <Checkbox label={o.label} checked={(picks[g.id] ?? []).includes(o.value)} onChange={(on) => toggle(g, o.value, on)} />
                  {o.count !== undefined ? <span className="num">{formatNumber(o.count)}</span> : null}
                </div>
              ))}
            </fieldset>
          ))}
        </div>
      </Popover>}
    </SearchField>
  );
}

/** The values a column holds with how many rows each has, for the filter. */
export function optionsOf<T>(rows: T[], value: (row: T) => string | null | undefined, words: (value: string) => string = (v) => v): PickOption[] {
  const counts = new Map<string, number>();
  for (const row of rows) {
    const v = value(row);
    if (v) counts.set(v, (counts.get(v) ?? 0) + 1);
  }
  return [...counts].map(([v, count]) => ({ value: v, label: words(v), count })).sort((a, b) => (b.count ?? 0) - (a.count ?? 0));
}
