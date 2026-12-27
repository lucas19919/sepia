// The sheet beside a page, and the rows that open into one: how Sepia keeps a screen simple. A row says what a setting
// is and how it stands, and everything else about it is in its sheet, in the address as `sheet`, so a link or the back
// button opens it too. Tiles are for what is connected, such as a channel or a provider, not for settings.

import type { ReactNode } from "react";
import { IconCheck, IconChevronRight, IconX } from "@tabler/icons-react";
import { navigate, useSearch } from "../router";
import { t } from "../i18n";
import { Button, useSheetKeys } from "../ui";
import { DockedSheet, DockFull } from "./Dock";

export function SideSheet({ mark, label, actions, onClose, setup, children }: { mark?: ReactNode; label: string; actions?: ReactNode; onClose: () => void; setup?: string; children: ReactNode }) {
  const panel = useSheetKeys(onClose);
  return (
    <DockedSheet ref={panel} className="sheet connect-sheet setup-sheet" aria-label={label} data-setup-sheet={setup}>
      <div className="sheet-head setup-sheet-head">
        {mark}
        <span className="grow" />
        {actions}
        <DockFull />
        <Button variant="ghost" icon={<IconX size={16} />} label={t("Close")} onClick={onClose} />
      </div>
      {children}
    </DockedSheet>
  );
}

/** A sheet with its title in its head, what it is under it, and a foot for its last step. */
export function TitledSheet({ title, what, icon, foot, onClose, children }: { title: string; what?: ReactNode; icon: ReactNode; foot?: ReactNode; onClose: () => void; children: ReactNode }) {
  const panel = useSheetKeys(onClose);
  return (
    <DockedSheet ref={panel} className="sheet connect-sheet x-sheet" aria-label={title} data-x-sheet>
      <div className="sheet-head">
        <span className="glyph">{icon}</span>
        <h2>{title}</h2>
        <DockFull />
        <Button variant="ghost" icon={<IconX size={16} />} label={t("Close")} onClick={onClose} />
      </div>
      {what ? <p className="sheet-what">{what}</p> : null}
      <div className="x-body stack-4">{children}</div>
      {foot ? <div className="x-foot">{foot}</div> : null}
    </DockedSheet>
  );
}

/** One line of a list, opening its sheet. */
export function OpenRow({ title, sub, end, quiet, onOpen, ...data }: { title: ReactNode; sub?: ReactNode; end?: ReactNode; quiet?: boolean; onOpen: () => void } & Record<`data-${string}`, string>) {
  return (
    <button type="button" className={`row open-row${quiet ? " quiet" : ""}`} onClick={onOpen} {...data}>
      <span className="grow min-w-0">
        <span className="row-title block truncate">{title}</span>
        {sub ? <span className="row-sub block truncate">{sub}</span> : null}
      </span>
      {end}
      <IconChevronRight size={16} className="quiet" aria-hidden="true" />
    </button>
  );
}

export type SettingItem = { id: string; name: string; state?: string; end?: ReactNode; mark: ReactNode; body: ReactNode };

/** Settings as a card of rows, and the open one's sheet. `href` is the page's address with a setting open, or without. */
export function SettingRows({ label, items, href }: { label: string; items: SettingItem[]; href: (setting?: string) => string }) {
  const open = useSearch().get("sheet");
  const at = items.find((item) => item.id === open);
  return (
    <>
      <div className="card rows" aria-label={label}>
        {items.map((item) => (
          <OpenRow key={item.id} data-setting={item.id} title={item.name} sub={item.state} end={item.end} onOpen={() => navigate(href(item.id))} />
        ))}
      </div>
      {at ? (
        <SideSheet key={at.id} mark={at.mark} label={at.name} onClose={() => navigate(href())}>
          <h2 className="h2 connect-title">{at.name}</h2>
          {at.body}
        </SideSheet>
      ) : null}
    </>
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
          <div key={step.title} className={`stp ${state}`} data-step={i + 1} data-state={state}>
            <span className="stp-n">{state === "done" ? <IconCheck size={14} aria-hidden="true" /> : i + 1}</span>
            <div className="stp-body">
              <p className="stp-title">{step.title}</p>
              {state === "done" ? <p className="stp-result">{step.said} · <button type="button" className="link" onClick={() => onAt(i)}>{t("Change")}</button></p> : null}
              {state === "now" ? step.body : null}
              {state === "now" && i < steps.length - 1 ? <Button className="wide" disabled={!step.ready} onClick={() => onAt(i + 1)}>{t("Next")}</Button> : null}
            </div>
          </div>
        );
      })}
    </div>
  );
}
