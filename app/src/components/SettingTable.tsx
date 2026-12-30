// A page of settings, as one table: each setting with its value, in the parts they belong to. A row's value is changed in
// the row: Enter or leaving the field saves it, and Escape puts it back. On a phone it's changed on a sheet.

import { useRef, useState, type InputHTMLAttributes, type ReactNode } from "react";
import { describe } from "../load";
import { navigate } from "../router";
import { usePhone } from "../phone";
import { t } from "../i18n";
import { Button, Field, PageHead, Problem, Select, TextInput, useToast, type Option } from "../ui";
import { RowsTable, type Col } from "./RowsTable";
import { ChoiceRows, SideSheet } from "./SideSheet";

/** A value that's typed. Saving it says why where it couldn't. */
export type Typed = Pick<InputHTMLAttributes<HTMLInputElement>, "placeholder" | "inputMode" | "autoComplete" | "maxLength"> & {
  /** What it's called, where a setting has more than one. */
  name?: string;
  value: string;
  save: (value: string) => Promise<string | undefined>;
  /** Leaves out what it can't hold. */
  clean?: (text: string) => string;
};

export type Setting = {
  id: string;
  part: string;
  name: string;
  icon?: ReactNode;
  /** What's set, where it isn't only what's typed or picked. */
  said?: ReactNode;
  /** The table's last column. */
  note?: ReactNode;
  typed?: Typed[];
  picked?: { value: string; options: (Option & { label: string })[]; pick: (value: string) => void };
  /** Where the row leads, or what it does. */
  href?: string;
  onOpen?: () => void;
  /** A button after its value. */
  end?: ReactNode;
};

/** Runs a change, says it's done, and gives why where it couldn't be. */
export function useSaving() {
  const toast = useToast();
  return async (change: () => Promise<unknown>, done?: string): Promise<string | undefined> => {
    try {
      await change();
      if (done) toast({ text: done });
      return undefined;
    } catch (error) {
      return describe(error);
    }
  };
}

/** One value being typed, in its row. */
function TypedCell({ name, typed, first, onDone }: { name: string; typed: Typed; first: boolean; onDone: () => void }) {
  const { value, save, clean = (text) => text, name: own, ...input } = typed;
  const [draft, setDraft] = useState(value);
  const [problem, setProblem] = useState<string>();
  const dropped = useRef(false);
  const leave = async (alone: boolean) => {
    const why = dropped.current || draft.trim() === value ? undefined : await save(draft.trim());
    setProblem(why);
    if (!why && alone) onDone();
  };
  return (
    <span className="setting-typed">
      <TextInput
        autoComplete="off"
        {...input}
        placeholder={input.placeholder ?? own}
        aria-label={own ? `${name}, ${own}` : name}
        aria-invalid={problem ? true : undefined}
        autoFocus={first}
        value={draft}
        onChange={(e) => setDraft(clean(e.target.value))}
        // Going on to the other value of the same row keeps the row open.
        onBlur={(e) => void leave(!e.currentTarget.closest("td")?.contains(e.relatedTarget))}
        onKeyDown={(e) => {
          if (e.key !== "Enter" && e.key !== "Escape") return;
          e.stopPropagation();
          dropped.current = e.key === "Escape";
          e.currentTarget.blur();
        }}
      />
      <Problem inline>{problem}</Problem>
    </span>
  );
}

