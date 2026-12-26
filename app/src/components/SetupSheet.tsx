// One setup's sheet: its steps, the fields it asks for, sealed once given, and its choices, with the help beside it.

import { Fragment, useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { IconArrowUp, IconCheck, IconCopy, IconExternalLink, IconSparkles, IconX } from "@tabler/icons-react";
import { SignedOut, setups } from "../api";
import { levelName } from "../format";
import { openCopilot } from "../copilot";
import { describe, useLoad } from "../load";
import { navigate } from "../router";
import { Button, Checkbox, Field, Segmented, Select, TextInput, useToast } from "../ui";
import { HeldReplies, localHour, mail, type MailRead } from "./MailSettings";
import { t } from "../i18n";
import { DockedSheet, DockFull } from "./Dock";
import { type Given, type SetupsRead, type Where, type Step, type Choice, type Spec, nameOf, shortOf, shortModel, fill, Mark, callbackOf, pathFor } from "./SetupSpecs";

type Ceiling = { level: string; compartments: string[] };

function CeilingChoice({ label, value, onChange, levels, compartments }: { label: string; value: Ceiling; onChange: (c: Ceiling) => void; levels: string[]; compartments: string[] }) {
  return (
    <div className="setup-ceiling">
      <Select className="setup-level" value={value.level} onChange={(level) => onChange({ ...value, level })} options={levels.map((l) => ({ value: l, label: t("Up to {level}", { level: levelName(l) }) }))} aria-label={t("{label}: level", { label })} />
      {compartments.map((c) => (
        <label key={c} className="setup-pick">
          <input type="checkbox" checked={value.compartments.includes(c)} onChange={() => onChange({ ...value, compartments: value.compartments.includes(c) ? value.compartments.filter((x) => x !== c) : [...value.compartments, c] })} />
          {c}
        </label>
      ))}
    </div>
  );
}

export function CopyField({ value, label }: { value: string; label: string }) {
  const toast = useToast();
  return (
    <>
      <p className="setup-copy-label">{label}</p>
      <div className="setup-copy">
        <TextInput className="grow mono" readOnly value={value} aria-label={label} onFocus={(e) => e.target.select()} />
        <Button icon={<IconCopy size={14} aria-hidden="true" />} onClick={() => void navigator.clipboard?.writeText(value).then(() => toast({ text: t("Copied.") }), () => undefined)}>{t("Copy")}</Button>
      </div>
    </>
  );
}

/** Ask: the setup's own questions and answers, and a box that asks the copilot about it. */
export function AskPanel({ spec, help }: { spec: Spec; help: [string, string][] }) {
  const [question, setQuestion] = useState("");
  const send = () => {
    if (!question.trim()) return;
    openCopilot({ ask: t("About setting up {name} in Settings: {question}", { name: nameOf(spec), question: question.trim() }), about: null, fresh: true });
    setQuestion("");
  };
  return (
    <div className="setup-ask" data-ask={spec.id}>
      {help.map(([q, a]) => (
        <div key={q}>
          <p className="setup-ask-q">{t(q)}</p>
          <p className="setup-ask-a">{t(a)}</p>
        </div>
      ))}
      <form className="input-wrap" onSubmit={(e) => { e.preventDefault(); send(); }}>
        <IconSparkles size={16} aria-hidden="true" />
        <input value={question} onChange={(e) => setQuestion(e.target.value)} placeholder={t("Ask about {name}", { name: nameOf(spec) })} aria-label={t("Ask about {name}", { name: nameOf(spec) })} />
        <Button type="submit" variant="ghost" icon={<IconArrowUp size={14} />} label={t("Ask the copilot")} disabled={!question.trim()} />
      </form>
    </div>
  );
}

/** The sheet's frame: the setup's mark, Ask, close. Escape closes it, from the moment it shows: the key is listened for
 * before the sheet is drawn, so an Escape pressed as it appears isn't missed. */
export function Frame({ spec, where, asking, onAsk, children, label }: { spec: Spec; where: Where; asking: boolean; onAsk: () => void; children: ReactNode; label: string }) {
  const panel = useRef<HTMLElement>(null);
  useLayoutEffect(() => {
    panel.current?.querySelector<HTMLElement>("input:not([readonly]), button.primary")?.focus({ preventScroll: true });
    const key = (event: KeyboardEvent) => {
      if (event.key === "Escape" && !event.defaultPrevented && !document.querySelector("[role=menu], .ui-dialog, .panel")) navigate(pathFor(where));
    };
    document.addEventListener("keydown", key);
    return () => document.removeEventListener("keydown", key);
  }, [where]);
  return (
    <DockedSheet ref={panel} className="sheet connect-sheet setup-sheet" aria-label={label} data-setup-sheet={spec.id}>
      <div className="sheet-head setup-sheet-head">
        <Mark spec={spec} />
        <span className="grow" />
        <Button variant="ghost" icon={<IconSparkles size={16} aria-hidden="true" />} aria-pressed={asking} onClick={onAsk}>{t("Ask")}</Button>
        <DockFull />
        <Button variant="ghost" icon={<IconX size={16} />} label={t("Close")} onClick={() => navigate(pathFor(where))} />
      </div>
      {children}
    </DockedSheet>
  );
}

type Checked = Record<string, any>;

/** The sheet for one setup: its manage view once it's on, and otherwise its steps. */
export function SetupSheet({ spec, read, onChanged, onSignedOut }: { spec: Spec; read: SetupsRead; onChanged: () => void; onSignedOut?: () => void }) {
  const toast = useToast();
  const origin = window.location.origin;
  const chat = read.chats.find((c) => c.id === spec.id);
  const signIn = spec.where === "access" && read.sign_in?.provider === spec.id ? read.sign_in : null;
  const box = spec.id === "mailbox" ? read.mailbox : null;
  const sink = spec.id === "siem" ? read.siem : null;
  const isOn = Boolean(chat?.on || signIn || box?.login.set || sink?.on);
  const given: Record<string, Given> = chat?.given ?? (signIn ? { secret: signIn.secret } : box ? { password: box.login.from ?? null } : sink ? sink.given : {});
  const [manage, setManage] = useState(isOn);
  const [asking, setAsking] = useState(false);
  const [sorting, setSorting] = useState(false);
  const [opened, setOpened] = useState<Record<number, boolean>>(() => (isOn ? Object.fromEntries(spec.steps.map((s, i) => [i, s.t === "open" || s.t === "download"])) : {}));
  const [values, setValues] = useState<Record<string, string>>(() => Object.fromEntries(spec.steps.flatMap((s) => (s.t === "paste" ? s.fields.filter((f) => f.value).map((f) => [f.name, f.value!]) : []))));
  const [checked, setChecked] = useState<Checked>();
  const [address, setAddress] = useState<{ line: string; address: string }>();
  const [typedAddress, setTypedAddress] = useState("");
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string>();
  const [ceiling, setCeiling] = useState<Ceiling>({ level: read.levels[0] ?? "", compartments: [] });
  const [places, setPlaces] = useState<Set<string>>(new Set());
  const [model, setModel] = useState("");
  const [does, setDoes] = useState<string>();
  const [digest, setDigest] = useState("7");
  const [approve, setApprove] = useState(false);
  const [finished, setFinished] = useState<string>();
  const local = /^(localhost|127\.|\[::1\])/.test(window.location.hostname);

  const fail = (error: unknown) => {
    if (error instanceof SignedOut) onSignedOut?.();
    setProblem(describe(error));
  };
  const send = async (body: Record<string, unknown>): Promise<Checked | undefined> => {
    setBusy(true);
    setProblem(undefined);
    try {
      return (await setups.change({ setup: spec.id, ...body })) as Checked;
    } catch (error) {
      fail(error);
      return undefined;
    } finally {
      setBusy(false);
    }
  };
  // What a model does is told by its name, and can be put right where the provider isn't one Sepia knows.
  const guessed = checked?.rerankers?.includes(model) || /rerank/i.test(model) ? "rerank" : checked?.vectors?.includes(model) || /embed/i.test(model) ? "search" : "chat";
  const fields = () => ({ ...values, ...(address ? { address: address.address } : {}) });

  // Teams reaches Sepia at its own address: when this page is on https away from this machine, that's checked at once.
  useEffect(() => {
    if (spec.id === "teams" && !manage && !local && window.location.protocol === "https:") {
      void setups.change({ setup: "teams", do: "check", step: "address", fields: { address: origin } }).then((r) => setAddress(r as { line: string; address: string }), () => undefined);
    }
    // Once, when the steps show.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [manage]);

  const check = async () => {
    const result = await send({ do: "check", fields: fields() });
    if (!result) return;
    setChecked(result);
    if (result.models?.length && !model) setModel(result.models[0]);
  };
  const checkAddress = async () => {
    const result = await send({ do: "check", step: "address", fields: { address: typedAddress.trim() } });
    if (result) setAddress(result as { line: string; address: string });
  };
  const finish = async () => {
    const choices = { ceiling, places: [...places], digest_hour: Number(digest), model, approve, ...(spec.id === "other" ? { does: does ?? guessed } : {}) };
    const body = spec.where === "ai" ? { do: "add_model", fields: fields(), choices } : { do: "turn_on", origin, fields: fields(), choices };
    const result = await send(body);
    if (!result) return;
    // What was pasted is sealed in Sepia now, so the page lets go of it.
    setValues({});
    setFinished(spec.where === "ai" ? t("{model} is added", { model: result.model ?? model }) : spec.id === "siem" ? t("The audit log goes to your SIEM") : spec.where === "access" ? t("Sign in with {name} is on", { name: shortOf(spec) }) : t("{name} is on", { name: nameOf(spec) }));
    onChanged();
  };
  const turnOff = async () => {
    const result = await send({ do: "turn_off" });
    if (!result) return;
    toast({ text: t("{name} is off. Its sealed codes are deleted.", { name: nameOf(spec) }) });
    navigate(pathFor(spec.where));
    onChanged();
  };

  const sealingLine = !read.sealing ? (
    <p className="small connect-env setup-env" data-sealing="off">
      {fill(t("Codes can't be sealed here yet. Set {key} where Sepia runs to 64 hex digits, such as from {command}, and restart Sepia."), {
        key: <span className="source">SEPIA_SECRETS_KEY</span>,
        command: <span className="source">openssl rand -hex 32</span>,
      })}
    </p>
  ) : null;

  if (finished) {
    return (
      <Frame spec={spec} where={spec.where} asking={asking} onAsk={() => setAsking(!asking)} label={t("Set up {name}", { name: nameOf(spec) })}>
        <div className="connect-done" data-finished={spec.id}>
          <span className="connect-tick"><IconCheck size={22} aria-hidden="true" /></span>
          <h2 className="h2">{finished}</h2>
          {spec.where === "channels" && spec.id !== "mailbox" ? <p className="soft small">{t("Each person links their own account in Me.")}</p> : null}
          {spec.id === "siem" ? <p className="soft small">{t("The outbox sends it in batches, from the first entry on.")}</p> : null}
          <Button onClick={() => navigate(pathFor(spec.where))}>{t("Done")}</Button>
        </div>
      </Frame>
    );
  }

  if (manage && isOn) {
    // A pair Sepia hasn't found yet, such as the server of a mailbox set where Sepia runs, is left out rather than blank.
    const pairs = (chat?.pairs ?? signIn?.pairs ?? box?.pairs ?? sink?.pairs ?? []).filter(([, v]) => v !== "");
    return (
      <Frame spec={spec} where={spec.where} asking={asking} onAsk={() => setAsking(!asking)} label={nameOf(spec)}>
        <h2 className="h2 connect-title">{nameOf(spec)}</h2>
        {asking ? <AskPanel spec={spec} help={spec.ask} /> : null}
        <dl className="pairs setup-pairs">
          {pairs.map(([k, v], i) => (
            <Fragment key={k}>
              <dt>{k}</dt>
              <dd>{v}{i === 0 ? <> · <button type="button" className="link" onClick={() => setManage(false)}>{t("Change")}</button></> : null}</dd>
            </Fragment>
          ))}
          {spec.id === "email" && chat?.waiting ? (
            <>
              <dt>{t("Replies to sort")}</dt>
              <dd><span className="tag decide">{chat.waiting}</span> · <button type="button" className="link" onClick={() => setSorting(!sorting)}>{sorting ? t("Hide") : t("Sort")}</button></dd>
            </>
          ) : null}
          {Object.entries(given).filter(([, g]) => g === "env").length ? (
            <><dt>{t("Keys")}</dt><dd>{t("Set where Sepia runs, which wins over anything pasted here")}</dd></>
          ) : null}
        </dl>
        {sorting ? <MailReplies onChanged={onChanged} /> : null}
        {problem ? <p className="problem connect-problem" role="alert">{problem}</p> : null}
        <div className="connect-foot">
          <Button className="wide" disabled={busy} onClick={turnOff}>{t("Turn off")}</Button>
        </div>
      </Frame>
    );
  }

  // Which steps are done: an opened link, a checked paste, a checked address, a bot in a server, a downloaded app.
  const done = (step: Step, i: number) => {
    if (step.t === "open" || step.t === "download") return Boolean(opened[i]);
    if (step.t === "paste") return Boolean(checked);
    if (step.t === "address") return Boolean(address);
    return Boolean(checked?.guild);
  };
  const now = spec.steps.findIndex((s, i) => !done(s, i));
  const waiting = now >= 0;
  const help = (waiting && spec.steps[now].t === "paste" && spec.ask.length > 1 ? spec.ask : null) ?? spec.ask;
  const filled = (s: Step) =>
    s.t !== "paste" || s.fields.every((f) => f.optional || values[f.name]?.trim() || (f.keep && given[f.keep]) || (f.secret && !read.sealing && given[f.keep ?? f.name] === "env"));

  const stepBody = (s: Step, i: number, state: "now" | "done" | "later") => {
    const title = <p className="stp-title">{t(s.title)}</p>;
    if (state === "later") return title;
    if (state === "done") {
      const change = (redo: () => void) => <> · <button type="button" className="link" onClick={redo}>{t("Change")}</button></>;
      const result =
        s.t === "open" ? t(s.done)
        : s.t === "download" ? t("Downloaded. Upload it in Teams admin, under Manage apps.")
        : s.t === "address" ? <>{address?.line}{change(() => setAddress(undefined))}</>
        : s.t === "server" ? checked?.guild?.line
        : <>{checked?.line}{change(() => { setChecked(undefined); setPlaces(new Set()); })}</>;
      return <>{title}<p className="stp-result">{result}</p></>;
    }
    if (s.t === "open") {
      return (
        <>
          {title}
          {s.copy ? <CopyField label={t("Sepia's sign-in address")} value={callbackOf(origin)} /> : null}
          <a className="btn primary wide" href={s.href(origin)} target="_blank" rel="noreferrer noopener" onClick={() => setOpened({ ...opened, [i]: true })}>
            <IconExternalLink size={14} aria-hidden="true" />{t(s.button)}
          </a>
        </>
      );
    }
    if (s.t === "address") {
      return (
        <>
          {title}
          <form className="connect-fields" onSubmit={(e) => { e.preventDefault(); void checkAddress(); }}>
            {local ? <p className="signal info mb-0">{t("Teams can't reach localhost.")}</p> : null}
            <Field label={t("Public address")}>
              <TextInput value={typedAddress} onChange={(e) => setTypedAddress(e.target.value)} placeholder="https://sepia.acme.example" spellCheck={false} autoComplete="off" />
            </Field>
            <Button type="submit" className="wide" disabled={busy || !typedAddress.trim()}>{busy ? t("Checking…") : t("Check")}</Button>
          </form>
        </>
      );
    }
    if (s.t === "server") {
      return (
        <>
          {title}
          <a className="btn primary wide" href={checked?.invite ?? "https://discord.com/developers/applications"} target="_blank" rel="noreferrer noopener"><IconExternalLink size={14} aria-hidden="true" />{t("Add to a server")}</a>
          <Button className="wide" disabled={busy} onClick={check}>{busy ? t("Checking…") : t("Check again")}</Button>
        </>
      );
    }
    if (s.t === "download") {
      const href = `/api/setups/teams-app?app_id=${encodeURIComponent(checked?.app_id ?? "")}&address=${encodeURIComponent(address?.address ?? "")}`;
      return (
        <>
          {title}
          <a className="btn primary wide" href={href} download="sepia-for-teams.zip" onClick={() => setOpened({ ...opened, [i]: true })}>{t("Download Sepia for Teams")}</a>
        </>
      );
    }
    return (
      <>
        {title}
        {s.copy ? <CopyField label={t("Sepia's sign-in address")} value={callbackOf(origin)} /> : null}
        <form className="connect-fields" onSubmit={(e) => { e.preventDefault(); void check(); }} autoComplete="off">
          {s.fields.map((f) => {
            if (f.options) {
              return (
                <div key={f.name} className="ui-field">
                  <span className="ui-label">{t(f.label)}</span>
                  <Segmented value={values[f.name] ?? f.value ?? f.options[0][0]} onChange={(v) => setValues({ ...values, [f.name]: v })} options={f.options.map(([value, label]) => ({ value, label: t(label) }))} aria-label={t(f.label)} />
                </div>
              );
            }
            const kept = f.keep ? given[f.keep] : null;
            const placeholder = f.secret ? (kept === "env" ? t("Set where Sepia runs") : kept === "sealed" ? t("Sealed already. Leave empty to keep it") : f.hint ? t("{hint} Sealed, never shown again", { hint: f.hint }) : t("Sealed, never shown again")) : f.hint;
            return (
              <Field key={f.name} label={t(f.label)}>
                <TextInput
                  type={f.secret ? "password" : "text"}
                  value={values[f.name] ?? ""}
                  onChange={(e) => setValues({ ...values, [f.name]: e.target.value })}
                  placeholder={placeholder}
                  disabled={f.secret && kept === "env"}
                  autoComplete={f.secret ? "new-password" : "off"}
                  spellCheck={false}
                />
              </Field>
            );
          })}
          <Button type="submit" className="wide" disabled={busy || !filled(s)}>{busy ? t("Checking…") : t("Check")}</Button>
        </form>
      </>
    );
  };

  let n = 0;
  let blocked = false;
  const steps = spec.steps.map((s, i) => {
    n += 1;
    const state = blocked ? "later" : done(s, i) ? "done" : "now";
    if (state === "now") blocked = true;
    return (
      <div key={i} className={`stp ${state}`} data-step={s.t} data-state={state}>
        <span className="stp-n">{state === "done" ? <IconCheck size={14} aria-hidden="true" /> : n}</span>
        <div className="stp-body">{stepBody(s, i, state)}</div>
      </div>
    );
  });

  const part = (c: Choice) => {
    const title = (text: string) => <p className="connect-part-title">{text}</p>;
    const may = spec.may ? t(spec.may) : t("It may see");
    if (c === "ceiling") return <>{title(may)}<CeilingChoice label={may} value={ceiling} onChange={setCeiling} levels={read.levels} compartments={read.compartments} /></>;
    if (c === "places") {
      const found: { id: string; name: string }[] = checked?.places ?? [];
      return (
        <>
          {title(t("Post in"))}
          {found.length ? (
            <div className="connect-checks">
              {found.map((p) => (
                <div key={p.id} className="connect-check">
                  <Checkbox label={p.name} checked={places.has(p.id)} onChange={(on) => setPlaces((was) => { const next = new Set(was); if (on) next.add(p.id); else next.delete(p.id); return next; })} />
                </div>
              ))}
            </div>
          ) : <p className="setup-line">{t("No channels found. Sepia posts to people directly.")}</p>}
        </>
      );
    }
    if (c === "approve") {
      return (
        <>
          {title(t("Deciding"))}
          <Checkbox label={t("People may approve and decline in {name}", { name: shortOf(spec) })} checked={approve} onChange={setApprove} />
        </>
      );
    }
    if (c === "people") return <>{title(t("People"))}<p className="setup-line">{checked?.people?.line ?? t("Each person links in Me")}</p></>;
    if (c === "digest") {
      return (
        <>
          {title(t("Daily digest"))}
          <Select className="setup-level" value={digest} onChange={setDigest} options={["6", "7", "8", "9"].map((h) => ({ value: h, label: localHour(Number(h)) }))} aria-label={t("Daily digest")} />
        </>
      );
    }
    if (c === "model") {
      return (
        <>
          {title(t("Model"))}
          {checked?.unlisted ? (
            <TextInput value={model} onChange={(e) => setModel(e.target.value)} placeholder={t("Its name")} aria-label={t("Model")} spellCheck={false} autoComplete="off" />
          ) : (
            <Select value={model} onChange={(m) => { setModel(m); setDoes(undefined); }} options={(checked?.models ?? []).map((m: string) => ({ value: m, label: shortModel(m) }))} aria-label={t("Model")} />
          )}
          {spec.id === "other" ? (
            <div className="mt-3"><Segmented value={does ?? guessed} onChange={setDoes} options={[{ value: "chat", label: t("Answers") }, { value: "search", label: t("Search") }, { value: "rerank", label: t("Reranking") }]} aria-label={t("What it does")} /></div>
          ) : null}
        </>
      );
    }
    if (c === "runs") return <>{title(t("Hosted at"))}<p className="setup-line">{checked?.runs ?? read.providers.find((p) => p.id === spec.id)?.runs}</p></>;
    return <>{title(t("Who gets in"))}<p className="setup-line">{t("Anyone whose account here has the same email as their {name} account. Passwords keep working for everyone else.", { name: shortOf(spec) })}</p></>;
  };

  const go = spec.where === "ai" ? t("Add model") : spec.id === "oidc" ? t("Turn on sign-in") : t("Turn on {name}", { name: shortOf(spec) });
  return (
    <Frame spec={spec} where={spec.where} asking={asking} onAsk={() => setAsking(!asking)} label={t("Set up {name}", { name: nameOf(spec) })}>
      <h2 className="h2 connect-title">{spec.where === "ai" ? t("Add {name}", { name: nameOf(spec) }) : t("Set up {name}", { name: nameOf(spec) })}</h2>
      {asking ? <AskPanel spec={spec} help={help} /> : null}
      {sealingLine}
      <div className="setup-steps">{steps}</div>
      {!waiting && spec.choices.length ? (
        <div className="setup-after">
          {spec.choices.map((c) => <div key={c} className="connect-part" data-part={c}>{part(c)}</div>)}
        </div>
      ) : null}
      {problem ? <p className="problem connect-problem" role="alert">{problem}</p> : null}
      <div className="connect-foot">
        <Button variant="primary" className="wide" disabled={busy || waiting || (spec.where === "ai" && !model)} onClick={finish}>{busy && !waiting ? t("Turning on…") : go}</Button>
      </div>
    </Frame>
  );
}

/** Mail's replies that named nothing Sepia sent, to sort from Email's sheet. */
function MailReplies({ onChanged }: { onChanged: () => void }) {
  const read = useLoad<MailRead>(() => mail(), []);
  const [problem, setProblem] = useState<string>();
  const toast = useToast();
  const change = async (body: Record<string, unknown>, said?: string) => {
    setProblem(undefined);
    try {
      await mail(body);
      if (said) toast({ text: said });
      read.reload();
      onChanged();
      return true;
    } catch (error) {
      setProblem(describe(error));
      return false;
    }
  };
  if (!read.data) return read.problem ? <p className="problem">{read.problem}</p> : null;
  return (
    <div className="mt-4">
      {problem ? <p className="problem" role="alert">{problem}</p> : null}
      <HeldReplies inbox={read.data.inbox ?? []} held={read.data.held ?? []} onChange={change} />
    </div>
  );
}
