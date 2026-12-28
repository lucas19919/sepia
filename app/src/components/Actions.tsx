// Running an action. Sepia prepares it first, so the person sees when it's the right thing to do and the values to read
// before deciding, then gives parameters and a reason. Nothing changes until they say so.

import { Fragment, useId, useState, type FormEvent } from "react";
import { tool, type TypeAction } from "../api";
import { describe, useLoad, useTry } from "../load";
import { label } from "../format";
import { columnLabel } from "../listquery";
import { t } from "../i18n";
import { Button, Combobox, Field, Segmented, Select, TextArea, TextInput, type Option } from "../ui";
import { Value } from "./Value";
import { DraftGrids, draftChanges, saveDrafts, useDraftGrids } from "./PartGrid";

type Param = { name?: string; type: string; meaning: string; required?: boolean; values?: string[]; unit?: string | null; of?: string | null; now?: unknown };

export type ActionInfo = { action: string; meaning: string; use_when: string; allowed_now: unknown; eyes: number; in_progress?: unknown };

/** What happened when an action was run, as the person reads it. */
export function outcomeText(state: string): string {
  if (state === "done") return t("Done.");
  if (state === "waiting") return t("Waiting for approval.");
  if (state === "pending") return t("Sent.");
  return label(state);
}

export function eyesText(eyes: number): string {
  if (eyes === 0) return t("Immediate");
  if (eyes === 2) return t("1 approval");
  return t("2 approvals");
}

/** A value typed into a form, as the API wants it. Empty means not given. */
export function givenValue(param: Pick<Param, "type">, raw: string, currency: string): unknown {
  if (raw.trim() === "") return undefined;
  switch (param.type) {
    case "integer":
      return Number.parseInt(raw, 10);
    case "decimal":
      return Number(raw);
    case "money":
      return { amount: Number(raw), currency: currency.trim().toUpperCase() };
    case "boolean":
      return raw === "true";
    case "timestamp":
      return new Date(raw).toISOString();
    default:
      return raw;
  }
}

/** Past this many values, a list is searched rather than scrolled. */
const LONG_LIST = 12;

/** The control for one parameter, by its kind. It sits inside a `Field`, which names it. The value is always the text
 *  the form holds: "" for not given, "true" or "false" for a yes or no. */
export function ParamInput({ param, value, currency, onChange, onCurrency }: {
  param: Param;
  value: string;
  currency: string;
  onChange: (v: string) => void;
  onCurrency: (v: string) => void;
}) {
  const currencyId = useId();
  const optional = param.required === false;
  if (param.values && param.values.length > 0) {
    const options: Option[] = [
      optional ? { value: "", label: t("None") } : { value: "", label: <span className="ui-placeholder">{t("Choose one")}</span>, disabled: true },
      ...param.values.map((v) => ({ value: v, label: v.replace(/_/g, " ") })),
    ];
    return param.values.length > LONG_LIST
      ? <Combobox value={value} onChange={onChange} options={options} placeholder={t("Choose one")} />
      : <Select value={value} onChange={onChange} options={options} />;
  }
  const typed = (e: { target: { value: string } }) => onChange(e.target.value);
  switch (param.type) {
    case "boolean": {
      // An optional yes or no can also be left unset, which the form holds as "".
      const unset = "unset";
      return (
        <Segmented
          aria-label={label(param.name ?? "")}
          value={value === "" ? (optional ? unset : "") : value}
          onChange={(v) => onChange(v === unset ? "" : v)}
          options={[{ value: "true", label: t("Yes") }, { value: "false", label: t("No") }, ...(optional ? [{ value: unset, label: t("Not set") }] : [])]}
        />
      );
    }
    case "date":
      return <TextInput type="date" value={value} onChange={typed} />;
    case "timestamp":
      return <TextInput type="datetime-local" value={value} onChange={typed} />;
    case "integer":
    case "decimal":
      return <TextInput type="number" step={param.type === "integer" ? 1 : "any"} value={value} onChange={typed} />;
    case "money":
      return (
        <div className="money-input">
          <TextInput className="grow" type="number" step="0.01" value={value} onChange={typed} />
          <TextInput id={currencyId} className="money-currency" value={currency} onChange={(e) => onCurrency(e.target.value)} placeholder="EUR" maxLength={3} aria-label={t("Currency")} />
        </div>
      );
    case "text":
      return <TextArea rows={3} value={value} onChange={typed} />;
    default:
      return <TextInput value={value} onChange={typed} placeholder={param.of ? `${param.of}/id` : undefined} />;
  }
}

type Change = (change: (all: Record<string, string>) => Record<string, string>) => void;

