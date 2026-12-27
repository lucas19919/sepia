// A record's activity: what happened to it, each event a sentence with the dot that marks its kind, and what people and
// agents wrote on it, in one card.

import { useState, type ReactNode } from "react";
import { IconChevronDown } from "@tabler/icons-react";
import { tool, type TypeInfo } from "../api";
import { useTry } from "../load";
import { formatStamp, label, memberOf, typeLabel, typeOf } from "../format";
import { t, fill } from "../i18n";
import { Value } from "../components/Value";
import { AnswerHead, AnswerText, type Answer } from "../components/Answers";
import { Compose, ThreadLines, threads, useAnswers, type Thread } from "../components/Notes";
import { Block, More } from "../components/RecordParts";
import { signalText } from "../components/Sheet";
import type { ShownFlag } from "./Record";
import type { HistoryEvent, SemanticObject } from "./DossierTypes";
import { plainText } from "../values";

/** One event on the timeline, as a sentence. */
export function eventText(e: HistoryEvent, type?: TypeInfo, onChanged?: () => void): ReactNode {
  const on = e.about ? (
    <>
      {" "}
      {fill(t("on {type} {record}"), { type: typeLabel(typeOf(e.about)).toLowerCase(), record: <Value value={e.about} /> })}
    </>
  ) : null;
  const action = e.action ? label(e.action) : "";
  switch (e.kind) {
    case "value": {
      const m = e.property ? memberOf(type, e.property) : undefined;
      const name = e.property ? label(e.property, m?.unit) : t("A value");
      if (e.property === "source_missing") return e.to === true ? t("Removed from source.") : t("Restored in source.");
      if (e.property === "merged_from")
        return (
          <>
            {fill(t("Merged with {record}{by}."), { record: <Value value={e.to} />, by: e.by ? t(", by {name}", { name: e.by }) : "" })}
            {e.undo && onChanged ? <UndoMerge object={e.undo.object} merged={e.undo.merged} onDone={onChanged} /> : null}
          </>
        );
      if (e.property === "merge_undone") return <>{fill(t("Merge with {record} undone{by}."), { record: <Value value={e.to} />, by: e.by ? t(", by {name}", { name: e.by }) : "" })}</>;
      if (e.from === null || e.from === undefined) {
        return (
          <>
            {fill(t("{name} read as {value}{source}."), { name, value: <Value value={e.to} unit={m?.unit} />, source: e.source ? t(", from {name}", { name: e.source }) : "" })}
          </>
        );
      }
      return (
        <>
          {fill(t("{name} changed from {from} to {to}{source}."), {
            name,
            from: <Value value={e.from} unit={m?.unit} />,
            to: <Value value={e.to} unit={m?.unit} />,
            source: e.source ? t(", in {name}", { name: e.source }) : "",
          })}
        </>
      );
    }
    case "signal_opened":
      return <>{fill(t("{signal} opened{on}."), { signal: e.signal ? signalText(e.signal as ShownFlag) : t("A signal"), on })}</>;
    case "signal_closed":
      return <>{fill(t("{signal} closed{on}."), { signal: e.signal ? signalText(e.signal as ShownFlag) : t("A signal"), on })}</>;
    case "proposed":
      return (
        <>
          {fill(t("{who} proposed {action}{on}."), { who: <b className="dossier-strong">{e.by}</b>, action: action.toLowerCase(), on })}
          {e.state === "waiting" ? t(" Waiting for a decision.") : ""}
        </>
      );
    case "decided":
      return (
        <>
          {fill(e.decision === "approved" ? t("{who} approved {action}{on}.") : t("{who} declined {action}{on}."), { who: e.by, action: action.toLowerCase(), on })}
        </>
      );
    case "finished":
      if (e.state === "stopped")
        return (
          <>
            {e.stopped_by === "sepia"
              ? fill(t("{action}{on}: didn't go ahead when its time was up."), { action, on })
              : fill(t("{action}{on}: stopped by {name}."), { action, on, name: <b className="dossier-strong">{e.stopped_by}</b> })}
          </>
        );
      return (
        <>
          {fill(t("{action}{on}: {state}."), { action, on, state: e.state === "done" ? t("done") : e.state === "not_done" ? t("not completed") : e.state })}
        </>
      );
    case "note":
      return (
        <>
          {e.by}: <Value value={e.text} />
        </>
      );
    case "comment":
      return (
        <>
          <b className="dossier-strong">{e.by}</b>: <Said text={e.text} />
        </>
      );
    case "discovered":
      return (
        <>
          {t("Discovered {name}{tools}.", { name: e.type ? typeLabel(e.type).toLowerCase() : t("a type"), tools: e.tools?.length ? ` (${e.tools.join(", ")})` : "" })}
          {e.dropped ? t(" Inactive (dropped).") : ""}
        </>
      );
    case "reply": {
      const a = e as unknown as Answer;
      return (
        <>
          {fill(t("{reply} to {action}{on}: {text}"), { reply: <AnswerHead a={a} />, action: action.toLowerCase(), on, text: <AnswerText a={a} /> })}
        </>
      );
    }
    // What happened to one of Sepia's own things, such as a sync starting, read from its kind.
    default: {
      const other = e as HistoryEvent;
      return <>{label(other.kind)}{other.state ? `: ${label(other.state).toLowerCase()}` : ""}.</>;
    }
  }
}

