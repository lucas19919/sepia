// The four moves, the same on anything a person sees: Open it, Ask the copilot about exactly it, Act on it with what
// the model allows, and Watch it, which drafts a rule that tells them when it changes or crosses a line. A record and a
// set each have them, and each move does the same thing wherever it appears.
//
// Ask opens the copilot panel about exactly the thing, handing it only what picks the thing out, a record's address or
// the set's definition, never values read for the screen. That goes to Sepia apart from the question, and Sepia reads
// it again at what the copilot's model may receive.

import { useRef, useState, type ReactNode } from "react";
import { IconBolt, IconExternalLink, IconEye, IconPlus, IconSparkles } from "@tabler/icons-react";
import type { Me, QueryArgs, TypeAction } from "../api";
import { label, recordPath, typeLabel } from "../format";
import { t } from "../i18n";
import { openCopilot, type About } from "../copilot";
import { setHref, type SetFrom } from "../listquery";
import { aheadOn, navigate, openSheet } from "../router";
import { Button, Dialog, Menu, type MenuItem } from "../ui";
import { ActionForm, BulkActionForm, eyesText, outcomeText, type ActionInfo } from "./Actions";
import { WatchDialog, type Watched } from "./Watch";

/** One record, by its address, with the actions `open` says the person may run on it. */
export type OneRecord = {
  kind: "record";
  object: string;
  actions: ActionInfo[];
  /** Where Open leads: the side sheet, or the full page from the sheet. Left out where the record is already open in
   * full. */
  open?: "sheet" | "page";
};

/** A set of records of one type: the ones picked or found, by address, or the records a list's definition picks out. */
export type RecordSet = {
  kind: "set";
  type: string;
  /** The records, when they're known one by one: picked in a list, or found by a search. */
  objects?: string[];
  /** What picks the records out, for a whole list. */
  query?: QueryArgs;
  /** The space it's in, when it's carried from outside Explore, so Open carries it there and says where from. A list
   * that's already open in Explore has none, and nowhere further to go. */
  from?: SetFrom;
};

export type Target = OneRecord | RecordSet;

/** The id in a record's address, after its type. */
const idOf = (object: string) => object.slice(object.indexOf("/") + 1);

/** What the copilot is asked about for a target: a record by its address, records by their ids, or a list by what
 * `query` would be asked for it. */
export function aboutTarget(target: Target): About {
  if (target.kind === "record") return { kind: "record", object: target.object };
  if (target.objects) return { kind: "set", type: target.type, ids: target.objects.map(idOf) };
  const definition = Object.fromEntries(Object.entries(target.query ?? {}).filter(([name, v]) => name !== "type" && name !== "fields" && v !== undefined && v !== ""));
  return { kind: "set", type: target.type, query: definition };
}

/** Opens the copilot about exactly this, in a new conversation. Nothing is asked until the person sends a question. */
function ask(target: Target) {
  openCopilot({ about: aboutTarget(target), fresh: true });
}

/** Opening a set is its list in Explore, read again there at whoever holds it. Only its definition travels: the
 * records it names, or what picks them out, never what was read of them here. */
function openSet(target: RecordSet) {
  if (target.objects) navigate(setHref({ type: target.type, ids: target.objects.map(idOf) }, target.from));
  else if (target.query && target.from) {
    const { type, filter, via, flagged, text, ids } = target.query;
    navigate(setHref({ type, filter, via, flagged, text, ids }, target.from));
  }
}

/** What Watch is about, for a target: the record, or the set by the records picked or the list's conditions. */
function watchedOf(target: Target): Watched {
  if (target.kind === "record") return { kind: "record", object: target.object };
  return { kind: "set", type: target.type, objects: target.objects, query: target.query };
}

// Each form opened is a round of its own, so choosing the same action again starts a fresh form. A form on a set keeps
// the records it was opened on, so changing the picks while it's open doesn't change what it runs on.
type Acting =
  | { kind: "record"; action: string; round: number }
  | { kind: "set"; action: TypeAction; objects: string[]; round: number }
  | { kind: "new"; action: string; round: number };

