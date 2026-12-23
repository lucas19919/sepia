// Watch, the fourth move: "tell me when this changes or crosses a line", on a record, a set or a number. It drafts a
// rule, which Sepia writes from what's picked here, with no model, and which goes to whoever looks after the model as a
// change to review. It does nothing until it's published, and its signals then come to whoever watched.
//
// What's sent is only what picks the thing out: a record's address, a list's conditions or the records picked, or an
// analysis's measure, breakdown and conditions. Sepia reads each again at the person's clearance before it writes the
// rule, so a watch never names anything they can't read.

import { useState, type FormEvent } from "react";
import { manager, type Me, type QueryArgs } from "../api";
import { label, typeLabel, typePlural } from "../format";
import { t } from "../i18n";
import { describe } from "../load";
import { Button, Checkbox, Dialog, Field, Segmented, Select, TextInput } from "../ui";

/** What can be watched: a record, a set of one type, or a number of an analysis. */
export type Watched =
  | { kind: "record"; object: string }
  | { kind: "set"; type: string; objects?: string[]; query?: QueryArgs }
  | {
      kind: "number";
      measure: string;
      /** The analysis's own conditions, as a list's filter. */
      filter?: string;
      /** Its breakdown, watched group by group, unless `group` picks one of them. */
      by?: string;
      group?: unknown;
      /** The group, as the analysis shows it. */
      groupWords?: string;
      /** The number as it is now, to start the line from. */
      now?: number | null;
      unit?: string;
      /** The date that places each record in time, and how many days back the analysis's period covers. */
      datedBy?: string;
      days?: number;
    };

type Line = "changes" | "above" | "below";

const idOf = (object: string) => object.slice(object.indexOf("/") + 1);

/** The values of a type a record can be watched by: those that hold one value, as the person may read them. */
function watchable(me: Me, type: string) {
  const t = me.catalog.types.find((x) => x.name === type);
  return (t?.members ?? []).filter((m) => (m.kind === "property" && !["list", "text"].includes(m.type ?? "")) || (m.kind === "function" && !["list"].includes(m.returns ?? "")));
}

const numeric = (kind?: string) => ["integer", "decimal", "money"].includes(kind ?? "");

/** A number someone typed, or nothing if it isn't one. */
function parsed(text: string): number | undefined {
  const n = Number(text.replace(/,/g, "").trim());
  return text.trim() && Number.isFinite(n) ? n : undefined;
}

