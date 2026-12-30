// What every step of the first-run setup sits in: Sepia's front, one question at a time, with the language top right on
// the first questions, or "Later" on a step that can wait. The question is the title, and the card under it holds the
// answer, with the step's own buttons at its foot, in view while a long step scrolls above them. Each question slides in
// as the last one's answered. No list of steps: the question is the step.

import { createContext, useContext, useEffect, useLayoutEffect, useRef, useState, type CSSProperties, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { IconAlertTriangle, IconCheck, IconChevronDown, IconWorld } from "@tabler/icons-react";
import { Logo } from "../components/Logo";
import type { SetupStep } from "../api";
import type { Item as SheetItem } from "../components/SheetDrop";
import { k, LANGUAGES, setLanguage, t, useLanguage } from "../i18n";
import { Front } from "../components/Front";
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
type Connected = { system: string; id: string; logo?: string; name: string; connector: string; preset?: string; app?: string; tables: number };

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

/** What a step says on the frame above its card. */
type Heading = { title?: string; line?: string; mark?: "drawn" | "working" | "done" };
type Slots = { foot: HTMLElement | null; later: HTMLElement | null; say: (heading: Heading) => void };
const SlotContext = createContext<Slots>({ foot: null, later: null, say: () => undefined });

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
  const [heading, say] = useState<Heading>({});
  return (
    <Front step={step} {...heading} line={heading.line ? <p role="status">{heading.line}</p> : null} corner={<span ref={setLater}>{language ? <LanguagePick /> : null}</span>}>
      <section className={`front-card lg${wide ? " wide" : ""}`}>
        <div key={step} className="front-body stack-5" data-scrolls="">
          <SlotContext.Provider value={{ foot, later, say }}>{children}</SlotContext.Provider>
        </div>
        <div className="front-foot" ref={setFoot} />
      </section>
    </Front>
  );
}

/** A step's question, said in large type above the card, with what's going on under it while Sepia works. */
export function Head({ title, line, mark }: Heading) {
  const { say } = useContext(SlotContext);
  useLayoutEffect(() => say({ title, line, mark }), [say, title, line, mark]);
  return null;
}

/** A step's buttons, at the card's foot: Back on the left, then the step's own. `onSkip` puts "Later" top right, for a step that can wait for Home's popup. */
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
