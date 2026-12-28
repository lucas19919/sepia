// What every step of the first-run setup sits in: the whole window, one question at a time and centered in large type,
// Sepia's mark top left, and top right the language on the first questions, or "Later" on a step that can wait. The
// step's own buttons follow it, and stay in view at the bottom of the window while a long step scrolls behind them. Each
// question fades in where it stands. No list of steps: the question is the step.

import { createContext, useContext, useEffect, useRef, useState, type CSSProperties, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { IconAlertTriangle, IconCheck, IconChevronDown, IconWorld } from "@tabler/icons-react";
import { Logo } from "../components/Logo";
import type { SetupStep } from "../api";
import type { Item as SheetItem } from "../components/SheetDrop";
import { k, LANGUAGES, setLanguage, t, useLanguage } from "../i18n";
import { ARMS, BODY, Wordmark } from "../components/Shell";
import { Button, Menu } from "../ui";

export const STEPS: { id: SetupStep; label: string; optional?: boolean }[] = [
  { id: "account", label: k("Your account") },
  { id: "workspace", label: k("Your firm") },
  { id: "model", label: k("AI models"), optional: true },
  { id: "data", label: k("Your data"), optional: true },
  { id: "apps", label: k("Apps and systems"), optional: true },
];

/** How long Building waits for the model to be drafted before it goes on, leaving the draft going in Build. */
export const LONGEST_WAIT_MS = 3 * 60 * 1000;

/** One of the store's apps, as Build's Apps lists it. */
export type StoreApp = {
  app: string;
  name?: string | null;
  icon?: string | null;
  summary?: string | null;
  needs?: string[];
  needs_source?: string | null;
  source_ready?: boolean;
  types?: { type: string }[];
  installed?: unknown;
  problems?: string[];
  problem?: string;
};

/** A place the firm's data lives, in the sign-in queue: a system picked, under the source name it's sealed as once
 * it's signed in. `prefill` is what "Another database here" carries over from the one before: never a password. */
export type Signin = {
  key: string;
  system: string;
  state: "waiting" | "done" | "skipped";
  /** The source it's sealed as, once it's done, and how many tables its check found. */
  source?: string;
  tables?: number;
  prefill?: Record<string, string>;
};

/** A system signed in to in the data step. One read by Sepia is drafted into the model on Building; one an app reads,
 * such as Stripe, waits for its app. */
export type Connected = { system: string; id: string; logo?: string; name: string; connector: string; preset?: string; app?: string; tables: number };

/** What the data and apps steps chose, carried to Building, where it goes live. */
export type Plan = {
  picked: string[];
  queue: Signin[];
  connected: Connected[];
  /** Each spreadsheet dropped, as Sepia planned it: the type it goes into, or a new one, and how many rows. */
  sheets: SheetItem[];
  /** PDFs, read last, once the types they may be of are in, and looked over in Build's Uploads. */
  papers: File[];
  apps: StoreApp[];
  backups: boolean;
  mail?: string;
  storage: boolean;
};

export const NO_PLAN: Plan = { picked: [], queue: [], connected: [], sheets: [], papers: [], apps: [], backups: false, storage: false };

/** A model added in step 3, the jobs it was given, and what its check said. */
export type Added = { name: string; model: string; jobs?: string[]; works?: string; problem?: string };

export const appName = (a: StoreApp) => a.name ?? a.app;

type Slots = { foot: HTMLElement | null; later: HTMLElement | null };
const SlotContext = createContext<Slots>({ foot: null, later: null });

/** The language the setup shows in, for everyone until they choose their own. It's kept as the first admin is made and
 * as the firm is named. */
function LanguagePick() {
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
      items={LANGUAGES.map((l) => ({ label: l.label, icon: l.value === shown ? <IconCheck size={16} aria-hidden="true" /> : <span />, onSelect: () => setLanguage(l.value) }))}
    />
  );
}

/** The frame every step sits in. `step` keys the question, so a new one fades in. `wide` is for the steps that pick from
 * many, which need the room, and `language` for the first questions, before the firm's language is kept. */
