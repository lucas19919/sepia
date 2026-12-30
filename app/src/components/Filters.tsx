// A list's conditions as chips. "Filter" finds a field by typing, then asks only what that field needs: a checklist for
// a few values, yes or no, a range of dates or amounts, or some text. Each chip opens to change it, and × drops it.
// What a row can't say can still be written in CEL, under "Write a condition".

import { useDeferredValue, useState, type ReactNode } from "react";
import * as RadixPopover from "@radix-ui/react-popover";
import { IconArrowLeft, IconCode, IconFilter, IconPlus } from "@tabler/icons-react";
import type { Me, TypeInfo } from "../api";
import { formatNumber } from "../format";
import { useHeld } from "../held";
import { OWN_GROUPS, columnChoices, columnLabel, kindOf, needsValue, newRow, opsFor, opWords, resolve, rowReady, rowWords, type ListState, type Op, type Row } from "../listquery";
import { Button, Checkbox, Chip, Field, Segmented, Select, TextArea, TextInput } from "../ui";
import { HeldWaiting, HeldWords } from "./HeadMenu";
import { columnOf } from "./TableCells";
import { RecordTitle } from "./Value";
import { k, t } from "../i18n";

/** The kinds of field whose values are offered to pick from. A date is asked for by how long ago, and money by its
 * currency too. */
const COUNTED = new Set(["string", "text", "enum", "boolean", "integer", "decimal"]);

/** The controls for one condition, fitted to what the field holds. */
function RowEditor({ me, type, row, onChange }: { me: Me; type: TypeInfo; row: Row; onChange: (row: Row) => void }) {
  const m = resolve(me, type, row.path);
  const kind = kindOf(m);
  const set = (patch: Partial<Row>) => onChange({ ...row, ...patch });
  const ops = opsFor(kind);

  if (kind === "boolean") {
    return (
      <Segmented
        aria-label={columnLabel(row.path)}
        value={row.value === "false" ? "false" : "true"}
        onChange={(v) => set({ value: v })}
        options={[
          { value: "true", label: t("Yes") },
          { value: "false", label: t("No") },
        ]}
      />
    );
  }

  const opPicker = (
    <Select
      aria-label={t("How it compares")}
      size="s"
      value={row.op}
      onChange={(op) => set({ op: op as Op, value: op === "last_days" && !row.value ? "30" : row.value, values: op === "in" ? row.values ?? [] : row.values })}
      options={ops.map((op) => ({ value: op, label: opWords(op, kind) }))}
    />
  );

  let value: ReactNode = null;
  if (row.op === "in" && m?.values?.length) {
    const chosen = new Set(row.values ?? []);
    value = (
      <div className="filter-checklist">
        {m.values.map((v) => (
          <Checkbox
            key={v}
            label={v}
            checked={chosen.has(v)}
            onChange={(on) => set({ values: on ? [...chosen, v] : [...chosen].filter((x) => x !== v) })}
          />
        ))}
      </div>
    );
  } else if (row.op === "last_days") {
    value = (
      <div className="btn-row filter-inline">
        <TextInput aria-label={t("Days")} inputMode="numeric" value={row.value} onChange={(e) => set({ value: e.target.value.replace(/\D/g, "") })} className="filter-short" />
        <span className="soft small">{t("days")}</span>
        <div className="filter-presets">
          {["7", "30", "90"].map((d) => (
            <Button key={d} size="s" variant={row.value === d ? "primary" : "secondary"} onClick={() => set({ value: d })}>
              {d}
            </Button>
          ))}
        </div>
      </div>
    );
  } else if (needsValue(row.op)) {
    const date = kind === "date" || kind === "timestamp";
    const number = kind === "integer" || kind === "decimal" || kind === "money";
    const input = (v: string, onValue: (v: string) => void, name: string) => (
      <TextInput aria-label={t(name)} type={date ? "date" : "text"} inputMode={number ? "decimal" : undefined} value={v} onChange={(e) => onValue(e.target.value)} autoFocus={name === "Value" || name === "From"} />
    );
    value = (
      <div className="btn-row filter-inline">
        {row.op === "between" ? (
          <>
            {input(row.value, (v) => set({ value: v }), k("From"))}
            <span className="soft small">{t("to")}</span>
            {input(row.to ?? "", (v) => set({ to: v }), k("To"))}
          </>
        ) : (
          input(row.value, (v) => set({ value: v }), k("Value"))
        )}
        {kind === "money" ? (
          <TextInput aria-label={t("Currency")} value={row.currency ?? ""} onChange={(e) => set({ currency: e.target.value.toUpperCase().slice(0, 3) })} placeholder="EUR" className="filter-short" />
        ) : null}
      </div>
    );
  }

  return (
    <div className="filter-editor">
      {opPicker}
      {value}
    </div>
  );
}

