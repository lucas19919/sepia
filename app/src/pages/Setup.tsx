// The guided first-run setup: a new install's first admin sees only this, in the whole window, one question at a
// time, until they finish or leave it for later. No rail, no search: nothing of the workbench until it's ready.
//
// Each step uses what the rest of Sepia uses, with the same checks: the first admin is made with the code from the
// server's log, a model is added through Settings' AI setups and sealed the same way, a system signs in through Build's
// Connect, apps install and publish as in Build's Apps, and the systems Sepia runs turn on as in Build's Systems. Then
// "Building" drafts the firm's model from every system signed in to, as one change that waits in Build to be reviewed,
// says what came in and what didn't, and waits there until the person goes on. Every one of those calls is on the audit
// log as itself.

import { useEffect, useState, type FormEvent } from "react";
import { Refused, makeFirstAdmin, managed, setup as setupApi, tool, type Me, type SetupRead, type SetupStep } from "../api";
import { describe, useLoad } from "../load";
import { language, t, useLanguage } from "../i18n";
import { Button, Field, TextInput } from "../ui";
import { type Added, type Plan, NO_PLAN, BrandMark, Foot, Frame, Head, Problem } from "./SetupFrame";
import { firstName } from "../people";
import { ModelsStep } from "./SetupModel";
import { DataStep, SigninStep } from "./SetupData";
import { AppsStep, type Service } from "./SetupApps";
import { BuildingStep } from "./SetupReady";

const FORM = "firstrun-form";

/** Where setup is: one of its steps, signing in to what the data step picked, or building. */
type At = Exclude<SetupStep, "account"> | "signin" | "building";

/**
 * The setup. Without anyone signed in, it's the first questions: their name, then making the first admin with the
 * one-time code. Once they're signed in, it reads where setup stands and goes on from the first step left.
 */
export function Setup({ me, onSignedIn, onDone, onSignedOut }: { me?: Me; onSignedIn?: () => void; onDone?: (to?: string) => void; onSignedOut?: () => void }) {
  useLanguage();
  const [fullName, setFullName] = useState("");
  const [named, setNamed] = useState(false);
  if (!me) {
    return (
      <Frame step={named ? "account" : "name"} language>
        {named ? (
          <AccountStep fullName={fullName} onBack={() => setNamed(false)} onSignedIn={() => onSignedIn?.()} />
        ) : (
          <NameStep name={fullName} onName={setFullName} onNext={() => setNamed(true)} />
        )}
      </Frame>
    );
  }
  return <SignedInSetup name={me.name ?? undefined} onDone={(to) => onDone?.(to)} onSignedOut={() => onSignedOut?.()} />;
}

/** The first question: their name, as people will read it, in large type. */
function NameStep({ name, onName, onNext }: { name: string; onName: (name: string) => void; onNext: () => void }) {
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (name.trim()) onNext();
  };
  return (
    <>
      <Head mark={<BrandMark />} title={t("What's your name?")} />
      <form id={FORM} className="ui-form lg wz-solo" onSubmit={submit} aria-label={t("Your name")}>
        <TextInput autoFocus autoComplete="name" maxLength={80} aria-label={t("Your name")} value={name} onChange={(e) => onName(e.target.value)} />
        <Button variant="primary" type="submit" className="wz-go" disabled={!name.trim()}>{t("Continue")}</Button>
      </form>
    </>
  );
}

/** A sign-in name from a person's name: its first word, in plain lower-case letters, as Sepia's sign-in names are. */
function usernameFrom(name: string): string {
  const first = name.trim().split(/\s+/)[0] ?? "";
  const plain = first.normalize("NFD").replace(/\p{M}/gu, "").replace(/ß/g, "ss").toLowerCase().replace(/[^a-z0-9._-]/g, "");
  return plain.replace(/^[^a-z]+/, "").slice(0, 64);
}

