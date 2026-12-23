// A dossier's open signals and the form for raising one, and the control that sets it to a date.

import { Fragment, useState, type FormEvent } from "react";
import { IconChevronDown, IconHistory } from "@tabler/icons-react";
import { tool } from "../api";
import { describe } from "../load";
import { navigate } from "../router";
import { formatStamp, typeLabel } from "../format";
import { t } from "../i18n";
import { RecordTitle, SheetLink, Value } from "../components/Value";
import { signalText } from "../components/Sheet";
import { Button, Field, Popover, Select, TextInput } from "../ui";
import type { PathStep, ShownFlag } from "./Record";

/** A record's open signals, and the form for raising one by hand, which the moves row opens. */
export function Signals({ object, signals, onChanged, canClose, raising, setRaising }: {
  object: string;
  signals: ShownFlag[];
  onChanged: () => void;
  canClose: boolean;
  raising: boolean;
  setRaising: (raising: boolean) => void;
}) {
  const [severity, setSeverity] = useState("medium");
  const [message, setMessage] = useState("");
  const [problem, setProblem] = useState<string>();
  const act = async (name: string, args: Record<string, unknown>) => {
    setProblem(undefined);
    try {
      await tool(name, args);
      onChanged();
      return true;
    } catch (error) {
      setProblem(describe(error));
      return false;
    }
  };
  const raise = async (event: FormEvent) => {
    event.preventDefault();
    if (!message.trim()) {
      setProblem(t("Enter a reason."));
      return;
    }
    if (await act("flag", { object, severity, message: message.trim() })) {
      setRaising(false);
      setMessage("");
    }
  };
  if (signals.length === 0 && !raising && !problem) return null;
  return (
    <div className="dossier-signals section" aria-label={t("Open signals")}>
      {signals.map((f, i) => (
        <div key={f.id ?? `${f.rule}-${i}`} className={`signal${f.severity === "low" ? " info" : ""}`} title={f.meaning}>
          <span className="grow">
            {signalText(f)}
            {f.message ? <> · <Value value={f.message} /></> : null}
            {f.path && f.path.length > 1 ? <SignalPath path={f.path} /> : null}
          </span>
          {canClose && f.id !== undefined && f.kind !== "rule" ? <Button size="s" onClick={() => act("close_flag", { id: f.id })}>{t("Close")}</Button> : null}
        </div>
      ))}
      {raising ? (
        <form className="action-form ui-form" onSubmit={raise}>
          <Field label={t("Reason")}>
            <TextInput autoFocus value={message} onChange={(e) => setMessage(e.target.value)} />
          </Field>
          <Field label={t("Severity")}>
            <Select value={severity} onChange={setSeverity} options={[{ value: "low", label: t("Low") }, { value: "medium", label: t("Medium") }, { value: "high", label: t("High") }]} />
          </Field>
          <div className="form-actions">
            <Button variant="primary" type="submit">{t("Raise a signal")}</Button>
            <Button onClick={() => setRaising(false)}>{t("Cancel")}</Button>
          </div>
        </form>
      ) : null}
      {problem ? <p className="problem">{problem}</p> : null}
    </div>
  );
}

/** The path that explains a rule's signal, record by record, each a link to it by its type and title. Who may read the
 * path sees the signal, so every record on it is one they may read. */
function SignalPath({ path }: { path: PathStep[] }) {
  return (
    <span className="signal-path meta" data-path={path.length}>
      {t(" · through ")}
      {path.slice(1).map((step, i) => (
        <Fragment key={step.object}>
          {i > 0 ? " → " : ""}
          <SheetLink object={step.object} data-step={step.object}>
            {typeLabel(step.object.slice(0, step.object.indexOf("/"))).toLowerCase()} <RecordTitle object={step.object} />
          </SheetLink>
        </Fragment>
      ))}
    </span>
  );
}

/** Sets the dossier to a date, or back to now, as `?as_of=` in its address. */
export function AsOf({ asOf, shown }: { asOf?: string; shown?: string }) {
  const [open, setOpen] = useState(false);
  const [day, setDay] = useState("");
  const today = localDay(new Date());
  const go = (at: string | undefined) => {
    const search = new URLSearchParams(window.location.search);
    if (at) search.set("as_of", at);
    else search.delete("as_of");
    const rest = search.toString();
    setOpen(false);
    navigate(`${window.location.pathname}${rest ? `?${rest}` : ""}`);
  };
  const show = (event: FormEvent) => {
    event.preventDefault();
    if (!day) return;
    // The end of the chosen day where the reader is, or now if that's today.
    const end = new Date(`${day}T23:59:59.999`);
    go((end.getTime() > Date.now() ? new Date() : end).toISOString());
  };
  const shownAs = asOf ? t("As of {when}", { when: shown ? formatStamp(shown) : t("a date") }) : t("As of now");
  return (
    <Popover
      open={open}
      onOpenChange={setOpen}
      align="end"
      width={280}
      trigger={
        <Button className="dossier-asof" icon={<IconHistory size={16} aria-hidden="true" />} aria-label={t("{name}: see it as it stood on a date", { name: shownAs })}>
          {shownAs}
          <IconChevronDown size={14} aria-hidden="true" />
        </Button>
      }
    >
      <form className="ui-form" onSubmit={show}>
        <Field label={t("As of")}>
          <TextInput type="date" max={today} value={day} onChange={(e) => setDay(e.target.value)} />
        </Field>
        <div className="form-actions">
          <Button variant="primary" type="submit" disabled={!day}>{t("Show")}</Button>
          {asOf ? <Button onClick={() => go(undefined)}>{t("Back to now")}</Button> : null}
        </div>
      </form>
    </Popover>
  );
}

/** A day as an input of type date writes it, where the reader is. */
function localDay(at: Date): string {
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${at.getFullYear()}-${pad(at.getMonth() + 1)}-${pad(at.getDate())}`;
}
