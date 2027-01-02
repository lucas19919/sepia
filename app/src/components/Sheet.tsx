// A record opened beside whatever the person was doing. It lives in the address (`?open=Type/id`), so closing it goes
// back to exactly there, and it's one `read` through the guard, the same the dossier and an agent make.

import { Fragment, lazy, Suspense, useEffect, useLayoutEffect, useRef, useState } from "react";
import { IconChevronLeft, IconChevronRight, IconPhone } from "@tabler/icons-react";
import { tool, type Me, type TypeInfo } from "../api";
import { useLoad } from "../load";
import { closeSheet, Link, useSheet } from "../router";
import { knownId, label, memberOf, typeLabel, idOf, typeOf } from "../format";
import { t } from "../i18n";
import { Badge, Button, Dialog, SheetHead } from "../ui";
import { Moves } from "./Moves";
import { featuredActions, threadEntry, useApps } from "../apps";
import { queueChanged, stepQueue, useQueue, type Queue } from "../queue";
import { describe } from "../load";
import { ActionForm, outcomeText } from "./Actions";
import { SheetLink, Value } from "./Value";
import type { ShownFlag } from "../pages/Record";
import type { SemanticObject } from "../pages/DossierTypes";
import { useDock } from "./Dock";
import { Notice, RecordNotices, Withheld } from "./RecordParts";
import { Bone, Loading } from "./Loading";

const ThreadSheet = lazy(() => import("../pages/ThreadSheet").then((m) => ({ default: m.ThreadSheet })));

/** A signal as one line: the rule that raised it or who did, with its message. */
export function signalText(f: ShownFlag): string {
  if (f.rule) return label(f.rule);
  if (f.kind === "rejected") return t("Rejected call");
  return t("Raised by {name}", { name: f.raised_by ?? t("someone") });
}

/** The most values the sheet shows. The record's page has them all. */
const MOST_PAIRS = 12;

/** The sheet for whatever record the address has open, if any. */
export function RecordSheet({ me, onSignedOut }: { me: Me; onSignedOut?: () => void }) {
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
  // Escape closes it, unless a menu or dialog over it is open, which Escape closes first.
  useEffect(() => {
    if (!object) return;
    const key = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.defaultPrevented) return;
      if (document.querySelector("[role=menu], .ui-dialog, .ui-overlay")) return;
      // What was opened beside it since closes first.
      const docked = document.querySelectorAll(".main > .sheet");
      if (docked.length && !docked[docked.length - 1].matches("[data-record-sheet]")) return;
      event.preventDefault();
      closeSheet();
    };
    document.addEventListener("keydown", key);
    return () => document.removeEventListener("keydown", key);
  }, [object]);
  const apps = useApps();
  if (!object) return null;
  // A thread of mail opens as what was said in it.
  const thread = threadEntry(apps, typeOf(object));
  const type = thread ? me.catalog.types.find((ty) => ty.name === thread.type) : undefined;
  if (thread && type) {
    return (
      <Suspense fallback={null}>
        <ThreadSheet key={object} me={me} type={type} entry={thread} object={object} onSignedOut={onSignedOut} />
      </Suspense>
    );
  }
  return <Sheet key={object} me={me} object={object} onSignedOut={onSignedOut} />;
}