/** A field's values, each with how many records have it. Clicking one narrows the list and leaves them open, so several
 * can be picked. What else can be asked of the field is a press away, in `form`, which also stands in where its values
 * can't be counted. */
function PickValues({ me, type, path, state, go, form }: { me: Me; type: TypeInfo; path: string; state: ListState; go: (next: ListState) => void; form: ReactNode }) {
  const [typed, setTyped] = useState("");
  const [asking, setAsking] = useState(false);
  const col = columnOf(me, type, path);
  const find = useDeferredValue(typed.trim());
  const held = useHeld(me, type, col, state, go, { find });
  if (asking || held.none) return form;
  return (
    <>
      {typed || held.many ? <TextInput className="head-find" value={typed} placeholder={t("Find a value")} aria-label={t("Find a value")} autoFocus onChange={(e) => setTyped(e.target.value)} /> : null}
      {held.lines ? (
        <div className="head-values" data-scrolls="">
          {held.lines.map((l) => (
            <button key={l.key} type="button" role="checkbox" aria-checked={l.on} data-state={l.on ? "checked" : "unchecked"} className="head-value" disabled={!l.pick} onClick={l.pick}>
              <HeldWords line={l} most={held.most} />
            </button>
          ))}
          {held.lines.length ? null : <div className="ui-empty-line">{t("Nothing matches.")}</div>}
          {held.more ? <div className="head-value more">{t("{n} more", { n: formatNumber(held.more) })}</div> : null}
        </div>
      ) : (
        <HeldWaiting />
      )}
      <div className="filter-fields-foot">
        <Button size="s" variant="ghost" onClick={() => setAsking(true)}>{t("Other conditions")}</Button>
      </div>
    </>
  );
}