export function Frame({ step, wide, language, children }: { step: string; wide?: boolean; language?: boolean; children: ReactNode }) {
  const [foot, setFoot] = useState<HTMLElement | null>(null);
  const [later, setLater] = useState<HTMLElement | null>(null);
  return (
    <div className="wizard" data-step={step}>
      <header className="wizard-top">
        <Wordmark height={24} />
        <span className="push" ref={setLater}>{language ? <LanguagePick /> : null}</span>
      </header>
      <main className="wizard-main" aria-live="polite" data-scrolls="">
        <section key={step} className={`wizard-step${wide ? " wide" : ""}`}>
          <SlotContext.Provider value={{ foot, later }}>{children}</SlotContext.Provider>
          <div className="wizard-foot lg" ref={setFoot} />
        </section>
      </main>
    </div>
  );
}

/** Sepia's mark, large, for setup's moments: drawn in as it first shows, turning while Sepia builds, and with a tick and
 * a ring of light once it's done. */
export function BrandMark({ state = "drawn", size = 56 }: { state?: "drawn" | "working" | "done"; size?: number }) {
  const arms = ARMS.split("M").filter(Boolean).map((a) => `M${a.trim()}`);
  return (
    <span className={`wizard-mark ${state}`} data-mark={state} aria-hidden="true">
      <span className="wizard-orbit" />
      <svg viewBox="10 0 44 64" width={(size * 44) / 64} height={size} data-drawing="">
        <path className="body" fill="currentColor" fillRule="evenodd" d={BODY} />
        {arms.map((d, n) => (
          <path key={d} className="arm" fill="none" stroke="currentColor" strokeWidth="4.4" strokeLinecap="round" pathLength={1} d={d} style={{ "--n": n } as CSSProperties} />
        ))}
      </svg>
      {state === "done" ? <span className="wizard-done"><IconCheck size={14} /></span> : null}
    </span>
  );
}

/** A step's question, and at most one short line under it, with Sepia's mark above it on the steps that open and end. */
export function Head({ title, line, mark }: { title: string; line?: string; mark?: ReactNode }) {
  return (
    <div className="wizard-head">
      {mark}
      <h1 className="wizard-title">{title}</h1>
      {line ? <p>{line}</p> : null}
    </div>
  );
}

/** A step's buttons, after the step and always in view: Back on the left, then the step's own. `onSkip` puts "Later" top right, for a step that can wait for Home's popup. */
export function Foot({ onBack, onSkip, children }: { onBack?: () => void; onSkip?: () => void; children?: ReactNode }) {
  const { foot, later } = useContext(SlotContext);
  return (
    <>
      {later && onSkip ? createPortal(<Button variant="ghost" onClick={onSkip} data-skip="">{t("Later")}</Button>, later) : null}
      {foot && (onBack || children)
        ? createPortal(
            <>
              {onBack ? <Button variant="ghost" onClick={onBack} data-back="">{t("Back")}</Button> : null}
              {children}
            </>,
            foot,
          )
        : null}
    </>
  );
}

/** A tile to pick: a logo or an icon, a name, a short line, and a tick when it's chosen. `index` staggers the tiles
 * of a group as they come in. */
export function Tile({ on, name, line, logo, icon, disabled, title, onClick, data, index = 0 }: {
  on: boolean;
  name: string;
  line?: string;
  logo?: string | null;
  icon?: ReactNode;
  disabled?: boolean;
  title?: string;
  onClick: () => void;
  data?: string;
  index?: number;
}) {
  return (
    <button type="button" className={`wizard-tile${on ? " on" : ""}`} aria-pressed={on} disabled={disabled} title={title} onClick={onClick} data-tile={data} style={{ "--i": Math.min(index, 24) } as CSSProperties}>
      {logo ? <Logo name={logo} /> : <span className="glyph">{icon}</span>}
      <b>{name}</b>
      {line ? <span className="meta">{line}</span> : null}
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

export function Problem({ text }: { text?: string }) {
  return text ? <p className="problem" role="alert">{text}</p> : null;
}