function Sheet({ me, object, onSignedOut }: { me: Me; object: string; onSignedOut?: () => void }) {
  const opened = useLoad<SemanticObject>(() => tool("read", { object, parts: ["values", "signals", "actions", "links"] }), [object], onSignedOut);
  const panel = useRef<HTMLElement>(null);
  useEffect(() => {
    panel.current?.focus({ preventScroll: true });
  }, []);
  const typeName = typeOf(object);
  const id = idOf(object);
  const type = me.catalog.types.find((t) => t.name === typeName);
  const r = opened.data;
  const values = r?.identity.key_values ?? {};
  const signals = r?.signals?.open ?? [];
  const queue = useQueue();
  const dock = useDock("sheet");
  const at = queue ? queue.objects.indexOf(object) : -1;
  const queued = queue && at >= 0 ? queue : undefined;
  // Logging a call has its own outcomes under the moves, so it isn't a button as well.
  const featured = [...new Set([...(queued?.featured ? [queued.featured] : []), ...featuredActions(useApps(), typeName)])].filter((name) => name !== queued?.mode.log?.name);
  const number = useNumber(object, queued, onSignedOut);
  // What's filled in, key values first. A key value the reader may not read isn't in the answer: it's counted once, with
  // the rest of what's withheld.
  const filled = (v: unknown) => v !== null && v !== undefined && v !== "" && !(Array.isArray(v) && !v.length);
  const keys = (type?.key_properties ?? []).filter((name) => filled(values[name]));
  const pairs: [string, unknown][] = [
    ...keys.map((name): [string, unknown] => [name, values[name]]),
    ...(r?.values?.values ?? []).filter((v) => filled(v.value) && v.name !== type?.title && !(v.name in values)).map((v): [string, unknown] => [v.name, v.value]),
  ].slice(0, MOST_PAIRS);
  // The records it belongs to, one of each, as the first lines of its page's details.
  const ones = (r?.links?.links ?? []).filter((l) => l.cardinality === "one" && l.to && l.first.length > 0);

  return (
    <aside ref={panel} className={`sheet docked${dock.full ? " full" : ""}`} style={dock.full ? undefined : { width: dock.width }} role="dialog" data-record-sheet={object} aria-modal="false" aria-label={typeLabel(typeName)} tabIndex={-1} data-sheet={object}>
      {dock.grip}
      {/* Its name over what it is, as its page has them, with Close at the end, then its moves, signals and values. */}
      <SheetHead title={r ? <Value value={r.identity.title} /> : opened.problem ? t("Not found") : <Bone of="title" />} sub={[typeLabel(typeName), knownId(id)].filter(Boolean).join(" · ")} onClose={closeSheet}>
        {queued ? (
          <span className="sheet-stepper" data-queue={queued.type}>
            <Button variant="ghost" icon={<IconChevronLeft size={16} aria-hidden="true" />} label={t("Previous")} disabled={at === 0} onClick={() => stepQueue(object, -1)} />
            <span className="meta" data-queue-at>
              {t("{n} of {total}", { n: at + 1, total: Math.max(queued.total, queued.objects.length) })}
            </span>
            <Button variant="ghost" icon={<IconChevronRight size={16} aria-hidden="true" />} label={t("Next")} disabled={at >= queued.objects.length - 1} onClick={() => stepQueue(object, 1)} />
          </span>
        ) : null}
      </SheetHead>
      {opened.problem ? <p className="soft small sheet-gap">{opened.problem}</p> : r ? null : <Loading as="facts" n={8} />}
      {r ? (
        <>
          <div className="sheet-moves">
            <Moves
              me={me}
              target={{ kind: "record", object, actions: r.actions?.actions ?? [], open: "page" }}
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
          <div className="rows sheet-lines">
            <RecordNotices state={r.identity.state} />
            {signals.map((f, i) => (
              <Notice key={f.id ?? `${f.rule}-${i}`} wrong={f.severity !== "low"}>
                <span className="row-title">{signalText(f)}</span>
                {f.message ? <span className="soft"> · <Value value={f.message} /></span> : null}
              </Notice>
            ))}
          </div>
          {pairs.length > 0 || ones.length > 0 ? (
            <dl className="pairs sheet-pairs" aria-label={t("Key values")}>
              {ones.map((l) => (
                <Fragment key={l.link}>
                  <dt title={l.meaning}>{label(l.link)}</dt>
                  <dd><SheetLink object={l.first[0].object}><Value value={l.first[0].title} /></SheetLink></dd>
                </Fragment>
              ))}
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
              {type.members_you_cant_read === 1 ? t("1 more field is hidden from you") : t("{n} more fields are hidden from you", { n: type.members_you_cant_read })}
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
      <div className="btn-row">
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
