// A page of settings, as a form: a card for each part, and in it a line for each setting, its name on the left and what's
// set on the right, in a field where it can be changed. What's typed is saved on leaving the field or with Enter, and
// Escape puts it back.

import { useEffect, useRef, useState, type InputHTMLAttributes, type ReactNode } from "react";
import { IconChevronRight } from "@tabler/icons-react";
import { describe } from "../load";
import { Link, useSearch } from "../router";
import { Button, PageHead, Problem, Select, TextInput, useToast, type Option } from "../ui";
import { Block } from "./RecordParts";

/** A value that's typed. Saving it says why where it couldn't. */
export type Typed = Pick<InputHTMLAttributes<HTMLInputElement>, "placeholder" | "inputMode" | "autoComplete" | "maxLength"> & {
  /** What it's called, where a setting has more than one. */
  name?: string;
  value: string;
  save: (value: string) => Promise<string | undefined>;
  /** Leaves out what it can't hold. */
  clean?: (text: string) => string;
  /** The button that sends it, where typing makes something new rather than changing what's set. */
  submit?: string;
};

export type Setting = {
  id: string;
  /** The card it's in, by its name. One without a name has no heading. */
  part: string;
  name: ReactNode;
  icon?: ReactNode;
  /** What's set, where it's only read. */
  said?: ReactNode;
  /** A few words under its name. */
  note?: ReactNode;
  typed?: Typed[];
  picked?: { value: string; options: Option[]; pick: (value: string) => void };
  /** What it's changed with, where that's neither typed nor picked. */
  control?: ReactNode;
  /** Where the line leads. */
  href?: string;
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

/** One value being typed. */
function TypedField({ name, typed }: { name?: string; typed: Typed }) {
  const { value, save, clean = (text) => text, name: own, submit, ...input } = typed;
  const [draft, setDraft] = useState(value);
  // What was last sent from here, or last came from elsewhere. A change is measured against it, so a second one made while
  // the first is still being saved isn't taken for no change.
  const [kept, setKept] = useState(value);
  const [seen, setSeen] = useState(value);
  const [problem, setProblem] = useState<string>();
  if (value !== seen) {
    setSeen(value);
    setKept(value);
    // What's being typed stays.
    if (draft.trim() === kept) setDraft(value);
  }
  const dropped = useRef(false);
  const send = async () => {
    const text = draft.trim();
    if (text === kept) return setProblem(undefined);
    if (!submit) setKept(text);
    const why = await save(text);
    setProblem(why);
    if (why) setKept(value);
    else if (submit) setDraft("");
  };
  const leave = () => {
    if (dropped.current) {
      dropped.current = false;
      setDraft(kept);
      setProblem(undefined);
    } else if (!submit) void send();
  };
  return (
    <div className="setting-typed">
      <TextInput
        autoComplete="off"
        {...input}
        placeholder={input.placeholder ?? own}
        aria-label={[name, own].filter(Boolean).join(", ")}
        aria-invalid={problem ? true : undefined}
        value={draft}
        onChange={(e) => setDraft(clean(e.target.value))}
        onBlur={leave}
        onKeyDown={(e) => {
          if (e.key === "Enter" && submit) void send();
          else if (e.key === "Enter" || e.key === "Escape") {
            dropped.current = e.key === "Escape";
            e.currentTarget.blur();
          }
        }}
      />
      {submit ? <Button disabled={!draft.trim()} onClick={() => void send()}>{submit}</Button> : null}
      <Problem inline>{problem}</Problem>
    </div>
  );
}

function SettingLine({ setting: s, found }: { setting: Setting; found: boolean }) {
  const name = typeof s.name === "string" ? s.name : undefined;
  const line = (
    <>
      <div className="setting-name">
        {s.icon}
        <div className="min-w-0">
          <p>{s.name}</p>
          {s.note ? <p className="meta">{s.note}</p> : null}
        </div>
      </div>
      <div className="setting-value">
        {s.typed?.map((x) => <TypedField key={x.name ?? ""} name={name} typed={x} />)}
        {s.picked ? <Select aria-label={name} value={s.picked.value} options={s.picked.options} onChange={s.picked.pick} /> : null}
        {s.control}
        {s.said !== undefined ? <div className="setting-said">{s.said}</div> : null}
        {s.end}
        {s.href ? <IconChevronRight className="setting-goes" size={16} aria-hidden="true" /> : null}
      </div>
    </>
  );
  const of = { className: "setting", "data-setting": s.id, "data-found": found ? "" : undefined };
  return s.href ? <Link href={s.href} {...of}>{line}</Link> : <div {...of}>{line}</div>;
}

/** The settings in their cards. The one the address names in `at`, as Settings' search does, is brought into sight. */
export function SettingCards({ settings }: { settings: Setting[] }) {
  const at = useSearch().get("at");
  const box = useRef<HTMLDivElement>(null);
  const there = settings.some((s) => s.id === at);
  useEffect(() => {
    const line = there && at ? box.current?.querySelector(`[data-setting="${CSS.escape(at)}"]`) : undefined;
    line?.scrollIntoView({ block: "center" });
    line?.querySelector<HTMLElement>("input, button")?.focus({ preventScroll: true });
  }, [at, there]);
  const parts = [...new Set(settings.map((s) => s.part))];
  return (
    <div ref={box} className="cards setting-cards">
      {parts.map((part) => (
        <Block key={part} title={part}>
          {settings.filter((s) => s.part === part).map((s) => <SettingLine key={s.id} setting={s} found={s.id === at} />)}
        </Block>
      ))}
    </div>
  );
}

export function SettingPage({ title, actions, settings, children }: {
  title: string;
  actions?: ReactNode;
  settings: Setting[];
  /** What's opened beside it. */
  children?: ReactNode;
}) {
  return (
    <div className="page" data-loaded>
      <PageHead title={title} actions={actions} />
      <SettingCards settings={settings} />
      {children}
    </div>
  );
}
