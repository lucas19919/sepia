// What about a record needs someone, in one card at the top of its page: its signals, the work they made, and what's
// true of the record as a whole. Also the dialog that raises a signal, and the control that sets the page to a date.

import { Fragment, useId, useState, type FormEvent, type ReactNode } from "react";
import { IconHistory } from "@tabler/icons-react";
import { tool } from "../api";
import { describe, useLoad } from "../load";
import { navigate } from "../router";
import { formatStamp, lower, typeLabel, typeOf } from "../format";
import { t } from "../i18n";
import { RecordTitle, SheetLink, Value } from "../components/Value";
import { signalText } from "../components/Sheet";
import { More } from "../components/RecordParts";
import { Due, OpenWorkDialog, Owner, STATE_WORDS, WorkPanel, workTitle, type WorkItem } from "../components/Work";
import { Badge, Button, Dialog, Field, Popover, Problem, Select, TextInput } from "../ui";
import type { PathStep, ShownFlag } from "./Record";

const RANK: Record<string, number> = { high: 0, medium: 1, low: 2 };
const OPEN: WorkItem["state"][] = ["open", "in_progress", "waiting"];

/** What needs someone, worst first. A signal a rule raised made a piece of work, so the two are one line, which opens
 * the work. `children` are the lines about the record as a whole, which come first. */
/** The most lines what needs someone opens with, the worst first, so it leaves the page to the record. */
const MOST_LINES = 4;

export function Attention({ object, signals, me, works, canClose, making, setMaking, onChanged, children }: {
  object: string;
  signals: ShownFlag[];
  me: string;
  /** Whether the work on it is read too: for a person, on the record as it is now. */
  works: boolean;
  canClose: boolean;
  /** Whether the dialog that opens new work is up, which the page's menu opens. */
  making: boolean;
  setMaking: (making: boolean) => void;
  onChanged: () => void;
  children?: ReactNode;
}) {
  const found = useLoad<{ work: WorkItem[] }>(() => (works ? tool("work", { owner: "all", state: "all", object, limit: 20 }) : Promise.resolve({ work: [] })), [object, works, signals.length]);
  const [opened, setOpened] = useState<number>();
  const [problem, setProblem] = useState<string>();
  const work = (found.data?.work ?? []).filter((w) => OPEN.includes(w.state));
  const lines = [...signals].sort((a, b) => (RANK[a.severity ?? "low"] ?? 2) - (RANK[b.severity ?? "low"] ?? 2));
  const other = work.filter((w) => !signals.some((f) => f.rule && f.rule === w.rule));
  const [all, setAll] = useState(false);
  const most = all ? Infinity : MOST_LINES;
  const left = lines.length + other.length - most;
  const close = async (id: number) => {
    setProblem(undefined);
    try {
      await tool("close_flag", { id });
      onChanged();
    } catch (error) {
      setProblem(describe(error));
    }
  };
  const changed = () => {
    found.reload();
    onChanged();
  };
  return (
    <>
      <div className="card rows record-attention">
        {children}
        {lines.slice(0, most).map((f, i) => (
          <Line key={f.id ?? `${f.rule}-${i}`} item={f.rule ? work.find((w) => w.rule === f.rule) : undefined} title={f.meaning} wrong={f.severity !== "low"} onOpen={setOpened}
            end={canClose && f.id !== undefined && f.kind !== "rule" ? <Button size="s" onClick={() => void close(f.id!)}>{t("Close")}</Button> : null}
          >
            <span className="row-title">{signalText(f)}</span>
            {f.message ? <span className="soft"> · <Value value={f.message} /></span> : null}
            {f.path && f.path.length > 1 ? <SignalPath path={f.path} /> : null}
          </Line>
        ))}
        {other.slice(0, Math.max(0, most - lines.length)).map((w) => (
          <Line key={`work-${w.id}`} item={w} wrong={w.severity === "high"} onOpen={setOpened}><span className="row-title">{workTitle(w)}</span></Line>
        ))}
        {left > 0 ? <More onClick={() => setAll(true)}>{t("{n} more", { n: left })}</More> : null}
        <Problem className="block-foot">{problem}</Problem>
      </div>
      {opened !== undefined ? <WorkPanel id={opened} me={me} onClose={() => setOpened(undefined)} onChanged={changed} /> : null}
      {making ? <OpenWorkDialog object={object} onClose={() => setMaking(false)} onOpened={() => { setMaking(false); changed(); }} /> : null}
    </>
  );
}

/** One line: how bad it is and what it is, and for work who has it, by when, and where it stands once someone started. */
function Line({ item, title, wrong, end, onOpen, children }: { item?: WorkItem; title?: string; wrong: boolean; end?: ReactNode; onOpen: (id: number) => void; children: ReactNode }) {
  return (
    <div className="row" title={title}>
      <span className={wrong ? "severity high" : "severity"} aria-hidden="true" />
      <span className="grow">{children}</span>
      {end}
      {item ? (
        <>
          <Due item={item} />
          {item.state === "open" ? null : <Badge>{t(STATE_WORDS[item.state])}</Badge>}
          <button type="button" className="attention-work" aria-label={t("Open {name}", { name: workTitle(item) })} onClick={() => onOpen(item.id)}><Owner item={item} /></button>
        </>
      ) : null}
    </div>
  );
}

