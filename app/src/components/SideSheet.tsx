// A setting's row, and the sheet beside a page: how Sepia keeps a screen simple. A row says what a setting is and how it
// stands, and unfolds the rest under itself, in the address as `sheet`, so a link or the back button opens it too. The
// sheet is for what's connected, such as a channel or a provider, which is a tile.

import type { ReactNode } from "react";
import { IconCheck, IconChevronRight } from "@tabler/icons-react";
import { navigate, useSearch } from "../router";
import { t } from "../i18n";
import { Button, LinkButton, SheetHead, useSheetKeys } from "../ui";
import { DockedSheet } from "./Dock";

type SheetProps = {
  mark?: ReactNode;
  title: ReactNode;
  /** What it is, under its title. */
  sub?: ReactNode;
  /** What it's called to a screen reader, where its title isn't plain words. */
  label?: string;
  /** Buttons beside Close. */
  actions?: ReactNode;
  /** Its last step, which stays in sight at the bottom while the rest scrolls. */
  foot?: ReactNode;
  /** What takes the focus as it opens. */
  first?: string;
  onClose: () => void;
  children: ReactNode;
} & Record<`data-${string}`, string | undefined>;

/** The one sheet a page opens beside itself: its head, what's in it, and a foot. Escape closes it. */
export function SideSheet({ mark, title, sub, label, actions, foot, first, onClose, children, ...data }: SheetProps) {
  const panel = useSheetKeys(onClose, first);
  return (
    <DockedSheet ref={panel} className="sheet side-sheet" aria-label={label ?? (typeof title === "string" ? title : undefined)} {...data}>
      <SheetHead mark={mark} title={title} sub={sub} onClose={onClose}>{actions}</SheetHead>
      <div className="sheet-body">{children}</div>
      {foot ? <div className="sheet-foot">{foot}</div> : null}
    </DockedSheet>
  );
}

/** One line of a list. It opens a sheet, or, given `open`, unfolds what's in it under itself, on the page. */
export function OpenRow({ title, sub, end, quiet, open, onOpen, children, ...data }: { title: ReactNode; sub?: ReactNode; end?: ReactNode; quiet?: boolean; open?: boolean; onOpen: () => void; children?: ReactNode } & Record<`data-${string}`, string>) {
  return (
    <>
      <button type="button" className={`row open-row${quiet ? " quiet" : ""}`} aria-expanded={open} onClick={onOpen} {...data}>
        <span className="grow min-w-0">
          <span className="row-title block truncate">{title}</span>
          {sub ? <span className="row-sub block truncate">{sub}</span> : null}
        </span>
        {end}
        <IconChevronRight size={16} className="chevron" aria-hidden="true" />
      </button>
      {open ? <div className="unfold" data-unfolded><div>{children}</div></div> : null}
    </>
  );
}

/** A setting: what it's called and how it stands, then either the few choices it has, on its row, or what unfolds. */
export type SettingItem = { id: string; name: string; state?: string; end?: ReactNode } & ({ choice: ReactNode; body?: undefined } | { body: ReactNode; choice?: undefined });

/** Settings as a card of rows. `href` is the page's address with a setting open, or without. */
export function SettingRows({ label, items, href }: { label: string; items: SettingItem[]; href: (setting?: string) => string }) {
  const at = useSearch().get("sheet");
  return (
    <div className="card rows" aria-label={label}>
      {items.map((item) =>
        item.choice ? (
          <div key={item.id} className="row open-row" data-setting={item.id}>
            <span className="grow row-title">{item.name}</span>
            {item.choice}
          </div>
        ) : (
          <OpenRow key={item.id} data-setting={item.id} title={item.name} sub={item.state} end={item.end} open={at === item.id} onOpen={() => navigate(href(at === item.id ? undefined : item.id))}>
            {item.body}
          </OpenRow>
        ),
      )}
    </div>
  );
}

type SheetChoice<T extends string> = { value: T; name: string; from?: string; mark?: ReactNode };

/** One of several, as rows with the one in use ticked. */
export function ChoiceRows<T extends string>({ label, value, choices, disabled, onChange }: { label: string; value: T; choices: SheetChoice<T>[]; disabled?: boolean; onChange: (value: T) => void }) {
  return (
    <div className="card rows sheet-choices" role="radiogroup" aria-label={label}>
      {choices.map((c) => (
        <button key={c.value} type="button" className="row" role="radio" aria-checked={c.value === value} aria-label={c.name} disabled={disabled} onClick={() => c.value !== value && onChange(c.value)}>
          {c.mark}
          <span className="grow">
            <span className="row-title block truncate">{c.name}</span>
            {c.from ? <span className="row-sub block">{c.from}</span> : null}
          </span>
          {c.value === value ? <IconCheck size={16} className="sheet-tick" aria-hidden="true" /> : null}
        </button>
      ))}
    </div>
  );
}

export type SheetStep = { title: string; /** What was chosen, once the step is done. */ said: string; ready: boolean; body: ReactNode };

/** Numbered steps, one open at a time. A done one is a line saying what was chosen, with the way back into it. */
export function SheetSteps({ steps, at, onAt }: { steps: SheetStep[]; at: number; onAt: (step: number) => void }) {
  return (
    <div className="sheet-steps">
      {steps.map((step, i) => {
        const state = i < at ? "done" : i === at ? "now" : "later";
        return (
          <div key={step.title} className={`setup-step ${state}`} data-step={i + 1} data-state={state}>
            <span className="setup-step-n">{state === "done" ? <IconCheck size={14} aria-hidden="true" /> : i + 1}</span>
            <div className="setup-step-body">
              <p className="setup-step-title">{step.title}</p>
              {state === "done" ? <p className="setup-step-result">{step.said} · <LinkButton onClick={() => onAt(i)}>{t("Change")}</LinkButton></p> : null}
              {state === "now" ? step.body : null}
              {state === "now" && i < steps.length - 1 ? <Button className="wide" disabled={!step.ready} onClick={() => onAt(i + 1)}>{t("Next")}</Button> : null}
            </div>
          </div>
        );
      })}
    </div>
  );
}