/** A popover that first finds a field, then picks from its values or edits its condition. */
function ConditionPopover({ me, type, start, trigger, open, onOpenChange, onDone, onWrite, first, live }: {
  me: Me;
  type: TypeInfo;
  /** The condition to change, or none to add one. */
  start?: Row;
  trigger: ReactNode;
  open: boolean;
  onOpenChange: (open: boolean) => void;
  onDone: (row: Row) => void;
  onWrite?: () => void;
  /** The fields offered before all others, as the ones an app names. */
  first?: string[];
  /** The list being narrowed, for a field's values to be counted over and picked from. */
  live?: { state: ListState; go: (next: ListState) => void };
}) {
  const [row, setRow] = useState<Row | undefined>(start);
  const [typed, setTyped] = useState("");
  // What someone wrote, such as a decision's note, can't be filtered by.
  const all = columnChoices(me, type).filter((c) => !resolve(me, type, c.path)?.written);
  const named = (first ?? []).flatMap((path) => all.filter((c) => c.path === path).map((c) => ({ ...c, label: columnLabel(c.path), group: k("In this app") })));
  const choices = [...named, ...all.filter((c) => !first?.includes(c.path))];
  const words = typed.toLowerCase().split(/\s+/).filter(Boolean);
  const found = choices.filter((c) => words.every((w) => `${c.label} ${OWN_GROUPS.has(c.group) ? t(c.group) : c.group} ${c.path}`.toLowerCase().includes(w)));
  const groups = [...new Set(found.map((c) => c.group))];
  const change = (next: boolean) => {
    onOpenChange(next);
    if (next) {
      setRow(start);
      setTyped("");
    }
  };
  const form = row ? (
    <form
      className="filter-asked"
      onSubmit={(e) => {
        e.preventDefault();
        if (rowReady(me, type, row)) onDone(row);
      }}
    >
      <RowEditor me={me} type={type} row={row} onChange={setRow} />
      <div className="filter-form-foot">
        <Button type="submit" variant="primary" size="s" disabled={!rowReady(me, type, row)}>
          {start ? t("Update") : t("Add filter")}
        </Button>
      </div>
    </form>
  ) : null;
  return (
    <RadixPopover.Root open={open} onOpenChange={change}>
      <RadixPopover.Trigger asChild>{trigger}</RadixPopover.Trigger>
      <RadixPopover.Portal>
        <RadixPopover.Content className="ui-popover filter-popover" align="start" sideOffset={6} collisionPadding={8}>
          {row ? (
            <div className="filter-form">
              <div className="filter-form-head">
                {!start ? <Button size="s" variant="ghost" icon={<IconArrowLeft size={14} />} label={t("Choose another field")} onClick={() => setRow(undefined)} /> : null}
                <span className="strong">{columnLabel(row.path, resolve(me, type, row.path)?.unit)}</span>
              </div>
              {!start && live && COUNTED.has(kindOf(resolve(me, type, row.path))) ? <PickValues key={row.path} me={me} type={type} path={row.path} state={live.state} go={live.go} form={form} /> : form}
            </div>
          ) : (
            <div>
              <div className="ui-combobox-search">
                <IconFilter size={14} aria-hidden="true" />
                <input autoFocus value={typed} onChange={(e) => setTyped(e.target.value)} placeholder={t("Find a field")} aria-label={t("Find a field")} />
              </div>
              <div className="ui-combobox-list" role="listbox" aria-label={t("Fields")}>
                {found.length === 0 ? <div className="ui-empty-line">{t("No field matches.")}</div> : null}
                {groups.map((g) => (
                  // A group named after a link, and each field's name, are the model's words.
                  <div key={g} role="group" aria-label={OWN_GROUPS.has(g) ? t(g) : g} data-said={OWN_GROUPS.has(g) ? undefined : true}>
                    <div>{OWN_GROUPS.has(g) ? t(g) : g}</div>
                    {found.filter((c) => c.group === g).map((c) => (
                      <div key={c.path} role="option" aria-selected="false" tabIndex={0} className="ui-option" onClick={() => setRow(newRow(me, type, c.path))} onKeyDown={(e) => (e.key === "Enter" ? setRow(newRow(me, type, c.path)) : null)}>
                        <span data-said>{c.label}</span>
                      </div>
                    ))}
                  </div>
                ))}
              </div>
              {onWrite ? (
                <div className="filter-fields-foot">
                  <Button size="s" variant="ghost" icon={<IconCode size={14} />} onClick={onWrite}>{t("Custom CEL")}</Button>
                </div>
              ) : null}
            </div>
          )}
        </RadixPopover.Content>
      </RadixPopover.Portal>
    </RadixPopover.Root>
  );
}

type FilterProps = {
  me: Me;
  type: TypeInfo;
  rows: Row[];
  cel: string;
  onChange: (rows: Row[], cel: string) => void;
};

/** The chips for a list's conditions, and the button that adds one. */
export function FilterBar(props: FilterProps) {
  const { chips, adder, clear } = useFilters(props);
  return (
    <div className="filter-bar">
      {chips}
      {adder}
      {clear}
    </div>
  );
}

/**
 * The same as FilterBar's three parts, for a page that puts them in different places, as a list puts its chips and the
 * button that adds one in its field. `add` is that button, in place of Filter.
 */
