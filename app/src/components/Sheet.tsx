// The side sheet: a record opened beside whatever the person was doing, so they never lose their place. It's the top of
// the record: its title and type, the moves, its open signals, and what's filled in: its key values first, then the rest.
// The full page is one click further.
// It lives in the address (`?open=Type/id`), over any screen, and closing it goes back to exactly where it was opened.
// Everything in it is one `read` of the record's semantic object, through the guard at the reader's clearance: the
// same read the dossier makes, and an agent. A record opened from a table's queue also has Previous, Next and
// where it is in the queue, the number to call and the outcomes to log a call with, which stays on the record. A move
// waiting for approval, such as a card dropped on a board's column, is one line under the moves: where it goes, how
// many have approved, and the way to it in Decisions.

import { Fragment, useEffect, useLayoutEffect, useRef, useState } from "react";
import { IconChevronLeft, IconChevronRight, IconPhone, IconX } from "@tabler/icons-react";
import { tool, type Me, type TypeInfo } from "../api";
import { useLoad } from "../load";
import { closeSheet, Link, useSheet } from "../router";
import { knownId, label, memberOf, typeLabel } from "../format";
import { t } from "../i18n";
import { Badge, Button } from "../ui";
import { Moves } from "./Moves";
import { featuredActions, useApps } from "../apps";
import { queueChanged, stepQueue, useQueue, type Queue } from "../queue";
import { describe } from "../load";
import { Dialog } from "../ui";
import { ActionForm, outcomeText } from "./Actions";
import { Value } from "./Value";
import type { ShownFlag } from "../pages/Record";
import type { SemanticObject } from "../pages/DossierTypes";
import { DockFull, useDock } from "./Dock";
import { RecordNotices, Withheld } from "./RecordParts";

/** A signal as one line: the rule that raised it or who did, with its message. */
export function signalText(f: ShownFlag): string {
  if (f.rule) return label(f.rule);
  if (f.kind === "rejected") return t("Rejected call");
  return t("Raised by {name}", { name: f.raised_by ?? t("someone") });
}

/** The most values the sheet shows. The record's page has them all. */
const MOST_PAIRS = 12;

/** The sheet for whatever record the address has open, if any. */
export function SideSheet({ me, onSignedOut }: { me: Me; onSignedOut?: () => void }) {
  const object = useSheet();
  // Whatever opened the sheet gets the focus back when it closes, without moving the screen under it.
  const opener = useRef<Element | null>(null);
  const wasOpen = useRef(false);
  // The sheet is a column of the card, so the page beside it is narrower while it's open and its lines may wrap.
  // Where the page was scrolled is kept, so closing the sheet puts the page back exactly there.
  const scrolled = useRef(0);
  if (object && !wasOpen.current) {
    opener.current = document.activeElement;
    scrolled.current = document.querySelector("main.scroll")?.scrollTop ?? 0;
  }
  useLayoutEffect(() => {
    if (object) {
      wasOpen.current = true;
      return;
    }
    if (wasOpen.current) {
      const page = document.querySelector("main.scroll");
      if (page) page.scrollTop = scrolled.current;
      if (opener.current instanceof HTMLElement && opener.current.isConnected) opener.current.focus({ preventScroll: true });
    }
    wasOpen.current = false;
    opener.current = null;
  }, [object]);
  // Escape closes it, unless a menu or dialog over it is open, which Escape closes first, or someone is typing in an
  // action's form, whose draft closing would lose.
  useEffect(() => {
    if (!object) return;
    const key = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.defaultPrevented) return;
      if (document.querySelector("[role=menu], .ui-dialog, .ui-overlay")) return;
      if (event.target instanceof Element && event.target.closest(".action-form") && event.target.matches("input, textarea, select, [contenteditable]")) return;
      closeSheet();
    };
    document.addEventListener("keydown", key);
    return () => document.removeEventListener("keydown", key);
  }, [object]);
  if (!object) return null;
  return <Sheet key={object} me={me} object={object} onSignedOut={onSignedOut} />;
}