/**
 * The moves on one thing, as a row of buttons and the form an action opens below it. `lead` and `trail` sit in the
 * row before and after the moves, and `row` is the row's own class, so the moves fit the bar or page they're on.
 */
export function Moves({ me, target, lead, trail, row = "btn-row", featured = [], quiet, onActed, onClosed, onRunning }: {
  me: Me;
  target: Target;
  lead?: ReactNode;
  trail?: ReactNode;
  row?: string;
  /** Actions on the record to show as buttons of their own, first, the first of them the primary one, such as the ones
   * an installed app's view names. Each is shown only if the person may run it, and the rest stay under Act. */
  featured?: string[];
  /** Where room is short, the moves every record has, such as Ask and Watch, are icons once it has its own. */
  quiet?: boolean;
  /** Called once an action has run, so what's shown can be read again. */
  onActed?: () => void;
  /** Called when a form on a set is closed, which is when its records are done with. */
  onClosed?: () => void;
  /** Told when an action on a set starts running and when it's done, so the picks can be held meanwhile. */
  onRunning?: (running: boolean) => void;
}) {
  const [acting, setActing] = useState<Acting>();
  const [running, setRunning] = useState(false);
  const rounds = useRef(0);
  const [outcome, setOutcome] = useState<string>();
  const [watching, setWatching] = useState(false);
  const type = me.catalog.types.find((t) => t.name === (target.kind === "record" ? target.object.slice(0, target.object.indexOf("/")) : target.type));

  const startRecord = (action: string) => {
    setOutcome(undefined);
    setActing({ kind: "record", action, round: ++rounds.current });
  };
  const buttons = target.kind === "record" ? featured.map((name) => target.actions.find((a) => a.action === name)).filter((a): a is ActionInfo => Boolean(a)) : [];
  const items: MenuItem[] =
    target.kind === "record"
      ? target.actions.filter((a) => !buttons.includes(a)).map((a) => {
          const blocked = a.allowed_now === false || !!a.in_progress;
          return {
            label: label(a.action),
            hint: a.in_progress ? t("In progress") : a.allowed_now === false ? t("Not allowed") : eyesText(a.eyes),
            disabled: blocked,
            onSelect: () => startRecord(a.action),
          };
        })
      : target.objects?.length
        ? (type?.actions ?? []).filter((a) => a.target !== "none").map((a) => ({
            label: label(a.name),
            hint: eyesText(a.eyes),
            onSelect: () => setActing({ kind: "set", action: a, objects: [...(target.objects ?? [])], round: ++rounds.current }),
          }))
        : [];

  // A list of a whole type offers the actions that make a record of it, such as New, each as a button of its own.
  const makes = target.kind === "set" && !target.objects ? (type?.actions ?? []).filter((a) => a.target === "none") : [];

  const opens = target.kind === "record" ? target.open !== undefined : !!target.objects?.length || (!!target.query && !!target.from);
  const open = () => {
    if (target.kind === "set") openSet(target);
    else if (target.open === "sheet") openSheet(target.object);
    else navigate(recordPath(target.object));
  };

  const icons = quiet && (buttons.length > 0 || Boolean(lead));
  const every = (
    <>
      {opens ? (
        <Button
          variant={icons ? "ghost" : target.kind === "record" && !buttons.length ? "primary" : "secondary"}
          label={t("Open record")}
          icon={<IconExternalLink className="icon" aria-hidden="true" />}
          onClick={open}
          // A record's page is read ahead as the button is pointed at, as a link's is.
          {...(target.kind === "record" && target.open === "page" ? aheadOn<HTMLButtonElement>(recordPath(target.object)) : {})}
        >
          {icons ? null : target.kind === "record" && target.open === "page" ? t("Open record") : target.kind === "set" ? t("Open as a list") : t("Open")}
        </Button>
      ) : null}
      {makes.map((a) => (
        <Button
          key={a.name}
          icon={<IconPlus className="icon" aria-hidden="true" />}
          className={acting?.kind === "new" && acting.action === a.name ? "active" : undefined}
          title={a.meaning}
          onClick={() => {
            setOutcome(undefined);
            setActing({ kind: "new", action: a.name, round: ++rounds.current });
          }}
        >
          {label(a.name)}
        </Button>
      ))}
      {me.kind === "person" ? (
        <Button variant={icons ? "ghost" : "secondary"} label={t("Ask")} icon={<IconSparkles className="icon" aria-hidden="true" />} onClick={() => ask(target)}>
          {icons ? null : t("Ask")}
        </Button>
      ) : null}
      {items.length > 0 ? (
        <Menu
          align="start"
          items={items}
          trigger={
            <Button variant={icons ? "ghost" : "secondary"} label={t("Act")} icon={<IconBolt className="icon" aria-hidden="true" />} className={acting ? "active" : undefined} disabled={running}>
              {icons ? null : t("Act")}
            </Button>
          }
        />
      ) : null}
      {me.kind === "person" && (target.kind === "record" || target.objects?.length || target.query) ? (
        <Button variant="ghost" label={t("Watch")} icon={<IconEye className="icon" aria-hidden="true" />} onClick={() => setWatching(true)}>
          {icons ? null : t("Watch")}
        </Button>
      ) : null}
    </>
  );
  return (
    <>
      <div className={row} role="toolbar" aria-label={t("Moves")}>
        {lead}
        {buttons.map((a, i) => {
          const blocked = a.allowed_now === false || !!a.in_progress;
          return (
            <Button
              key={a.action}
              variant={i === 0 && !lead ? "primary" : "secondary"}
              className={acting?.kind === "record" && acting.action === a.action ? "active" : undefined}
              disabled={blocked || running}
              title={a.in_progress ? t("In progress") : a.allowed_now === false ? t("Not allowed") : a.meaning}
              data-action={a.action}
              onClick={() => startRecord(a.action)}
            >
              {label(a.action)}
            </Button>
          );
        })}
        {icons ? <span className="moves-icons">{every}</span> : every}
        {trail}
      </div>
      {watching ? <WatchDialog me={me} watched={watchedOf(target)} onClose={() => setWatching(false)} /> : null}
      {acting?.kind === "record" && target.kind === "record" ? (
        <ActionForm
          key={acting.round}
          object={target.object}
          action={acting.action}
          onCancel={() => setActing(undefined)}
          onDone={(state) => {
            setActing(undefined);
            setOutcome(outcomeText(state));
            onActed?.();
          }}
        />
      ) : null}
      {/* In a dialog of its own, since a list's moves sit in its toolbar, where a form has no room. */}
      {acting?.kind === "new" && target.kind === "set" ? (
        <Dialog open onOpenChange={(o) => (o ? null : setActing(undefined))} title={`${label(acting.action)} · ${typeLabel(target.type)}`}>
          <ActionForm
            key={acting.round}
            type={target.type}
            action={acting.action}
            onCancel={() => setActing(undefined)}
            onDone={(state) => {
              setActing(undefined);
              setOutcome(outcomeText(state));
              onActed?.();
            }}
          />
        </Dialog>
      ) : null}
      {acting?.kind === "set" && target.kind === "set" ? (
        <BulkActionForm
          key={acting.round}
          objects={acting.objects}
          action={acting.action}
          onBusy={(busy) => {
            setRunning(busy);
            onRunning?.(busy);
          }}
          onDone={() => onActed?.()}
          onCancel={() => {
            setActing(undefined);
            onClosed?.();
          }}
        />
      ) : null}
      {outcome ? <p className="soft small" role="status">{outcome}</p> : null}
    </>
  );
}