/** A comment's words, with the colleagues it mentions picked out. Comments are text people wrote, shown as text. */
export function Said({ text }: { text: unknown }) {
  const parts = plainText(text).split(/(?<![\w.@-])(@[A-Za-z0-9_.-]*[A-Za-z0-9_])/);
  return (
    <span className="break pre-wrap">
      {parts.map((part, n) => (n % 2 === 1 ? <b key={n} className="dossier-strong" data-mention>{part}</b> : part))}
    </span>
  );
}

export function dotOf(e: HistoryEvent): string {
  if (e.kind === "value") return "data";
  if (e.kind === "signal_opened") return "alert";
  if (e.kind === "proposed") return e.state === "waiting" ? "decide" : e.by_kind === "agent" ? "agent" : "person";
  if (e.kind === "note" || e.kind === "discovered") return "agent";
  if (e.kind === "comment") return "person";
  return "person";
}

/** The most entries the activity opens with. */
const MOST_ENTRIES = 12;

type Entry = { at: string; key: string; thread?: Thread; events: HistoryEvent[] };

/** Everything that happened to a record, newest first. What one read of a source brought in at once is one entry. */
export function entries(events: HistoryEvent[]): Entry[] {
  const out: Entry[] = threads(events).map((thread) => ({ at: thread.at, key: thread.key, thread, events: [] }));
  let open: Entry | undefined;
  for (const e of events) {
    if (e.kind === "comment" || e.kind === "answer") continue;
    const first = isFirstRead(e);
    const last = open?.events[0];
    if (first && open && last && last.source === e.source && last.at.slice(0, 16) === e.at.slice(0, 16)) open.events.push(e);
    else {
      const made: Entry = { at: e.at, key: e.part, events: [e] };
      out.push(made);
      open = first ? made : undefined;
    }
  }
  const time = (at: string) => new Date(at.replace(" ", "T").replace(/\+00$/, "Z")).getTime();
  return out.map((entry, i) => ({ entry, i })).sort((a, b) => time(b.entry.at) - time(a.entry.at) || a.i - b.i).map(({ entry }) => entry);
}

/** A value read for the first time, rather than one that changed or a mark the sync keeps. */
const isFirstRead = (e: HistoryEvent) => e.kind === "value" && (e.from === null || e.from === undefined) && !["source_missing", "merged_from", "merge_undone"].includes(e.property ?? "");

/** What happened to a record and what people said about it, in one card: writing a note first, then the newest. */
export function Activity({ r, type, object, canWrite, onChanged, refresh }: { r: SemanticObject; type?: TypeInfo; object: string; canWrite: boolean; onChanged: () => void; /** Reads the record again without dropping what's on screen or on its way. */ refresh: () => void }) {
  const events = r.history?.events ?? [];
  const [all, setAll] = useState(false);
  const [opened, setOpened] = useState<string[]>([]);
  useAnswers(events, refresh);
  const found = entries(events);
  const shown = all ? found : found.slice(0, MOST_ENTRIES);
  const line = (e: HistoryEvent) => (
    <li key={e.part} data-event={e.kind}>
      <span className={`dot ${dotOf(e)}`} aria-hidden="true" />
      <span className="activity-what">{eventText(e, type, onChanged)}</span>
      <span className="when">{formatStamp(e.at)}</span>
    </li>
  );
  return (
    <Block title={t("Activity")} className="record-activity" data-section="history">
      {canWrite ? <Compose object={object} onWritten={onChanged} /> : null}
      {found.length ? (
        <ul className="activity">
          {shown.flatMap((entry) => {
            if (entry.thread) return [<ThreadLines key={entry.key} thread={entry.thread} />];
            const [e] = entry.events;
            if (entry.events.length === 1) return [line(e)];
            const open = opened.includes(entry.key);
            return [
              <li key={entry.key} data-event="read">
                <span className="dot data" aria-hidden="true" />
                <button type="button" className="activity-what activity-group" aria-expanded={open} onClick={() => setOpened(open ? opened.filter((k) => k !== entry.key) : [...opened, entry.key])}>
                  {e.source ? t("{n} values read from {source}", { n: entry.events.length, source: e.source }) : t("{n} values read", { n: entry.events.length })}
                  <IconChevronDown size={14} aria-hidden="true" />
                </button>
                <span className="when">{formatStamp(e.at)}</span>
              </li>,
              ...(open ? entry.events.map(line) : []),
            ];
          })}
        </ul>
      ) : <p className="meta block-foot">{t("No activity yet.")}</p>}
      {found.length > shown.length ? <More onClick={() => setAll(true)}>{t("{n} more", { n: found.length - shown.length })}</More> : r.history?.more ? <p className="meta block-foot">{t("Showing latest events.")}</p> : null}
    </Block>
  );
}

/** Undoes a merge, after asking once: the record folded in is its own again, and the two are never joined again. */
export function UndoMerge({ object, merged, onDone }: { object: string; merged: string; onDone: () => void }) {
  const [asking, setAsking] = useState(false);
  const { busy, problem, attempt } = useTry();
  const undo = () =>
    attempt(async () => {
      await tool("undo_merge", { object, merged });
      setAsking(false);
      onDone();
    });
  return (
    <span className="undo-merge">
      {" "}
      {asking ? (
        <>
          <span className="soft">{t("Split them? They won't be joined again.")} </span>
          <button type="button" className="link-button" disabled={busy} onClick={undo}>
            {t("Undo merge")}
          </button>
          {" · "}
          <button type="button" className="link-button" onClick={() => setAsking(false)}>
            {t("Cancel")}
          </button>
        </>
      ) : (
        <button type="button" className="link-button" onClick={() => setAsking(true)}>
          {t("Undo merge")}
        </button>
      )}
      {problem ? <span className="problem"> {problem}</span> : null}
    </span>
  );
}