/** Reads a chosen browser file into base64 (capped at 25 MB) and fills name/mime_type alongside content_base64. */
function FileUploadInput({
  value,
  onPicked,
}: {
  value: string;
  onPicked: (file: { name: string; mime: string; base64: string } | null, error?: string) => void;
}) {
  const [pickedName, setPickedName] = useState<string>();
  const [err, setErr] = useState<string>();
  const MAX_BYTES = 25 * 1024 * 1024;
  return (
    <div>
      <input
        type="file"
        onChange={(e) => {
          const file = e.target.files?.[0];
          if (!file) {
            setPickedName(undefined);
            setErr(undefined);
            onPicked(null);
            return;
          }
          if (file.size > MAX_BYTES) {
            const msg = t("Files must be 25 MB or smaller.");
            setErr(msg);
            onPicked(null, msg);
            return;
          }
          setErr(undefined);
          const reader = new FileReader();
          reader.onload = () => {
            const raw = typeof reader.result === "string" ? reader.result : "";
            const comma = raw.indexOf(",");
            const base64 = comma >= 0 ? raw.slice(comma + 1) : raw;
            setPickedName(file.name);
            onPicked({ name: file.name, mime: file.type || "application/octet-stream", base64 });
          };
          reader.onerror = () => {
            const msg = t("That file couldn't be read.");
            setErr(msg);
            onPicked(null, msg);
          };
          reader.readAsDataURL(file);
        }}
      />
      {pickedName ? <span className="meta">{pickedName}</span> : value ? <span className="meta">{t("File ready")}</span> : null}
      {err ? <span className="problem meta">{err}</span> : null}
    </div>
  );
}

/** One labelled field per parameter. */
function ParamFields({ params, values, currencies, setValues, setCurrencies }: {
  params: (Param & { name: string })[];
  values: Record<string, string>;
  currencies: Record<string, string>;
  setValues: Change;
  setCurrencies: Change;
}) {
  const hasFile = params.some((p) => p.name === "content_base64");
  const hasName = params.some((p) => p.name === "name");
  const hasMime = params.some((p) => p.name === "mime_type");
  return (
    <>
      {params.map((param) => {
        if (hasFile && param.name === "mime_type") return null;
        if (param.name === "content_base64") {
          return (
            <Field key={param.name} label={t("File")} hint={param.meaning || undefined}>
              <FileUploadInput
                value={values[param.name] ?? ""}
                onPicked={(picked) => {
                  setValues((all) => {
                    const next: Record<string, string> = { ...all, content_base64: picked?.base64 ?? "" };
                    if (picked && hasName && !all.name) next.name = picked.name;
                    if (picked && hasMime) next.mime_type = picked.mime;
                    return next;
                  });
                }}
              />
            </Field>
          );
        }
        return (
          <Field key={param.name} label={param.required === false ? t("{name} (optional)", { name: label(param.name) }) : label(param.name)} hint={param.meaning || undefined}>
            <ParamInput
              param={param}
              value={values[param.name] ?? ""}
              currency={currencies[param.name] ?? ""}
              onChange={(v) => setValues((all) => ({ ...all, [param.name]: v }))}
              onCurrency={(v) => setCurrencies((all) => ({ ...all, [param.name]: v }))}
            />
          </Field>
        );
      })}
    </>
  );
}

/** A value from Sepia, as a form field holds it. */
function asField(value: unknown): { value: string; currency?: string } {
  if (value === null || value === undefined) return { value: "" };
  if (typeof value === "object" && "amount" in value && "currency" in value) {
    const money = value as { amount: unknown; currency: unknown };
    return { value: String(money.amount), currency: String(money.currency) };
  }
  return { value: String(value) };
}

/** The form for one action on one record, or, with `type` in place of `object`, for an action that makes a record of
 *  that type. A parameter named for one of the record's properties starts at its value now, as an edit does. A type
 *  with parts has their grids here too: the rows typed in are saved on the record once it's made, in order,
 *  each by its own action, and the first that's refused stops the rest, with the record kept with what was saved. */
