// Work: what needs handling, who has it, and by when. One row per piece of work, a panel with its thread and what
// can be done with it, and a dialog to open new work on a record. The words come from the model's rules and from
// whoever wrote them; nothing here knows a business.

import { useEffect, useState, type FormEvent, type ReactNode } from "react";
import { IconAlertTriangle, IconCheck, IconClock, IconRobot, IconUser, IconUsers } from "@tabler/icons-react";
import { tool } from "../api";
import { describe, useLoad } from "../load";
import { Link } from "../router";
import { ago, formatNumber, label, lower, recordPath, typeLabel } from "../format";
import { k, t } from "../i18n";
import { setHref } from "../listquery";
import { valueText } from "./AnalysisCharts";
import { Button, Dialog, Field, Segmented, TextArea, TextInput, useToast } from "../ui";
import { Value, Withheld } from "./Value";
import { usePersonName } from "../people";

export type WorkItem = {
  id: number;
  object: string;
  record: unknown;
  title: unknown;
  origin: "rule" | "person" | "agent";
  made_by: string;
  owner_kind?: "person" | "team" | "agent" | null;
  owner?: string | null;
  state: "open" | "in_progress" | "waiting" | "done" | "resolved" | "dropped";
  due_at?: string | null;
  overdue: boolean;
  created_at: string;
  closed_at?: string | null;
  /** How it ended, in its closer's words: marked untrusted, or withheld from a reader cleared for less than they were. */
  outcome?: string | { untrusted_text: string } | { withheld: true } | null;
  rule?: string;
  meaning?: string;
  severity?: string | null;
  evidence?: unknown;
  thread?: { at: string; actor: string; kind: string; text: unknown }[];
  may_change?: boolean;
  /** For a signal from a threshold: the number it watches over a group of records, rather than one record. */
  group?: WorkGroup;
};

/** What a threshold's signal is about: a measure over a group of records, the value it's at, and its line, with the set
 * of records it was worked out over as a list's filter. */
type WorkGroup = { measure: string; by?: string | null; key: unknown; value: unknown; above?: number | null; below?: number | null; unit?: string | null; records?: number; filter: string };

/** A threshold's number in words: "Days to get paid 80 days, above 55". */
export function groupFigure(group: WorkGroup): string {
  const unit = group.unit ? ` ${group.unit}` : "";
  const line = group.above != null ? t("above {n}", { n: valueText(group.above) }) : t("below {n}", { n: valueText(group.below) });
  return `${label(group.measure)} ${valueText(group.value)}${unit}, ${line}`;
}

/** Where an item's record opens: its page, or for a threshold's signal, its records as a list in Explore. */
function itemHref(item: WorkItem): string {
  if (item.group) return setHref({ type: item.object.split("/")[0], filter: item.group.filter || undefined }, { space: "decisions" });
  return recordPath(item.object);
}

export const STATE_WORDS: Record<WorkItem["state"], string> = {
  open: k("Open#state"),
  in_progress: k("In progress"),
  waiting: k("Waiting"),
  done: k("Done"),
  resolved: k("Auto-resolved"),
  dropped: k("Dropped"),
};

/** What the work is: a rule's name as words, or what its maker wrote. */
export function workTitle(item: WorkItem): string {
  if (item.rule) return label(item.rule);
  return typeof item.title === "string" && item.title.trim() ? item.title : t("Untitled work");
}

function OwnerIcon({ kind }: { kind?: string | null }) {
  if (kind === "agent") return <IconRobot size={14} aria-hidden="true" />;
  if (kind === "team") return <IconUsers size={14} aria-hidden="true" />;
  return <IconUser size={14} aria-hidden="true" />;
}

export function Owner({ item }: { item: Pick<WorkItem, "owner_kind" | "owner"> }) {
  // A person shows by their name, with their sign-in name on hover.
  const name = usePersonName(item.owner_kind === "person" ? item.owner : undefined);
  if (!item.owner) return <span className="work-owner unowned">{t("Unassigned")}</span>;
  return (
    <span className="work-owner" title={name ? item.owner : undefined}>
      <OwnerIcon kind={item.owner_kind} />
      {item.owner_kind === "team" ? t("Team {name}", { name: item.owner }) : name ?? item.owner}
    </span>
  );
}

/** When it's due, said plainly, and red once it's overdue. */
export function Due({ item }: { item: WorkItem }) {
  if (!item.due_at || !["open", "in_progress", "waiting"].includes(item.state)) return null;
  const at = new Date(item.due_at.replace(" ", "T").replace(/\+00$/, "Z")).getTime();
  const days = Math.round((at - Date.now()) / 86_400_000);
  const words = item.overdue
    ? (days === 0 ? t("Overdue") : Math.abs(days) === 1 ? t("{n} day overdue", { n: Math.abs(days) }) : t("{n} days overdue", { n: Math.abs(days) }))
    : days === 0
      ? t("Due today")
      : days === 1
        ? t("Due tomorrow")
        : t("Due in {n} days", { n: days });
  return (
    <span className={`work-due${item.overdue ? " late" : ""}`}>
      {item.overdue ? <IconAlertTriangle size={13} aria-hidden="true" /> : <IconClock size={13} aria-hidden="true" />}
      {words}
    </span>
  );
}