/** Raising a signal by hand: why, and how bad it is. */
export function RaiseSignal({ object, onClose, onRaised }: { object: string; onClose: () => void; onRaised: () => void }) {
  const [severity, setSeverity] = useState("medium");
  const [message, setMessage] = useState("");
  const [problem, setProblem] = useState<string>();
  const form = useId();
  const raise = async (event: FormEvent) => {
    event.preventDefault();
    try {
      await tool("flag", { object, severity, message: message.trim() });
      onClose();
      onRaised();
    } catch (error) {
      setProblem(describe(error));
    }
  };
  return (
    <Dialog
      open
      onOpenChange={(open) => (open ? null : onClose())}
      title={t("Raise a signal")}
      footer={
        <>
          <Button onClick={onClose}>{t("Cancel")}</Button>
          <Button type="submit" form={form} variant="primary" disabled={!message.trim()}>{t("Raise a signal")}</Button>
        </>
      }
    >
      <form id={form} className="ui-form" onSubmit={raise}>
        <Field label={t("Reason")}>
          <TextInput autoFocus value={message} onChange={(e) => setMessage(e.target.value)} />
        </Field>
        <Field label={t("Severity")}>
          <Select value={severity} onChange={setSeverity} options={[{ value: "low", label: t("Low") }, { value: "medium", label: t("Medium") }, { value: "high", label: t("High") }]} />
        </Field>
        <Problem>{problem}</Problem>
      </form>
    </Dialog>
  );
}

/** The path that explains a rule's signal, record by record, each a link to it by its type and title. Who may read the
 * path sees the signal, so every record on it is one they may read. */
function SignalPath({ path }: { path: PathStep[] }) {
  return (
    <span className="meta" data-path={path.length}>
      {t(" · through ")}
      {path.slice(1).map((step, i) => (
        <Fragment key={step.object}>
          {i > 0 ? " → " : ""}
          <SheetLink object={step.object} data-step={step.object}>
            {lower(typeLabel(typeOf(step.object)))} <RecordTitle object={step.object} />
          </SheetLink>
        </Fragment>
      ))}
    </span>
  );
}

/** Sets the page to a date, or back to now, as `?as_of=` in its address. */
function showAsOf(at: string | undefined) {
  const search = new URLSearchParams(window.location.search);
  if (at) search.set("as_of", at);
  else search.delete("as_of");
  const rest = search.toString();
  navigate(`${window.location.pathname}${rest ? `?${rest}` : ""}`);
}

function AsOfForm({ asOf, onDone }: { asOf?: string; onDone: () => void }) {
  const [day, setDay] = useState("");
  const show = (event: FormEvent) => {
    event.preventDefault();
    if (!day) return;
    // The end of the chosen day where the reader is, or now if that's today.
    const end = new Date(`${day}T23:59:59.999`);
    onDone();
    showAsOf((end.getTime() > Date.now() ? new Date() : end).toISOString());
  };
  return (
    <form className="ui-form" onSubmit={show}>
      <Field label={t("As of")}>
        <TextInput type="date" max={localDay(new Date())} value={day} onChange={(e) => setDay(e.target.value)} />
      </Field>
      <div className="btn-row">
        <Button variant="primary" type="submit" disabled={!day}>{t("Show")}</Button>
        {asOf ? <Button onClick={() => { onDone(); showAsOf(undefined); }}>{t("Back to now")}</Button> : null}
      </div>
    </form>
  );
}

/** The day to see a record as it stood on, from its menu. */
export function AsOfDialog({ onClose }: { onClose: () => void }) {
  return <Dialog open onOpenChange={(open) => (open ? null : onClose())} title={t("See an earlier day")}><AsOfForm onDone={onClose} /></Dialog>;
}

/** The day a record is shown as it stood on, which picks another or goes back to now. */
export function AsOf({ asOf, shown }: { asOf: string; shown?: string }) {
  const [open, setOpen] = useState(false);
  return (
    <Popover
      open={open}
      onOpenChange={setOpen}
      align="end"
      width={280}
      trigger={<Button icon={<IconHistory size={16} aria-hidden="true" />}>{t("As of {when}", { when: shown ? formatStamp(shown) : t("a date") })}</Button>}
    >
      <AsOfForm asOf={asOf} onDone={() => setOpen(false)} />
    </Popover>
  );
}

/** A day as an input of type date writes it, where the reader is. */
function localDay(at: Date): string {
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${at.getFullYear()}-${pad(at.getMonth() + 1)}-${pad(at.getDate())}`;
}