export function ActionForm({ object, type, action, onDone, onCancel, runFor, initialParams, initialReason }: {
  object?: string;
  type?: string;
  action: string;
  onDone: (outcome: string) => void;
  onCancel: () => void;
  runFor?: (args: { params: Record<string, unknown>; reason: string }) => Promise<string>;
  /** What the copilot suggested, for the person to check and change. */
  initialParams?: Record<string, unknown>;
  initialReason?: string;
}) {
  const prepared = useLoad<{ use_when: string; context: Record<string, unknown>; params: Record<string, Param>; eyes: number; allowed_now: unknown }>(
    () => tool("prepare_action", object ? { object, action } : { type, action }),
    [object, type, action],
    undefined,
    // Its fields start at the record's values now, so they're never started from an older answer.
    { fresh: true },
  );
  const [started, setStarted] = useState(false);
  const [values, setValues] = useState<Record<string, string>>(() =>
    Object.fromEntries(Object.entries(initialParams ?? {}).map(([name, value]) => [name, asField(value).value])),
  );
  const [currencies, setCurrencies] = useState<Record<string, string>>(() =>
    Object.fromEntries(Object.entries(initialParams ?? {}).flatMap(([name, value]) => (asField(value).currency ? [[name, asField(value).currency as string]] : []))),
  );
  const [reason, setReason] = useState(initialReason ?? "");
  const { busy, problem, setProblem, attempt } = useTry();
  // One attempt, one key, so pressing twice can't run it twice.
  const [key] = useState(() => crypto.randomUUID());
  // The grids of what it makes, and the record once it's made, so pressing again adds only the rows not saved yet.
  const [drafts, setDrafts] = useDraftGrids(object || runFor ? undefined : type);
  const [made, setMade] = useState<string>();
  const [progress, setProgress] = useState<string>();

  if (prepared.problem) return <div className="action-form"><p className="problem">{prepared.problem}</p></div>;
  const p = prepared.data;
  if (!p) return <div className="action-form quiet">{t("Preparing…")}</div>;
  const params = Object.entries(p.params ?? {}).map(([name, param]) => ({ ...param, name }));
  // What the record holds that this depends on. One that's empty says nothing here.
  const facts = Object.entries(p.context ?? {}).filter(([, value]) => value !== null && value !== undefined && value !== "");
  // Once it's prepared, each field nobody suggested a value for starts at the record's value now, where there is one.
  if (!started) {
    const now = params.filter((param) => param.now !== undefined && param.now !== null && !(param.name in values));
    if (now.length > 0) {
      setValues((all) => ({ ...Object.fromEntries(now.map((param) => [param.name, asField(param.now).value])), ...all }));
      setCurrencies((all) => ({ ...Object.fromEntries(now.flatMap((param) => (asField(param.now).currency ? [[param.name, asField(param.now).currency as string]] : []))), ...all }));
    }
    setStarted(true);
  }

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (!reason.trim()) {
      setProblem(t("Reason is required."));
      return;
    }
    const collected: Record<string, unknown> = {};
    for (const param of params) {
      const value = givenValue(param, values[param.name] ?? "", currencies[param.name] ?? "");
      if (value === undefined && param.required !== false) {
        setProblem(t("Fill in {name}.", { name: label(param.name).toLowerCase() }));
        return;
      }
      if (param.type === "money" && value !== undefined && !/^[A-Z]{3}$/.test((value as { currency: string }).currency)) {
        setProblem(t("Use a 3-letter currency code (e.g. EUR)."));
        return;
      }
      if (value !== undefined) collected[param.name] = value;
    }
    await attempt(async () => {
      if (runFor) {
        onDone(await runFor({ params: collected, reason: reason.trim() }));
        return;
      }
      const rows = draftChanges(drafts);
      let outcome = "done";
      let record = made;
      if (!record) {
        setProgress(rows.length ? t("Making it…") : undefined);
        const ran = (await tool("run_action", { ...(object ? { object } : { type }), action, params: collected, reason: reason.trim(), key })) as { state: string; changed?: { object?: string; created?: boolean }[] };
        outcome = ran.state;
        record = ran.changed?.find((c) => c.created && c.object?.startsWith(`${type}/`))?.object;
      }
      if (rows.length && record && outcome === "done") {
        setMade(record);
        if (!(await saveDrafts(record, drafts, setDrafts, setProgress))) return;
      } else if (rows.length) {
        // Made, but not yet: its rows can only be added once it's there.
        setProgress(undefined);
        onDone(outcome === "done" ? t("Made, without its rows.") : t("Waiting for approval. Add its rows once it's made."));
        return;
      }
      setProgress(undefined);
      onDone(outcome);
    });
  };

  return (
    <form className="action-form ui-form" onSubmit={submit}>
      <p className="soft small mt-0 mb-0">{p.use_when}</p>
      {facts.length ? (
        <div className="pairs">
          {facts.map(([name, value]) => (
            <Fragment key={name}>
              <div className="label">{columnLabel(name)}</div>
              <div><Value value={value} /></div>
            </Fragment>
          ))}
        </div>
      ) : null}
      {made ? null : <ParamFields params={params} values={values} currencies={currencies} setValues={setValues} setCurrencies={setCurrencies} />}
      <DraftGrids drafts={drafts} setDrafts={setDrafts} />
      {made ? null : (
        <Field label={t("Reason")}>
          <TextInput value={reason} onChange={(e) => setReason(e.target.value)} />
        </Field>
      )}
      {problem ? <p className="problem mb-0" role="alert">{problem}</p> : null}
      <div className="btn-row">
        {progress ? <span className="grow small soft" role="status" data-progress>{progress}</span> : <span className="grow meta">{eyesText(p.eyes)}</span>}
        <Button onClick={made ? () => onDone("done") : onCancel}>{made ? t("Close") : t("Cancel")}</Button>
        <Button variant="primary" type="submit" disabled={busy} data-create>{busy ? t("Working…") : made ? t("Add the rest") : p.eyes > 0 ? t("Propose") : t("Execute")}</Button>
      </div>
    </form>
  );
}