/** Structured display for work evidence without raw JSON dumps. */
function EvidenceView({ evidence }: { evidence: unknown }) {
  if (evidence && typeof evidence === "object" && !Array.isArray(evidence)) {
    const entries = Object.entries(evidence as Record<string, unknown>).filter(([, v]) => v !== undefined);
    if (entries.length > 0) {
      return (
        <dl className="pairs mt-2">
          {entries.map(([k, v]) => (
            <div key={k} className="contents">
              <dt>{label(k)}</dt>
              <dd><Value value={v} /></dd>
            </div>
          ))}
        </dl>
      );
    }
  }
  return <div className="small mt-2"><Value value={evidence} /></div>;
}

/** One piece of work in a list. */
export function WorkRow({ item, onOpen, showRecord = true }: { item: WorkItem; onOpen: () => void; showRecord?: boolean }) {
  return (
    <button type="button" className="row" onClick={onOpen}>
      <span className={`severity ${item.severity ?? (item.origin === "rule" ? "low" : "none")}`} aria-hidden="true" />
      <span className="work-row-main">
        <span className="strong">{workTitle(item)}</span>
        {showRecord ? (
          <span className="soft small">
            {typeLabel(item.object.split("/")[0])} · <Value value={item.record} />
            {item.group ? ` · ${groupFigure(item.group)}` : null}
          </span>
        ) : null}
      </span>
      <Due item={item} />
      <Owner item={item} />
      <span className={`tag state-${item.state}`}>{t(STATE_WORDS[item.state])}</span>
    </button>
  );
}

/** Who to give work to: a person, a team or an agent, by their name in Sepia. */
function OwnerFields({ kind, owner, onKind, onOwner }: { kind: string; owner: string; onKind: (kind: "person" | "team" | "agent") => void; onOwner: (owner: string) => void }) {
  return (
    <>
      <Segmented
        aria-label={t("Assign to")}
        value={kind as "person" | "team" | "agent"}
        onChange={onKind}
        options={[
          { value: "person", label: t("Person") },
          { value: "team", label: t("Team") },
          { value: "agent", label: t("Agent") },
        ]}
      />
      <Field label={kind === "team" ? t("Team") : kind === "agent" ? t("Agent") : t("Username")}>
        <TextInput value={owner} onChange={(e) => onOwner(e.target.value)} />
      </Field>
    </>
  );
}

/** One piece of work in a dialog, over whatever page lists it. */
export function WorkPanel({ id, me, onClose, onChanged }: { id: number; me: string; onClose: () => void; onChanged: () => void }) {
  const [item, setItem] = useState<WorkItem>();
  return (
    <Dialog open onOpenChange={(o) => (o ? null : onClose())} title={item ? workTitle(item) : t("Work")} wide>
      <WorkBody id={id} me={me} onClosed={onClose} onChanged={onChanged} onRead={setItem} />
    </Dialog>
  );
}

/** One piece of work: what it's about, its thread, and what the reader may do with it. `head` goes over it, for a
 * panel that has no title of its own. */