function Sheet({ me, object, onSignedOut }: { me: Me; object: string; onSignedOut?: () => void }) {
  const opened = useLoad<SemanticObject>(() => tool("read", { object, parts: ["values", "signals", "actions"] }), [object], onSignedOut);
  const panel = useRef<HTMLElement>(null);
  useEffect(() => {
    panel.current?.focus({ preventScroll: true });
  }, []);
  const typeName = object.slice(0, object.indexOf("/"));
  const id = object.slice(object.indexOf("/") + 1);
  const type = me.catalog.types.find((t) => t.name === typeName);
  const r = opened.data;
  const values = r?.identity.key_values ?? {};
  const signals = r?.signals?.open ?? [];
  const queue = useQueue();
  const dock = useDock("sheet");
  const at = queue ? queue.objects.indexOf(object) : -1;
  const queued = queue && at >= 0 ? queue : undefined;
  // Logging a call has its own outcomes under the moves, so it isn't a button as well.
  const featured = featuredActions(useApps(), typeName).filter((name) => name !== queued?.mode.log?.name);
  const number = useNumber(object, queued, onSignedOut);
  // What's filled in, key values first. A key value the reader may not read isn't in the answer: it's counted once, with
  // the rest of what's withheld.
  const filled = (v: unknown) => v !== null && v !== undefined && v !== "" && !(Array.isArray(v) && !v.length);
  const keys = (type?.key_properties ?? []).filter((name) => filled(values[name]));
  const pairs: [string, unknown][] = [
    ...keys.map((name): [string, unknown] => [name, values[name]]),
    ...(r?.values?.values ?? []).filter((v) => filled(v.value) && v.name !== type?.title && !(v.name in values)).map((v): [string, unknown] => [v.name, v.value]),
  ].slice(0, MOST_PAIRS);

  return (
    <aside ref={panel} className={`sheet docked${dock.full ? " full" : ""}`} style={dock.full ? undefined : { width: dock.width }} role="dialog" aria-modal="false" aria-label={typeLabel(typeName)} tabIndex={-1} data-sheet={object}>
      {dock.grip}
      {/* As the mock draws it: the title on the frame's row with Close at its end, then what it is, then its moves and values. */}
      <div className="sheet-head">
        <h2>{r ? <Value value={r.identity.title} /> : opened.problem ? t("Not found") : t("Loading…")}</h2>
        {queued ? (
          <span className="sheet-stepper" data-queue={queued.type}>
            <Button variant="ghost" icon={<IconChevronLeft size={16} aria-hidden="true" />} label={t("Previous")} disabled={at === 0} onClick={() => stepQueue(object, -1)} />
            <span className="meta tabular" data-queue-at>
              {t("{n} of {total}", { n: at + 1, total: Math.max(queued.total, queued.objects.length) })}
            </span>
            <Button variant="ghost" icon={<IconChevronRight size={16} aria-hidden="true" />} label={t("Next")} disabled={at >= queued.objects.length - 1} onClick={() => stepQueue(object, 1)} />
          </span>
        ) : null}
        <DockFull dock={dock} />
        <Button variant="ghost" icon={<IconX className="icon" aria-hidden="true" />} label={t("Close")} onClick={closeSheet} />
      </div>
      <p className="eyebrow sheet-what">
        <span className="type">{[typeLabel(typeName), knownId(id)].filter(Boolean).join(" ")}</span>
      </p>
      {opened.problem ? <p className="soft small sheet-gap">{opened.problem}</p> : null}
      {r ? (
        <>
          <div className="sheet-moves">
            <Moves
              me={me}
              target={{ kind: "record", object, actions: r.actions?.actions ?? [], open: "page" }}
              quiet
              featured={featured}
              lead={number ? (
                <a className="btn primary" href={`tel:${number.replace(/[^\d+]/g, "")}`} data-call>
                  <IconPhone size={16} aria-hidden="true" />
                  {t("Call {number}", { number })}
                </a>
              ) : undefined}
              onActed={opened.reload}
            />
          </div>
          <WaitingMoves type={type} runs={r.actions?.runs ?? []} onSignedOut={onSignedOut} />
          {queued?.mode.log ? <QueueLog object={object} queue={queued} onLogged={opened.reload} /> : null}
          <RecordNotices state={r.identity.state} className="sheet-gap" />
          {signals.length ? <section className="sheet-signals" aria-label={t("Open signals")}>
            {signals.map((f, i) => (
              <div key={f.id ?? `${f.rule}-${i}`} className={`signal${f.severity === "low" ? " info" : ""}`}>
                <span className="grow">
                  {signalText(f)}
                  {f.message ? <> · <Value value={f.message} /></> : null}
                </span>
              </div>
            ))}
          </section> : null}
          {pairs.length > 0 ? (
            <dl className="pairs sheet-pairs" aria-label={t("Key values")}>
              {pairs.map(([name, value]) => {
                const m = memberOf(type, name);
                return (
                  <Fragment key={name}>
                    <dt title={m?.meaning}>{label(name, m?.unit)}</dt>
                    <dd>
                      <Value value={value} unit={m?.unit} values={m?.values} />
                    </dd>
                  </Fragment>
                );
              })}
            </dl>
          ) : null}
          {type && type.members_you_cant_read > 0 ? (
            <Withheld className="sheet-withheld">
              {type.members_you_cant_read === 1 ? t("1 more field withheld") : t("{n} more fields withheld", { n: type.members_you_cant_read })}
            </Withheld>
          ) : null}
        </>
      ) : null}
    </aside>
  );
}