/** The first admin, by the one-time code Sepia printed to its log as it started. */
function AccountStep({ fullName, onBack, onSignedIn }: { fullName: string; onBack: () => void; onSignedIn: () => void }) {
  const [code, setCode] = useState("");
  const [name, setName] = useState(() => usernameFrom(fullName));
  const [password, setPassword] = useState("");
  const [problem, setProblem] = useState<string>();
  const [busy, setBusy] = useState(false);
  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (!code.trim() || !name.trim() || !password) {
      setProblem(t("Enter the code, a username and a password."));
      return;
    }
    setBusy(true);
    setProblem(undefined);
    try {
      await makeFirstAdmin(code.trim(), name.trim(), password, fullName.trim());
      // The language chosen on these first questions goes with them. Without it they start in the workspace's.
      await tool("set_language", { language: language() }).catch(() => undefined);
      onSignedIn();
    } catch (error) {
      // Someone else made the first admin meanwhile, so it's the sign-in form from here.
      if (error instanceof Refused && error.code === "already_set_up") window.location.reload();
      else setProblem(describe(error));
    } finally {
      setBusy(false);
    }
  };
  return (
    <>
      <Head title={t("Nice to meet you, {name}", { name: firstName(fullName) })} />
      <form id={FORM} className="ui-form lg" onSubmit={submit} aria-label={t("Create admin account")}>
        <Field label={t("Username")}>
          <TextInput autoComplete="username" spellCheck={false} value={name} onChange={(e) => setName(e.target.value.toLowerCase())} />
        </Field>
        <Field label={t("Password")} hint={t("At least 12 characters.")}>
          <TextInput type="password" autoFocus autoComplete="new-password" value={password} onChange={(e) => setPassword(e.target.value)} />
        </Field>
        <Field label={t("Setup code")} hint={t("Printed in Sepia's log when it started.")}>
          <TextInput className="wz-code" autoComplete="one-time-code" spellCheck={false} value={code} onChange={(e) => setCode(e.target.value)} />
        </Field>
        <Problem text={problem} />
        <Button variant="primary" type="submit" className="wz-go" disabled={busy}>{busy ? t("Creating account…") : t("Create account")}</Button>
      </form>
      <Foot onBack={onBack} />
    </>
  );
}

/** The firm's name, which the firm's profile starts from and the browser's tab shows. The language it's named in is the
 * one everyone sees until they choose their own. */
function FirmStep({ read, onNext }: { read: SetupRead; onNext: (firm: string) => void }) {
  const [name, setName] = useState(read.firm ?? "");
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string>();
  const submit = async (event: FormEvent) => {
    event.preventDefault();
    setBusy(true);
    setProblem(undefined);
    try {
      const firm = name.trim();
      // A workspace's name is at most 60 characters: a longer firm's name leaves the tab saying Sepia.
      await setupApi.change({ do: "workspace", language: language(), firm, ...(firm && firm.length <= 60 ? { workspace: firm } : {}) });
      await tool("set_language", { language: language() }).catch(() => undefined);
      onNext(firm);
    } catch (error) {
      setProblem(describe(error));
    } finally {
      setBusy(false);
    }
  };
  return (
    <>
      <Head title={t("What's your firm called?")} />
      <form id={FORM} className="ui-form lg wz-solo" onSubmit={submit}>
        <TextInput autoFocus aria-label={t("Name")} value={name} onChange={(e) => setName(e.target.value)} maxLength={200} autoComplete="organization" />
        <Problem text={problem} />
        <Button variant="primary" type="submit" className="wz-go" disabled={busy}>{t("Continue")}</Button>
      </form>
    </>
  );
}

/** The order the questions come in. Sign-in only follows the data step when something there needs it. */
const ORDER: At[] = ["workspace", "model", "data", "signin", "apps", "building"];