export function WorkBody({ id, me, onClosed, onChanged, onRead, head }: { id: number; me: string; onClosed: () => void; onChanged: () => void; onRead?: (item: WorkItem) => void; head?: (item: WorkItem) => ReactNode }) {
  const found = useLoad<WorkItem>(() => tool("work", { id }), [id]);
  const [note, setNote] = useState("");
  const [handing, setHanding] = useState(false);
  const [closing, setClosing] = useState(false);
  const [kind, setKind] = useState<"person" | "team" | "agent">("person");
  const [owner, setOwner] = useState("");
  const [handNote, setHandNote] = useState("");
  const [outcome, setOutcome] = useState("");
  const [problem, setProblem] = useState<string>();
  const toast = useToast();
  const act = async (name: string, args: Record<string, unknown>, said: string) => {
    setProblem(undefined);
    try {
      await tool(name, { id, ...args });
      toast({ text: said });
      found.reload();
      onChanged();
      return true;
    } catch (error) {
      setProblem(describe(error));
      return false;
    }
  };
  const item = found.data;
  useEffect(() => {
    if (item) onRead?.(item);
    // Only when the work itself is read again.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [item]);
  const open = item && ["open", "in_progress", "waiting"].includes(item.state);
  const addNote = async (event: FormEvent) => {
    event.preventDefault();
    if (note.trim() && (await act("update_work", { note: note.trim() }, t("Note added.")))) setNote("");
  };
  return (
    <>
      {found.problem ? <p className="problem">{found.problem}</p> : null}
      {!item ? <div className="skeleton" aria-label={t("Loading")} /> : (
        <div className="work-panel">
          {head?.(item)}
          <div className="work-facts">
            <Link href={itemHref(item)} className="strong">
              {typeLabel(item.object.split("/")[0])} · <Value value={item.record} />
            </Link>
            <span className={`tag state-${item.state}`}>{t(STATE_WORDS[item.state])}</span>
            <Owner item={item} />
            <Due item={item} />
          </div>
          {item.group ? <p className="small" data-said>{groupFigure(item.group)}{item.group.records != null ? ` · ${t("over {n} records", { n: formatNumber(item.group.records) })}` : ""}</p> : null}
          {item.meaning ? <p className="soft small">{item.meaning}</p> : null}
          {item.outcome ? <p className="small" data-outcome><span className="quiet">{t("Outcome:")} </span>{typeof item.outcome === "object" && "withheld" in item.outcome ? <Withheld /> : <span data-said>{typeof item.outcome === "string" ? item.outcome : item.outcome.untrusted_text}</span>}</p> : null}
          {item.evidence ? (
            <details className="work-evidence">
              <summary className="small">{t("Evidence")}</summary>
              <EvidenceView evidence={item.evidence} />
            </details>
          ) : null}

          <h3 className="section-title mt-4">{t("Thread")}</h3>
          <ol className="work-thread">
            {(item.thread ?? []).map((e, i) => (
              <li key={i}>
                <span className="strong small">{e.actor === "rule" ? "Sepia" : e.actor}</span>
                <span className="quiet t-s"> · {threadWords(e.kind, e.text)} · {ago(e.at)}</span>
                {e.kind === "note" || e.kind === "access_asked" ? (
                  <div className="small mt-1 pre-wrap">{typeof e.text === "string" ? e.text : <Value value={e.text} />}</div>
                ) : null}
              </li>
            ))}
          </ol>

          {open && item.may_change ? (
            <>
              <form className="work-note-form" onSubmit={addNote}>
                <Field label={t("Add a note")}>
                  <TextArea rows={2} value={note} onChange={(e) => setNote(e.target.value)} />
                </Field>
                <Button type="submit" disabled={!note.trim()}>{t("Add note")}</Button>
              </form>
              <div className="ui-actions mt-3">
                {item.state !== "in_progress" ? <Button onClick={() => act("update_work", { state: "in_progress" }, t("Marked in progress."))}>{t("Start")}</Button> : null}
                {item.state !== "waiting" ? <Button onClick={() => act("update_work", { state: "waiting" }, t("Marked waiting."))}>{t("Mark waiting")}</Button> : null}
                {!item.owner || item.owner !== me ? <Button onClick={() => act("hand_over", { owner_kind: "person", owner: me }, t("Assigned to you."))}>{t("Claim")}</Button> : null}
                <Button onClick={() => { setHanding((h) => !h); setClosing(false); }}>{t("Hand over")}</Button>
                <Button variant="primary" icon={<IconCheck size={15} />} onClick={() => { setClosing((c) => !c); setHanding(false); }}>{t("Close work")}</Button>
              </div>
              {handing ? (
                <form
                  className="ui-form card ui-card-pad mt-3"
                  onSubmit={async (e) => {
                    e.preventDefault();
                    if (await act("hand_over", { owner_kind: kind, owner: owner.trim(), note: handNote.trim() || undefined }, t("Handed to {name}.", { name: owner.trim() }))) {
                      setHanding(false);
                      setHandNote("");
                    }
                  }}
                >
                  <OwnerFields kind={kind} owner={owner} onKind={setKind} onOwner={setOwner} />
                  <Field label={t("Note (optional)")}>
                    <TextInput value={handNote} onChange={(e) => setHandNote(e.target.value)} />
                  </Field>
                  <div className="ui-actions push-end"><Button type="submit" variant="primary" disabled={!owner.trim()}>{t("Hand over")}</Button></div>
                </form>
              ) : null}
              {closing ? (
                <form
                  className="ui-form card ui-card-pad mt-3"
                  onSubmit={async (e) => {
                    e.preventDefault();
                    if (await act("close_work", { outcome: outcome.trim() }, t("Resolved."))) onClosed();
                  }}
                >
                  <Field label={t("Outcome")}>
                    <TextArea rows={2} value={outcome} onChange={(e) => setOutcome(e.target.value)} autoFocus />
                  </Field>
                  <div className="ui-actions push-end">
                    <Button onClick={() => act("close_work", { outcome: outcome.trim() || "Dropped.", dropped: true }, t("Dropped.")).then((ok) => ok && onClosed())}>{t("Drop")}</Button>
                    <Button type="submit" variant="primary" disabled={!outcome.trim()}>{t("Resolve")}</Button>
                  </div>
                </form>
              ) : null}
            </>
          ) : null}
          {problem ? <p className="problem mt-3">{problem}</p> : null}
        </div>
      )}
    </>
  );
}

function threadWords(kind: string, text: unknown): string {
  if (kind === "opened") return t("opened");
  if (kind === "assigned") return t("assigned to {name}", { name: typeof text === "string" ? text.replace(/^(person|agent):/, "").replace(/^team:/, `${lower(t("Team"))} `) : t("someone") });
  if (kind === "state") {
    if (typeof text !== "string") return t("updated status");
    const word = STATE_WORDS[text as WorkItem["state"]];
    return t("marked {state}", { state: word ? lower(t(word)) : text });
  }
  if (kind === "session") return t("reviewed this");
  if (kind === "access_asked") return t("requested access");
  if (kind === "action") return t("took an action");
  return t("commented");
}

/** Opening new work on a record: what needs doing, who has it, and by when. */
function OpenWorkDialog({ object, onClose, onOpened }: { object: string; onClose: () => void; onOpened: () => void }) {
  const [title, setTitle] = useState("");
  const [mine, setMine] = useState<"me" | "someone">("me");
  const [kind, setKind] = useState<"person" | "team" | "agent">("person");
  const [owner, setOwner] = useState("");
  const [days, setDays] = useState("");
  const [problem, setProblem] = useState<string>();
  const open = async (event: FormEvent) => {
    event.preventDefault();
    setProblem(undefined);
    try {
      await tool("open_work", {
        object,
        title: title.trim(),
        ...(mine === "someone" ? { owner_kind: kind, owner: owner.trim() } : {}),
        ...(days.trim() ? { due_days: Number(days) } : {}),
      });
      onOpened();
    } catch (error) {
      setProblem(describe(error));
    }
  };
  return (
    <Dialog open onOpenChange={(o) => (o ? null : onClose())} title={t("Open work")}>
      <form className="ui-form" onSubmit={open}>
        <Field label={t("Title")}>
          <TextInput value={title} onChange={(e) => setTitle(e.target.value)} autoFocus maxLength={200} />
        </Field>
        <Segmented aria-label={t("Assignee")} value={mine} onChange={setMine} options={[{ value: "me", label: t("Me#choice") }, { value: "someone", label: t("Someone else") }]} />
        {mine === "someone" ? <OwnerFields kind={kind} owner={owner} onKind={setKind} onOwner={setOwner} /> : null}
        <Field label={t("Due in days")}>
          <TextInput inputMode="numeric" value={days} onChange={(e) => setDays(e.target.value.replace(/\D/g, ""))} />
        </Field>
        {problem ? <p className="problem">{problem}</p> : null}
        <div className="ui-actions push-end">
          <Button type="submit" variant="primary" disabled={!title.trim() || (mine === "someone" && !owner.trim())}>{t("Open work")}</Button>
        </div>
      </form>
    </Dialog>
  );
}

/** The work on one record, for its page. */
export function RecordWork({ object, me }: { object: string; me: string }) {
  const found = useLoad<{ work: WorkItem[] }>(() => tool("work", { owner: "all", state: "all", object, limit: 20 }), [object]);
  const [opened, setOpened] = useState<number>();
  const [making, setMaking] = useState(false);
  const items = found.data?.work ?? [];
  const open = items.filter((w) => ["open", "in_progress", "waiting"].includes(w.state));
  const closed = items.filter((w) => !["open", "in_progress", "waiting"].includes(w.state));
  return (
    <section className="ui-section">
      <div className="ui-section-head">
        <h2 className="section-title">{t("Work")}</h2>
        <Button size="s" variant="ghost" onClick={() => setMaking(true)}>{t("Open work")}</Button>
      </div>
      {found.problem ? <p className="problem small">{found.problem}</p> : null}
      {open.length === 0 && found.data ? <p className="quiet small">{t("No open work.")}</p> : null}
      {open.length ? <div className="card rows">
        {open.map((w) => <WorkRow key={w.id} item={w} showRecord={false} onOpen={() => setOpened(w.id)} />)}
      </div> : null}
      {closed.length ? <p className="quiet t-s mt-2">{closed.length === 1 ? t("1 closed") : t("{n} closed", { n: closed.length })}, {t("last {ago}", { ago: ago(closed[0].closed_at ?? closed[0].created_at) })}</p> : null}
      {opened !== undefined ? <WorkPanel id={opened} me={me} onClose={() => setOpened(undefined)} onChanged={found.reload} /> : null}
      {making ? <OpenWorkDialog object={object} onClose={() => setMaking(false)} onOpened={() => { setMaking(false); found.reload(); }} /> : null}
    </section>
  );
}