/** A setting changed on a phone: its fields and Save, or its choices. */
function SettingSheet({ setting: s, onClose }: { setting: Setting; onClose: () => void }) {
  const [drafts, setDrafts] = useState((s.typed ?? []).map((x) => x.value));
  const [problem, setProblem] = useState<string>();
  const [busy, setBusy] = useState(false);
  const save = async () => {
    setBusy(true);
    for (const [i, x] of (s.typed ?? []).entries()) {
      const why = drafts[i].trim() === x.value ? undefined : await x.save(drafts[i].trim());
      if (why) {
        setBusy(false);
        return setProblem(why);
      }
    }
    onClose();
  };
  return (
    <SideSheet title={s.name} onClose={onClose} foot={s.typed ? <Button variant="primary" className="wide" disabled={busy} onClick={() => void save()}>{t("Save")}</Button> : undefined}>
      {s.typed?.map(({ value: _value, save: _save, clean = (text) => text, name = s.name, ...input }, i) => (
        <Field key={name} label={name}>
          <TextInput autoComplete="off" {...input} value={drafts[i]} onChange={(e) => setDrafts(drafts.map((d, at) => (at === i ? clean(e.target.value) : d)))} />
        </Field>
      ))}
      <Problem>{problem}</Problem>
      {s.picked ? (
        <ChoiceRows
          label={s.name}
          value={s.picked.value}
          choices={s.picked.options.filter((o) => !o.disabled).map((o) => ({ value: o.value, name: o.label }))}
          onChange={(value) => { s.picked!.pick(value); onClose(); }}
        />
      ) : null}
    </SideSheet>
  );
}

/** What's typed or picked, as it's read. */
function said(s: Setting): ReactNode {
  if (s.said !== undefined) return s.said;
  if (s.picked) return s.picked.options.find((o) => o.value === s.picked!.value)?.label;
  const typed = (s.typed ?? []).filter((x) => x.value).map((x) => (x.name ? `${x.name} ${x.value}` : x.value)).join(" · ");
  return typed || (s.typed ? <span className="same">{t("Add")}</span> : null);
}

/** The settings as rows, for a page of them or a part of one. `heads` says what the first two columns are, where they
 * aren't settings and values, and `note` what the last says. */
export function SettingRows({ label, settings, heads, note }: { label: string; settings: Setting[]; heads?: [string, string]; note?: string }) {
  const phone = usePhone();
  const [at, setAt] = useState<string>();
  const now = settings.find((s) => s.id === at);
  const value = (s: Setting) => {
    if (!phone && at === s.id && s.typed) return s.typed.map((x, i) => <TypedCell key={x.name ?? ""} name={s.name} typed={x} first={i === 0} onDone={() => setAt((id) => (id === s.id ? undefined : id))} />);
    if (!phone && s.picked) {
      return <Select className="setting-pick" aria-label={s.name} value={s.picked.value} options={s.picked.options} onChange={s.picked.pick} open={at === s.id} onOpenChange={(open) => setAt(open ? s.id : undefined)} />;
    }
    return said(s);
  };
  const cols: Col<Setting>[] = [
    { key: "name", label: heads?.[0] ?? t("Setting"), cell: (s) => <>{s.icon}{s.name}</> },
    { key: "value", label: heads?.[1] ?? t("Value"), said: true, cell: (s) => (s.end && !phone ? <span className="setting-value"><span className="truncate">{value(s)}</span>{s.end}</span> : value(s)) },
    ...(note && !phone ? [{ key: "note", label: note, cell: (s: Setting) => <span className="same">{s.note}</span> }] : []),
  ];
  const open = (s: Setting) => {
    if (s.typed || s.picked) setAt(s.id);
    else if (s.href) navigate(s.href);
    else s.onOpen?.();
  };
  return (
    <>
      <RowsTable label={label} fill rows={settings} cols={cols} rowKey={(s) => s.id} rowName={(s) => s.name} group={(s) => s.part} uncounted attr="data-setting" onOpen={open} empty={t("Nothing here")} />
      {phone && now ? <SettingSheet key={now.id} setting={now} onClose={() => setAt(undefined)} /> : null}
    </>
  );
}

export function SettingTable({ title, actions, settings, note, children }: {
  title: string;
  actions?: ReactNode;
  settings: Setting[];
  note?: string;
  /** What's opened beside it. */
  children?: ReactNode;
}) {
  return (
    <div className="page list-page" data-loaded>
      <PageHead title={title} actions={actions} />
      <SettingRows label={title} settings={settings} note={note} />
      {children}
    </div>
  );
}