function SignedInSetup({ name: person, onDone, onSignedOut }: { name?: string; onDone: (to?: string) => void; onSignedOut: () => void }) {
  const read = useLoad<SetupRead>(() => setupApi.read(), [], onSignedOut);
  const [at, setAt] = useState<At>();
  const [done, setDone] = useState<SetupStep[]>([]);
  const [firm, setFirm] = useState<string>();
  const [added, setAdded] = useState<Added[]>([]);
  const [plan, setPlan] = useState<Plan>(NO_PLAN);
  // The systems Sepia runs, for the apps step, read from the start: asking each whether it answers can take a while.
  const [services, setServices] = useState<Service[]>();
  useEffect(() => {
    (managed.read() as Promise<{ services: Service[] }>).then((r) => setServices(r.services), () => setServices([]));
  }, []);

  const data = read.data;
  useEffect(() => {
    if (!data) return;
    setDone(data.done);
    // A step picked in Home's list of what's left opens at that step.
    const asked = new URLSearchParams(window.location.search).get("step");
    const left = data.left.filter((s) => s !== "account") as At[];
    setAt((now) => now ?? left.find((s) => s === asked) ?? left[0] ?? "apps");
    setFirm((now) => now ?? data.firm ?? "");
    setAdded((now) => (now.length ? now : data.models.map((m) => ({ name: m.name, model: m.model, jobs: m.jobs }))));
  }, [data]);

  if (read.problem) {
    return (
      <Frame step="problem">
        <Head title={t("Setting up Sepia")} />
        <Problem text={read.problem} />
        <Button variant="primary" className="wz-go" onClick={() => onDone()}>{t("Open Sepia")}</Button>
      </Frame>
    );
  }
  if (!data || !at) return <div className="wz" aria-busy="true" />;

  // On from a step: to the next one not done yet, with sign-in only straight after the data step and only when it
  // picked something to sign in to. Coming back to setup from Home's card goes through only what was left, and
  // back to Home when it left nothing to build.
  const on = (from: At, didIt?: SetupStep, chose: Plan = plan) => {
    const now = didIt && !done.includes(didIt) ? [...done, didIt] : done;
    if (didIt) setDone(now);
    const signing = chose.queue.some((q) => q.state === "waiting");
    const rest = ORDER.slice(ORDER.indexOf(from) + 1).filter((s) => (s === "signin" ? from === "data" && signing : s === "building" || !now.includes(s as SetupStep)));
    const next = rest[0] ?? "building";
    const nothing = !chose.connected.length && !chose.sheets.length && !chose.papers.length && !chose.apps.length && !chose.backups && !chose.mail && !chose.storage;
    if (next === "building" && data.skipped && nothing) onDone();
    else setAt(next);
  };
  const backTo = (from: At): (() => void) => {
    const before = ORDER.slice(0, ORDER.indexOf(from)).reverse().find((s) => (s === "signin" ? plan.queue.length > 0 : s !== "building"));
    return () => setAt(before ?? "workspace");
  };

  const name = firm || t("your firm");

  let step;
  let wide = false;
  if (at === "building") {
    step = <BuildingStep firm={firm} person={person} plan={plan} onOpen={onDone} />;
    wide = true;
  } else if (at === "workspace") {
    step = <FirmStep read={data} onNext={(f) => { setFirm(f); on("workspace", "workspace"); }} />;
  } else if (at === "model") {
    step = <ModelsStep read={data} added={added} onAdded={setAdded} onBack={backTo("model")} onNext={() => on("model", "model")} onLater={() => on("model")} />;
  } else if (at === "data") {
    step = <DataStep firm={name} plan={plan} onPlan={setPlan} onBack={backTo("data")} onNext={(chose) => on("data", undefined, chose)} onSignedOut={onSignedOut} />;
    wide = true;
  } else if (at === "signin") {
    step = <SigninStep plan={plan} onPlan={setPlan} onBack={backTo("signin")} onNext={() => on("signin")} onSignedOut={onSignedOut} />;
    wide = true;
  } else {
    step = <AppsStep services={services} plan={plan} onPlan={setPlan} onBack={backTo("apps")} onFinish={() => on("apps")} onSignedOut={onSignedOut} />;
    wide = true;
  }
  return (
    <Frame step={at} wide={wide} language={at === "workspace"}>
      {step}
    </Frame>
  );
}
