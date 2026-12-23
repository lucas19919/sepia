// A field changed in place: a table's `quick_edit` column shows its value as a pill that opens its choices where
// it is. Picking one runs the field's own action through the guard, as the Act menu would, with nothing more to fill in.
// An action that asks for more than the value, or has to be approved, opens its form instead, with the value filled
// in. Nothing here knows what a field means: its choices come from the model, an enum's from the action's parameter,
// and a date's are the next few days or any day picked.

import { useState } from "react";
import { IconChevronDown } from "@tabler/icons-react";
import { tool } from "../api";
import type { QuickField } from "../apps";
import { describe } from "../load";
import { label } from "../format";
import { t } from "../i18n";
import { Dialog, Popover, TextInput, useToast } from "../ui";
import { ActionForm, outcomeText } from "./Actions";
import { Value } from "./Value";

/** A day as the model writes a date, in the reader's own calendar. */
export function isoDay(d: Date): string {
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
}

/** The days a date is most often moved to: today, tomorrow, next Monday and a week from today. */
function nearDays(): { label: string; value: string }[] {
  const at = (days: number) => {
    const d = new Date();
    d.setDate(d.getDate() + days);
    return isoDay(d);
  };
  const monday = ((8 - new Date().getDay()) % 7) || 7;
  return [
    { label: t("Today"), value: at(0) },
    { label: t("Tomorrow"), value: at(1) },
    { label: t("Next Monday"), value: at(monday) },
    { label: t("In a week"), value: at(7) },
  ];
}

/** The value of a quick-edit field as a pill, and its choices when pressed. `known` are values other records have,
 * offered for a field with no fixed values. */
export function QuickEdit({ object, field, value, known = [], onChanged }: { object: string; field: QuickField; value: unknown; known?: string[]; onChanged: () => void }) {
  const [open, setOpen] = useState(false);
  const [typed, setTyped] = useState("");
  const [form, setForm] = useState<{ value: unknown } | null>(null);
  const [busy, setBusy] = useState(false);
  const toast = useToast();
  const name = label(field.path);
  const enumValues = Array.isArray(field.values) ? field.values : field.values ? Object.keys(field.values) : [];
  const withheld = typeof value === "object" && value !== null && "withheld" in value;

  const pick = async (next: unknown) => {
    setOpen(false);
    if (next === value) return;
    if (field.form) {
      setForm({ value: next });
      return;
    }
    setBusy(true);
    try {
      const params = next === null || next === "" ? {} : { [field.param]: next };
      const done = (await tool("run_action", { object, action: field.action, params, reason: t("Changed {field} in place", { field: name }), key: crypto.randomUUID() })) as { state?: string };
      toast({ text: `${name}: ${outcomeText(done.state ?? "done")}` });
      onChanged();
    } catch (error) {
      toast({ text: describe(error) });
    } finally {
      setBusy(false);
    }
  };

  if (withheld) return <Value value={value} />;
  const choices =
    field.kind === "enum"
      ? enumValues.map((v) => ({ label: label(v), value: v as unknown }))
      : field.kind === "date"
        ? nearDays().map((d) => ({ label: d.label, value: d.value as unknown }))
        : field.kind === "boolean"
          ? [
              { label: t("Yes"), value: true as unknown },
              { label: t("No"), value: false as unknown },
            ]
          : known.filter((k) => k !== value).slice(0, 8).map((k) => ({ label: k, value: k as unknown }));
  return (
    <>
      <Popover
        open={open}
        onOpenChange={setOpen}
        width={220}
        trigger={
          <button type="button" className="qe" data-qe={field.path} aria-label={t("Change {field}", { field: name })} aria-expanded={open} disabled={busy} onClick={(e) => e.stopPropagation()}>
            <Value value={value} values={enumValues} />
            <IconChevronDown size={12} aria-hidden="true" className="qe-chevron" />
          </button>
        }
      >
        <div className="qe-choices" role="group" aria-label={t("Change {field}", { field: name })} onClick={(e) => e.stopPropagation()}>
          {choices.map((c) => (
            <button key={String(c.value)} type="button" className={`ui-option${c.value === value ? " active" : ""}`} data-set={String(c.value)} onClick={() => pick(c.value)}>
              {c.label}
            </button>
          ))}
          {field.kind === "date" ? (
            <input className="ui-input fill mt-1" type="date" aria-label={t("Pick a day")} onChange={(e) => (e.target.value ? pick(e.target.value) : undefined)} />
          ) : field.kind !== "enum" && field.kind !== "boolean" ? (
            <form
              onSubmit={(e) => {
                e.preventDefault();
                if (typed.trim()) pick(typed.trim());
              }}
            >
              <TextInput className="fill mt-1" value={typed} placeholder={t("Type and press Enter")} aria-label={name} onChange={(e) => setTyped(e.target.value)} />
            </form>
          ) : null}
          {!field.required && value !== null && value !== undefined && value !== "" ? (
            <button type="button" className="ui-option" data-set="" onClick={() => pick(null)}>
              {t("Clear")}
            </button>
          ) : null}
        </div>
      </Popover>
      {form ? (
        <Dialog open onOpenChange={(o) => (o ? null : setForm(null))} title={label(field.action)}>
          <ActionForm
            object={object}
            action={field.action}
            initialParams={form.value === null ? {} : { [field.param]: form.value }}
            onCancel={() => setForm(null)}
            onDone={(state) => {
              setForm(null);
              toast({ text: `${name}: ${outcomeText(state)}` });
              onChanged();
            }}
          />
        </Dialog>
      ) : null}
    </>
  );
}