type Proposed = { run: number; action: string; state: string; params?: Record<string, unknown>; decisions?: { decision: string }[]; approvals_still_needed?: number };

/** The record's moves waiting for approval, each on one line: where it goes when it sets one of the type's choices, or
 * the action's name, how many have approved of how many it needs, and the way to it in Decisions. */
function WaitingMoves({ type, runs, onSignedOut }: { type?: TypeInfo; runs: number[]; onSignedOut?: () => void }) {
  const read = useLoad<Proposed[]>(
    async () => (await Promise.all(runs.map((id) => (tool("proposal", { id }) as Promise<Proposed>).catch(() => undefined)))).filter((p): p is Proposed => p?.state === "waiting"),
    [runs.join(",")],
    onSignedOut,
  );
  if (!read.data?.length) return null;
  return (
    <>
      {read.data.map((p) => {
        const choice = Object.entries(p.params ?? {}).find(([name, value]) => typeof value === "string" && memberOf(type, name)?.values?.includes(value));
        const approved = (p.decisions ?? []).filter((d) => d.decision === "approved").length;
        return (
          <div key={p.run} className="sheet-wait" data-run={p.run}>
            <Badge tone="decide">{choice ? t("To {stage}", { stage: label(String(choice[1])) }) : label(p.action)}</Badge>
            <span className="grow">{t("Waiting for approval · {n} of {total}", { n: approved, total: approved + (p.approvals_still_needed ?? 0) })}</span>
            <Link className="small" href={`/decisions?choice=${encodeURIComponent(`run:${p.run}`)}`}>
              {t("Decisions")}
            </Link>
          </div>
        );
      })}
    </>
  );
}

/** The number to call for a record in a queue, read through the guard like the rest of the record. */
function useNumber(object: string, queue: Queue | undefined, onSignedOut?: () => void): string | undefined {
  const call = queue?.mode.call;
  const read = useLoad<{ records: { fields: Record<string, unknown> }[] }>(
    () => (call ? tool("query", { type: queue!.type, filter: `this == record(${JSON.stringify(object)})`, fields: [call] }) : Promise.resolve({ records: [] })),
    [object, call],
    onSignedOut,
  );
  const number = call ? read.data?.records[0]?.fields[call] : undefined;
  return typeof number === "string" && number.trim() ? number : undefined;
}

/** Logging a call: the outcomes of the queue's log action as buttons. It runs in place, unless it asks for more or has
 * to be approved, and the sheet stays on the record until Next. */
function QueueLog({ object, queue, onLogged }: { object: string; queue: Queue; onLogged: () => void }) {
  const log = queue.mode.log!;
  const [said, setSaid] = useState<string>();
  const [busy, setBusy] = useState(false);
  const [form, setForm] = useState<string>();
  const done = (outcome: string, state: string) => {
    setSaid(t("Logged: {outcome}. {state}", { outcome: label(outcome), state: outcomeText(state) }));
    onLogged();
    queueChanged();
  };
  const pick = async (outcome: string) => {
    if (log.form || !log.param) {
      setForm(outcome);
      return;
    }
    setBusy(true);
    setSaid(undefined);
    try {
      const ran = (await tool("run_action", { object, action: log.name, params: { [log.param]: outcome }, reason: t("Logged from the queue"), key: crypto.randomUUID() })) as { state?: string };
      done(outcome, ran.state ?? "done");
    } catch (error) {
      setSaid(describe(error));
    } finally {
      setBusy(false);
    }
  };
  return (
    <section className="sheet-log" aria-label={label(log.name)} data-log={log.name}>
      <p className="sheet-log-title" title={log.meaning}>
        {label(log.name)}
      </p>
      <div className="sheet-log-outcomes">
        {log.values.map((v) => (
          <Button key={v} disabled={busy} data-outcome={v} onClick={() => pick(v)}>
            {label(v)}
          </Button>
        ))}
      </div>
      {said ? (
        <p className="meta" role="status">
          {said}
        </p>
      ) : null}
      {form !== undefined ? (
        <Dialog open onOpenChange={(o) => (o ? null : setForm(undefined))} title={label(log.name)}>
          <ActionForm
            object={object}
            action={log.name}
            initialParams={log.param ? { [log.param]: form } : {}}
            onCancel={() => setForm(undefined)}
            onDone={(state) => {
              setForm(undefined);
              done(form, state);
            }}
          />
        </Dialog>
      ) : null}
    </section>
  );
}
