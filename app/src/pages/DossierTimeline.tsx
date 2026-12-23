// A dossier's timeline: each event on a record as a sentence, with the dot that marks its kind.

import { useState, type ReactNode } from "react";
import { tool, type TypeInfo } from "../api";
import { describe } from "../load";
import { formatStamp, label, memberOf, typeLabel } from "../format";
import { t } from "../i18n";
import { Value } from "../components/Value";
import { AnswerHead, AnswerText, type Answer } from "../components/Answers";
import { signalText } from "../components/Sheet";
import type { ShownFlag } from "./Record";
import type { HistoryEvent, SemanticObject } from "./DossierTypes";
import { fill } from "./DossierSections";

/** One event on the timeline, as a sentence. */
export function eventText(e: HistoryEvent, type?: TypeInfo, onChanged?: () => void): ReactNode {
  const on = e.about ? (
    <>
      {" "}
      {fill(t("on {type} {record}"), { type: typeLabel(e.about.slice(0, e.about.indexOf("/"))).toLowerCase(), record: <Value value={e.about} /> })}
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
  const words = typeof text === "string" ? text : text && typeof text === "object" && "untrusted_text" in text ? String((text as { untrusted_text: unknown }).untrusted_text) : "";
  const parts = words.split(/(?<![\w.@-])(@[A-Za-z0-9_.-]*[A-Za-z0-9_])/);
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

export function HistorySection({ r, type, onChanged }: { r: SemanticObject; type?: TypeInfo; onChanged: () => void }) {
  // Comments and agents' answers are in the record's notes, above.
  const events = (r.history?.events ?? []).filter((e) => e.kind !== "comment" && e.kind !== "answer");
  return (
    <section className="section" aria-label={t("Timeline")} data-section="history">
      <div className="section-head">
        <h2 className="h2">{t("Timeline")}</h2>
      </div>
      {events.length === 0 ? <p className="meta">{t("No activity yet.")}</p> : null}
      <ul className="timeline">
        {events.map((e) => (
          <li key={e.part} data-event={e.kind}>
            <span className={`dot ${dotOf(e)}`} />
            <span>{eventText(e, type, onChanged)}</span>
            <span className="when">{formatStamp(e.at)}</span>
          </li>
        ))}
      </ul>
      {r.history?.more ? <p className="meta mt-2">{t("Showing latest events.")}</p> : null}
    </section>
  );
}

/** Undoes a merge, after asking once: the record folded in is its own again, and the two are never joined again. */
export function UndoMerge({ object, merged, onDone }: { object: string; merged: string; onDone: () => void }) {
  const [asking, setAsking] = useState(false);
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string>();
  const undo = async () => {
    setBusy(true);
    setProblem(undefined);
    try {
      await tool("undo_merge", { object, merged });
      setAsking(false);
      onDone();
    } catch (error) {
      setProblem(describe(error));
    } finally {
      setBusy(false);
    }
  };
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