type Outcome = { object: string; state?: string; problem?: string };

/** One action on many records. Each runs on its own, with its own key, and the guard checks each one, so one that
 *  isn't allowed doesn't stop the rest. */
export function BulkActionForm({ objects, action, onDone, onCancel, onBusy, plain }: {
  objects: string[];
  action: TypeAction;
  onDone: () => void;
  onCancel: () => void;
  /** Told when the action starts running on the records and when it's finished with them all. */
  onBusy?: (busy: boolean) => void;
  /** Only the fields and the button, in a dialog that already says the action. */
  plain?: boolean;
}) {
  const [values, setValues] = useState<Record<string, string>>({});
  const [currencies, setCurrencies] = useState<Record<string, string>>({});
  const [reason, setReason] = useState("");
  const [problem, setProblem] = useState<string>();
  const [outcomes, setOutcomes] = useState<Outcome[]>();
  const [busy, setBusy] = useState(false);
  const [batch] = useState(() => crypto.randomUUID());

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (!reason.trim()) {
      setProblem(t("Reason is required."));
      return;
    }
    const collected: Record<string, unknown> = {};
    for (const param of action.params) {
      const value = givenValue(param, values[param.name] ?? "", currencies[param.name] ?? "");
      if (value === undefined && param.required !== false) {
        setProblem(t("Fill in {name}.", { name: label(param.name).toLowerCase() }));
        return;
      }
      if (value !== undefined) collected[param.name] = value;
    }
    setBusy(true);
    onBusy?.(true);
    setProblem(undefined);
    const done: Outcome[] = [];
    for (const object of objects) {
      try {
        const run = await tool("run_action", { object, action: action.name, params: collected, reason: reason.trim(), key: `${batch}:${object}` });
        done.push({ object, state: run.state });
      } catch (error) {
        done.push({ object, problem: describe(error) });
      }
      setOutcomes([...done]);
    }
    setBusy(false);
    onBusy?.(false);
    onDone();
  };

  const counted = (state: string) => outcomes?.filter((o) => o.state === state).length ?? 0;
  const refused = outcomes?.filter((o) => o.problem) ?? [];
  const one = objects.length === 1;
  return (
    <form className={plain ? "ui-form" : "action-form bulk ui-form mt-3"} onSubmit={submit}>
      {plain ? null : <div>
        <div className="small strong">{one ? t("{action}, on one record", { action: label(action.name) }) : t("{action}, on {n} records", { action: label(action.name), n: objects.length })}</div>
        <p className="soft small mt-1 mb-0">{action.use_when} <span className="quiet">{eyesText(action.eyes)}.</span></p>
      </div>}
      <ParamFields params={action.params} values={values} currencies={currencies} setValues={setValues} setCurrencies={setCurrencies} />
      <Field label={t("Reason")}>
        <TextInput value={reason} onChange={(e) => setReason(e.target.value)} autoFocus={plain && action.params.length === 0} />
      </Field>
      {problem ? <p className="problem mb-0" role="alert">{problem}</p> : null}
      {outcomes ? (
        <p className="soft small mb-0" role="status">
          {[["done", t("done")], ["waiting", t("waiting for approval")], ["pending", t("sent")]].filter(([s]) => counted(s) > 0).map(([s, text]) => `${counted(s)} ${text}`).join(", ")}
          {refused.length > 0 ? `${outcomes.length > refused.length ? ", " : ""}${t("{n} refused: {problem}", { n: refused.length, problem: refused[0].problem ?? "" })}` : ""}
        </p>
      ) : null}
      <div className="btn-row push-end">
        <Button onClick={onCancel} disabled={busy}>{outcomes ? t("Close") : t("Cancel")}</Button>
        {!outcomes ? <Button variant="primary" type="submit" disabled={busy}>{busy ? t("Working…") : plain ? (action.eyes > 0 ? t("Propose") : label(action.name)) : one ? (action.eyes > 0 ? t("Propose") : t("Execute")) : action.eyes > 0 ? t("Propose all") : t("Execute all")}</Button> : null}
      </div>
    </form>
  );
}