export function WatchDialog({ me, watched, onClose }: { me: Me; watched: Watched; onClose: () => void }) {
  const type = watched.kind === "record" ? watched.object.slice(0, watched.object.indexOf("/")) : watched.kind === "set" ? watched.type : watched.measure.split(".")[0];
  const values = watched.kind === "record" ? watchable(me, type) : [];
  // A number over a set is over its conditions, so records picked one by one are watched each on their own.
  const metrics = watched.kind === "set" && watched.objects?.length ? [] : (me.catalog.types.find((t) => t.name === type)?.members ?? []).filter((m) => m.kind === "metric" && numeric(m.returns));
  // A value that holds one plain value first, since it can be watched for changes, and money only for a line.
  const [value, setValue] = useState(values.find((v) => (v.type ?? v.returns) !== "money")?.name ?? values[0]?.name ?? "");
  const [line, setLine] = useState<Line>(watched.kind === "record" && (values.find((v) => v.name === value)?.type ?? "") !== "money" ? "changes" : "above");
  const [at, setAt] = useState(watched.kind === "number" && watched.now != null ? String(Math.round(watched.now)) : "");
  // A set is watched record by record, or by a number over it.
  const [over, setOver] = useState<"each" | string>("each");
  const [recent, setRecent] = useState(watched.kind === "number" && !!watched.datedBy && !!watched.days);
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string>();
  const [drafted, setDrafted] = useState<string>();

  const picked = values.find((v) => v.name === value);
  const pickedNumeric = numeric(picked?.type ?? picked?.returns);
  const byHand = watched.kind === "set" && watched.query && !watched.objects?.length && (watched.query.via || watched.query.text || watched.query.flagged);
  const lineNeeded = watched.kind === "number" || (watched.kind === "record" && line !== "changes") || (watched.kind === "set" && over !== "each");
  const ready = !busy && !byHand && (!lineNeeded || parsed(at) !== undefined) && (watched.kind !== "record" || !!value);

  const body = (): Record<string, unknown> => {
    const n = parsed(at);
    const crossing = line === "below" ? { below: n } : { above: n };
    if (watched.kind === "record") return { about: "record", object: watched.object, value, ...(line === "changes" ? { changes: true } : crossing) };
    if (watched.kind === "set") {
      const filter = watched.query?.filter || undefined;
      const ids = watched.objects?.map(idOf) ?? watched.query?.ids;
      if (over === "each") return { about: "set", type, filter, ids };
      // A number over the set, worked out over its conditions.
      return { about: "number", measure: `${type}.${over}`, filter, ...crossing };
    }
    return {
      about: "number",
      measure: watched.measure,
      filter: watched.filter || undefined,
      by: watched.by,
      group: watched.group,
      ...crossing,
      ...(recent && watched.datedBy && watched.days ? { within_days: watched.days, dated_by: watched.datedBy } : {}),
    };
  };

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    setBusy(true);
    setProblem(undefined);
    try {
      const started = await manager.watch(body());
      setDrafted(started.watch?.said ?? t("Drafted."));
    } catch (error) {
      setProblem(describe(error));
    } finally {
      setBusy(false);
    }
  };

  const what =
    watched.kind === "record"
      ? t("This {name}", { name: typeLabel(type).toLowerCase() })
      : watched.kind === "set"
        ? watched.objects?.length
          ? t("These {n} {name}", { n: watched.objects.length, name: typePlural(type).toLowerCase() })
          : t("This list of {name}", { name: typePlural(type).toLowerCase() })
        : `${label(watched.measure.split(".")[1])}${watched.groupWords ? `, ${watched.groupWords}` : watched.by ? `, ${t("by {name}", { name: label(watched.by.split(".").pop() ?? watched.by).toLowerCase() })}` : ""}`;

  if (drafted) {
    return (
      <Dialog open onOpenChange={(o) => (o ? null : onClose())} title={t("Watch drafted")} description={t("Goes to Build for review.")}>
        <div className="ui-form">
          <p className="small" data-said>{drafted}</p>
          <div className="ui-actions push-end">
            <Button variant="primary" onClick={onClose}>{t("Done")}</Button>
          </div>
        </div>
      </Dialog>
    );
  }

  const lines = [
    ...(watched.kind === "record" && !pickedNumeric ? [] : [{ value: "above" as const, label: t("Goes above") }, { value: "below" as const, label: t("Goes below") }]),
  ];
  return (
    <Dialog open onOpenChange={(o) => (o ? null : onClose())} title={t("Watch")}>
      <form className="ui-form" onSubmit={submit}>
        <p className="small strong">{what}</p>
        {byHand ? <p className="soft small">{t("Lists found by words, signals or links can't be watched. Filter by values or pick records.")}</p> : null}
        {watched.kind === "record" ? (
          <>
            <Field label={t("Value")}>
              <Select
                value={value}
                onChange={(v) => {
                  setValue(v);
                  const m = values.find((x) => x.name === v);
                  if (!numeric(m?.type ?? m?.returns)) setLine("changes");
                }}
                options={values.map((m) => ({ value: m.name, label: label(m.name), hint: m.unit }))}
              />
            </Field>
            <Field label={t("Tell me when it")}>
              <Segmented aria-label={t("Tell me when it")} value={line} onChange={setLine} options={[{ value: "changes" as const, label: t("Changes#verb") }, ...lines]} />
            </Field>
          </>
        ) : null}
        {watched.kind === "set" && !byHand ? (
          <Field label={t("Tell me about")}>
            <Select
              value={over}
              onChange={setOver}
              options={[{ value: "each", label: t("Each record") }, ...metrics.map((m) => ({ value: m.name, label: t("Its {name}", { name: label(m.name).toLowerCase() }), hint: m.unit }))]}
            />
          </Field>
        ) : null}
        {watched.kind === "number" || (watched.kind === "set" && over !== "each") ? (
          <Field label={t("Tell me when it")}>
            <Segmented aria-label={t("Tell me when it")} value={line === "changes" ? "above" : line} onChange={setLine} options={[{ value: "above" as const, label: t("Goes above") }, { value: "below" as const, label: t("Goes below") }]} />
          </Field>
        ) : null}
        {lineNeeded ? (
          <Field label={t("Line#threshold")} hint={watched.kind === "number" && watched.unit ? watched.unit : undefined}>
            <TextInput inputMode="decimal" value={at} onChange={(e) => setAt(e.target.value)} aria-label={t("Line#threshold")} />
          </Field>
        ) : null}
        {watched.kind === "number" && watched.datedBy && watched.days ? (
          <Checkbox checked={recent} onChange={setRecent} label={t("Only the last {n} days", { n: watched.days })} hint={t("By {name}", { name: label(watched.datedBy).toLowerCase() })} />
        ) : null}
        <div className="ui-actions push-end">
          <Button onClick={onClose}>{t("Cancel")}</Button>
          <Button type="submit" variant="primary" disabled={!ready}>{t("Watch")}</Button>
        </div>
        {problem ? <p className="problem">{problem}</p> : null}
      </form>
    </Dialog>
  );
}
