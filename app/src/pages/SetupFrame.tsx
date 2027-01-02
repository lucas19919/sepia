// The one panel every step of the first-run setup is: a title and a line above a card of one size, what the step asks in
// its middle, and at its foot Back, where setup stands and the button that goes on. A step fills in the middle only.

import { createContext, useContext, useEffect, useLayoutEffect, useRef, useState, type CSSProperties, type ReactNode, type SubmitEvent } from "react";
import { createPortal } from "react-dom";
import { IconAlertTriangle, IconCheck, IconChevronDown, IconWorld } from "@tabler/icons-react";
import { Logo } from "../components/Logo";
import { tool, type SetupStep } from "../api";
import type { Item as SheetItem } from "../components/SheetDrop";
import { k, LANGUAGES, setLanguage, t, useLanguage } from "../i18n";
import { Front } from "../components/Front";
import { Button, Menu } from "../ui";

export const STEPS: { id: SetupStep; label: string }[] = [
  { id: "account", label: k("Your account") },
  { id: "model", label: k("Your AI") },
  { id: "workspace", label: k("Your firm") },
  { id: "data", label: k("Your data") },
  { id: "team", label: k("Your team") },
];

/** How long setup waits for the model to be drafted before it goes on, leaving the draft going in Build. */
export const LONGEST_WAIT_MS = 3 * 60 * 1000;

/** A system signed in to in the data step. One read by Sepia is drafted into the model; one an app reads, such as
 * Stripe, comes in with its app. */
type Connected = { system: string; id: string; logo?: string; name: string; connector: string; preset?: string; app?: string; tables: number };

/** What the data step was given. */
export type Plan = {
  connected: Connected[];
  /** Each spreadsheet dropped, as Sepia planned it: the type it goes into, or a new one, and how many rows. */
  sheets: SheetItem[];
  /** Documents, read last, once the types they may be of are in, and looked over in Build's Uploads. */
  papers: File[];
};

export const NO_PLAN: Plan = { connected: [], sheets: [], papers: [] };

/** What a step says on the frame above its card. */
type Heading = { title?: string; line?: string; mark?: "drawn" | "working" | "done" };
type Slots = { foot: HTMLElement | null; later: HTMLElement | null; say: (heading: Heading) => void };
const SlotContext = createContext<Slots>({ foot: null, later: null, say: () => undefined });
/** The form a step's answer is typed in, which the button at the foot sends. */
const FORM = "setup-step";

/** The language the setup shows in, for everyone until they choose their own. Once someone is signed in, it's kept as theirs. */
function LanguagePick({ kept }: { kept: boolean }) {
  const shown = useLanguage();
  return (
    <Menu
      label={t("Language")}
      trigger={
        <Button variant="ghost" data-language={shown}>
          <IconWorld size={16} aria-hidden="true" />
          {LANGUAGES.find((l) => l.value === shown)?.label}
          <IconChevronDown size={14} aria-hidden="true" />
        </Button>
      }
      items={LANGUAGES.map((l) => ({ label: l.label, icon: l.value === shown ? <IconCheck size={16} aria-hidden="true" /> : <span />, onSelect: () => { void setLanguage(l.value); if (kept) void tool("set_language", { language: l.value }).catch(() => undefined); } }))}
    />
  );
}

/** What the steps sit in. `step` keys the question, so a new one slides in while the card stays where it is. */
export function Frame({ step, signedIn = false, children }: { step: string; signedIn?: boolean; children: ReactNode }) {
  const [foot, setFoot] = useState<HTMLElement | null>(null);
  const [later, setLater] = useState<HTMLElement | null>(null);
  const [heading, say] = useState<Heading>({});
  return (
    <Front step={step} {...heading} line={<output>{heading.line}</output>} corner={<><LanguagePick kept={signedIn} /><span ref={setLater} /></>}>
      <section className="front-card lg setup-panel">
        <div key={step} className="front-body" data-scrolls="">
          <SlotContext.Provider value={{ foot, later, say }}>{children}</SlotContext.Provider>
        </div>
        <div className="front-foot" ref={setFoot} />
      </section>
    </Front>
  );
}

