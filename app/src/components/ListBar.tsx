// The one row above every table in Decisions, as above a list in Explore: finding by typing, Filter, and a chip for
// each thing it's narrowed by. It's the same height with nothing chosen, so a table starts at the same place on
// every page.

import { IconFilter } from "@tabler/icons-react";
import { useState, type ReactNode } from "react";
import { formatNumber } from "../format";
import { t } from "../i18n";
import { Button, Checkbox, Chip, Popover, SearchField } from "../ui";

type PickOption = { value: string; label: string; count?: number };
/** What a table can be narrowed by: one of its columns, with the values it holds. `single` takes one value at a time,
 * and `fixed` ones are choices of the page's own, offered whatever the rows hold. */
type PickGroup = { id: string; name: string; options: PickOption[]; single?: boolean; fixed?: boolean };
export type Picks = Record<string, string[]>;

export function ListBar({ text, onText, placeholder, groups = [], picks = {}, onPicks, chips, children }: {
  text: string;
  onText: (text: string) => void;
  placeholder: string;
  groups?: PickGroup[];
  picks?: Picks;
  onPicks?: (picks: Picks) => void;
  /** Chips of the page's own, before those of the filter. */
  chips?: ReactNode;
  /** What stands in Filter's place, when a page has its own way to narrow. */
  children?: ReactNode;
}) {
  const [open, setOpen] = useState(false);
  // Nothing to choose between is no filter, unless it's what the list is narrowed by.
  const offered = groups.filter((g) => g.fixed || g.options.length > 1 || (picks[g.id]?.length ?? 0) > 0);
  const chosen = groups.flatMap((g) => (picks[g.id] ?? []).map((value) => ({ group: g, value, label: g.options.find((o) => o.value === value)?.label ?? value })));
  const toggle = (group: PickGroup, value: string, on: boolean) => {
    const now = picks[group.id] ?? [];
    onPicks?.({ ...picks, [group.id]: on ? (group.single ? [value] : [...now, value]) : now.filter((v) => v !== value) });
  };
  return (
    <div className="explore-bar">
      <SearchField value={text} onChange={onText} placeholder={placeholder} />
      {children ?? (
        <Popover
          open={open}
          onOpenChange={setOpen}
          width={280}
          trigger={
            <Button className="explore-tool" aria-label={t("Filter")} disabled={offered.length === 0}>
              <IconFilter size={14} aria-hidden="true" />
              <span className="explore-tool-label">{t("Filter")}</span>
              {chosen.length ? <span className="explore-badge num" aria-hidden="true">{chosen.length}</span> : null}
            </Button>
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
        </Popover>
      )}
      <div className="explore-chips list-filters">
        {chips}
        {chosen.map((c) => (
          <Chip key={`${c.group.id} ${c.value}`} onRemove={() => toggle(c.group, c.value, false)} removeLabel={t("Remove {name}", { name: c.label })}>{c.label}</Chip>
        ))}
      </div>
    </div>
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