export function useFilters({ me, type, rows, cel, onChange, add, first, live }: FilterProps & { add?: ReactNode; first?: string[]; live?: { state: ListState; go: (next: ListState) => void } }): { chips: ReactNode; adder: ReactNode; clear: ReactNode } {
  const [editing, setEditing] = useState<number | "new" | "cel">();
  const [draftCel, setDraftCel] = useState(cel);
  const chips = (
    <>
      {rows.map((row, i) => (
        <ConditionPopover
          key={`${i}-${row.path}`}
          me={me}
          type={type}
          start={row}
          open={editing === i}
          onOpenChange={(o) => setEditing(o ? i : undefined)}
          onDone={(next) => {
            onChange(rows.map((r, j) => (j === i ? next : r)), cel);
            setEditing(undefined);
          }}
          trigger={
            <span>
              {/* A condition made by clicking how values spread is only taken away, not edited. One on a record names it by
                  its title, read again for whoever's looking. */}
              <Chip
                active={editing === i}
                onClick={row.op === "is" || row.op === "range" ? undefined : () => setEditing(i)}
                onRemove={() => onChange(rows.filter((_, j) => j !== i), cel)}
                removeLabel={row.op === "is" ? t("Remove {name} is this record", { name: columnLabel(row.path) }) : t("Remove {name}", { name: rowWords(me, type, row) })}
              >
                {row.op === "is" ? <>{t("{name} is", { name: columnLabel(row.path) })} <RecordTitle object={row.value} /></> : rowWords(me, type, row)}
              </Chip>
            </span>
          }
        />
      ))}
      {cel.trim() || editing === "cel" ? (
        <RadixPopover.Root open={editing === "cel"} onOpenChange={(o) => { setEditing(o ? "cel" : undefined); setDraftCel(cel); }}>
          <RadixPopover.Trigger asChild>
            <span>
              <Chip active={editing === "cel"} onClick={() => setEditing("cel")} onRemove={cel.trim() ? () => onChange(rows, "") : undefined} removeLabel={t("Remove CEL filter")}>
                <IconCode size={13} aria-hidden="true" />{cel.trim() ? t("CEL filter") : t("New CEL filter")}
              </Chip>
            </span>
          </RadixPopover.Trigger>
          <RadixPopover.Portal>
            <RadixPopover.Content className="ui-popover filter-popover wide" align="start" sideOffset={6} collisionPadding={8}>
              <form
                className="filter-form"
                onSubmit={(e) => {
                  e.preventDefault();
                  onChange(rows, draftCel);
                  setEditing(undefined);
                }}
              >
                <Field label={t("CEL expression")}>
                  <TextArea className="mono" rows={3} value={draftCel} placeholder={t("e.g. {example}", { example: 'status == "open" && total > 1000' })} onChange={(e) => setDraftCel(e.target.value)} autoFocus />
                </Field>
                <div className="filter-form-foot">
                  <Button type="submit" variant="primary" size="s">{t("Apply")}</Button>
                </div>
              </form>
            </RadixPopover.Content>
          </RadixPopover.Portal>
        </RadixPopover.Root>
      ) : null}
    </>
  );
  const adder = (
      <ConditionPopover
        me={me}
        type={type}
        first={first}
        live={live}
        open={editing === "new"}
        onOpenChange={(o) => setEditing(o ? "new" : undefined)}
        onDone={(row) => {
          onChange([...rows, row], cel);
          setEditing(undefined);
        }}
        onWrite={() => {
          setDraftCel(cel);
          setEditing("cel");
        }}
        trigger={
          add ?? (
            <Button size="s" variant={rows.length || cel.trim() ? "ghost" : "secondary"} icon={rows.length ? <IconPlus size={14} /> : <IconFilter size={14} />}>
              {rows.length || cel.trim() ? t("Add filter") : t("Filter")}
            </Button>
          )
        }
      />
  );
  const clear = rows.length + (cel.trim() ? 1 : 0) > 1 ? <Button size="s" variant="ghost" onClick={() => onChange([], "")}>{t("Clear all")}</Button> : null;
  return { chips, adder, clear };
}