/** One step. `busy` says what's being done, in the line under the title, and holds the button. `go` names the button
 * where it isn't Continue, and `onLater` leaves the step for Home's list of what's left. */
export function Panel({ at, title, line, busy, mark, go, ready = true, onGo, onBack, onLater, children }: {
  at: SetupStep;
  title: string;
  line?: string;
  busy?: string | false;
  mark?: Heading["mark"];
  go?: string;
  ready?: boolean;
  onGo?: () => void;
  onBack?: () => void;
  onLater?: () => void;
  children?: ReactNode;
}) {
  const { foot, later, say } = useContext(SlotContext);
  const said = busy || line;
  const shown = busy ? "working" : mark;
  useLayoutEffect(() => say({ title, line: said, mark: shown }), [say, title, said, shown]);
  const send = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    // A sheet opened over the step may hold a form of its own.
    if (event.target === event.currentTarget && ready && !busy) onGo?.();
  };
  const now = STEPS.findIndex((s) => s.id === at);
  return (
    <>
      <form id={FORM} className="setup-ask" onSubmit={send} autoComplete="off" aria-label={title}>{children}</form>
      {later && onLater ? createPortal(<Button variant="ghost" onClick={onLater} data-skip="">{t("Later")}</Button>, later) : null}
      {foot ? createPortal(
        <>
          <span>{onBack ? <Button onClick={onBack} disabled={Boolean(busy)} data-back="">{t("Back")}</Button> : null}</span>
          <span className="setup-dots">
            <span className="sr-only">{t("Step {n} of {all}", { n: now + 1, all: STEPS.length })}</span>
            {STEPS.map((s, i) => <i key={s.id} className={i === now ? "on" : undefined} />)}
          </span>
          <span><Button variant="primary" type="submit" form={FORM} disabled={!ready || Boolean(busy)} data-go="">{go ?? t("Continue")}</Button></span>
        </>,
        foot,
      ) : null}
    </>
  );
}

/** A tile to pick: a logo or an icon, a name, and a tick when it's chosen. `index` staggers the tiles
 * of a group as they come in. */
export function Tile({ on, name, logo, icon, disabled, onClick, data, index = 0 }: {
  on: boolean;
  name: string;
  logo?: string | null;
  icon?: ReactNode;
  disabled?: boolean;
  onClick: () => void;
  data?: string;
  index?: number;
}) {
  return (
    <button type="button" className={`wizard-tile${on ? " on" : ""}`} aria-pressed={on} disabled={disabled} onClick={onClick} data-tile={data} style={{ "--i": Math.min(index, 24) } as CSSProperties}>
      {logo ? <Logo name={logo} /> : <span className="glyph">{icon}</span>}
      <b>{name}</b>
      <span className="wizard-tick" aria-hidden="true"><IconCheck size={12} /></span>
    </button>
  );
}

/** A number counting up to `to` over `ms`, easing out as it arrives, from wherever it was. */
export function useCountUp(to: number | undefined, ms = 900): number {
  const [n, setN] = useState(0);
  const shown = useRef(0);
  useEffect(() => {
    if (to === undefined) return;
    let frame = 0;
    const from = shown.current;
    const began = performance.now();
    const tick = (now: number) => {
      const p = Math.min((now - began) / ms, 1);
      shown.current = Math.round(from + (to - from) * (1 - Math.pow(1 - p, 3)));
      setN(shown.current);
      if (p < 1) frame = requestAnimationFrame(tick);
    };
    frame = requestAnimationFrame(tick);
    return () => cancelAnimationFrame(frame);
  }, [to, ms]);
  return to === undefined ? 0 : n;
}

/** A line saying how something went: a tick when it worked, a warning when it didn't. */
export function Line({ bad, children, data }: { bad?: boolean; children: ReactNode; data?: string }) {
  return (
    <p className={`wizard-line${bad ? " bad" : ""}`} data-line={data}>
      {bad ? <IconAlertTriangle size={16} aria-hidden="true" /> : <IconCheck size={16} aria-hidden="true" />}
      <span className="grow">{children}</span>
    </p>
  );
}
