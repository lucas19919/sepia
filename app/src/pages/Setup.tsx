// The first-run setup: what a new install's first admin sees, one thing a screen, until Sepia shows them their business.
// Each step makes the same calls as the rest of Sepia, with the same checks.

import { useEffect, useState } from "react";
import { Refused, makeFirstAdmin, setup as setupApi, tool, type Me, type SetupRead, type SetupStep } from "../api";
import { describe, useLoad, useTry } from "../load";
import { language, t, useLanguage } from "../i18n";
import { Field, LinkButton, Problem, TextInput } from "../ui";
import { type Plan, NO_PLAN, Frame, Panel } from "./SetupFrame";
import { ModelStep } from "./SetupModel";
import { DataStep, SigninStep } from "./SetupData";
import { BuildingStep } from "./SetupReady";
import { TeamStep } from "./SetupTeam";

/** Where setup is: one of its steps, signing in to a system the data step picked, or reading what it was given. */
type At = Exclude<SetupStep, "account"> | "signin" | "building";

/** The setup. Without anyone signed in, it makes the first admin with the one-time code. Once they're signed in, it reads
 * where setup stands and goes on from the first step left. */
export function Setup({ me, onSignedIn, onDone, onSignedOut }: { me?: Me; onSignedIn?: () => void; onDone?: (to?: string) => void; onSignedOut?: () => void }) {
  useLanguage();
  if (!me) {
    return (
      <Frame step="account">
        <AccountStep onSignedIn={() => onSignedIn?.()} />
      </Frame>
    );
  }
  return <SignedInSetup onDone={(to) => onDone?.(to)} onSignedOut={() => onSignedOut?.()} />;
}

/** A sign-in name from a person's name: its first word, in plain lower-case letters, as Sepia's sign-in names are. */
function usernameFrom(name: string): string {
  const first = name.trim().split(/\s+/)[0] ?? "";
  const plain = first.normalize("NFD").replace(/\p{M}/gu, "").replace(/ß/g, "ss").toLowerCase().replace(/[^a-z0-9._-]/g, "");
  return plain.replace(/^[^a-z]+/, "").slice(0, 64) || (name.trim() ? "admin" : "");
}

/** The first admin, by the one-time code Sepia printed to its log as it started. */
function AccountStep({ onSignedIn }: { onSignedIn: () => void }) {
  const [code, setCode] = useState("");
  const [name, setName] = useState("");
  const [password, setPassword] = useState("");
  const [problem, setProblem] = useState<string>();
  const [busy, setBusy] = useState(false);
  const username = usernameFrom(name);
  const submit = async () => {
    setBusy(true);
    setProblem(undefined);
    try {
      await makeFirstAdmin(code.trim(), username, password, name.trim());
      // The language chosen here goes with them. Without it they start in the workspace's.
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
    <Panel
      at="account"
      title={t("Your account")}
      line={t("The first one, which manages Sepia.")}
      busy={busy && t("Creating account…")}
      ready={Boolean(username && password && code.trim())}
      onGo={() => void submit()}
    >
      <Field label={t("Your name")} hint={username ? t("You sign in as {name}.", { name: username }) : t("Your first name is what you sign in with.")}>
        <TextInput autoFocus autoComplete="name" maxLength={80} value={name} onChange={(e) => setName(e.target.value)} />
      </Field>
      <Field label={t("Password")} hint={t("At least 12 characters.")}>
        <TextInput type="password" autoComplete="new-password" value={password} onChange={(e) => setPassword(e.target.value)} />
      </Field>
      <Field label={t("Setup code")} hint={t("Printed in Sepia's log when it started.")}>
        <TextInput className="wizard-code" autoComplete="one-time-code" spellCheck={false} value={code} onChange={(e) => setCode(e.target.value)} />
      </Field>
      <Problem>{problem}</Problem>
    </Panel>
  );
}

/** The firm, read from its website: its name and what it does. One without a website types its name. */
function WebsiteStep({ read, onBack, onLater, onNext }: { read: SetupRead; onBack: () => void; onLater: () => void; onNext: (firm: string, line?: string) => void }) {
  const [typed, setTyped] = useState("");
  const [none, setNone] = useState(false);
  const { busy, problem, attempt } = useTry();
  const submit = () =>
    attempt(async () => {
      const said = typed.trim();
      // A workspace's name is at most 60 characters: a longer firm's name leaves the tab saying Sepia.
      const found = (await setupApi.change(none
        ? { do: "workspace", language: language(), firm: said, ...(said.length <= 60 ? { workspace: said } : {}) }
        : { do: "website", language: language(), website: said })) as { firm: string; line?: string | null };
      await tool("set_language", { language: language() }).catch(() => undefined);
      onNext(found.firm, found.line ?? undefined);
    });
  return (
    <Panel
      at="workspace"
      title={t("Your firm")}
      line={t("So Sepia knows what you do.")}
      busy={busy && (none ? t("Saving…") : t("Reading your website"))}
      ready={Boolean(typed.trim())}
      onGo={() => void submit()}
      onBack={onBack}
      onLater={onLater}
    >
      <Field
        key={String(none)}
        label={none ? t("Your firm's name") : t("Your website")}
        hint={<LinkButton onClick={() => { setNone(!none); setTyped(none ? "" : read.firm ?? ""); }}>{none ? t("Use a website") : t("No website")}</LinkButton>}
      >
        <TextInput autoFocus spellCheck={false} autoComplete={none ? "organization" : "url"} maxLength={200} value={typed} onChange={(e) => setTyped(e.target.value)} />
      </Field>
      <Problem>{problem}</Problem>
    </Panel>
  );
}

/** The order the steps come in. Signing in to a system goes back to the data step it's part of. */
const ORDER: At[] = ["model", "workspace", "data", "building", "team"];

function SignedInSetup({ onDone, onSignedOut }: { onDone: (to?: string) => void; onSignedOut: () => void }) {
  const read = useLoad<SetupRead>(() => setupApi.read(), [], onSignedOut);
  const [at, setAt] = useState<At>();
  const [done, setDone] = useState<SetupStep[]>([]);
  const [firm, setFirm] = useState<{ name: string; line?: string }>();
  const [plan, setPlan] = useState<Plan>(NO_PLAN);
  const [system, setSystem] = useState("");

  const data = read.data;
  useEffect(() => {
    if (!data) return;
    setDone(data.done);
    // A step picked in Home's list of what's left opens at that step.
    const asked = new URLSearchParams(window.location.search).get("step");
    const left = data.left.filter((s) => s !== "account") as At[];
    setAt((now) => now ?? left.find((s) => s === asked) ?? left[0] ?? "team");
    setFirm((now) => now ?? { name: data.firm ?? "" });
  }, [data]);

  if (read.problem) {
    return (
      <Frame step="problem" signedIn>
        <Panel at="model" title={t("Setting up Sepia")} go={t("Open Sepia")} onGo={() => onDone()}>
          <Problem>{read.problem}</Problem>
        </Panel>
      </Frame>
    );
  }
  if (!data || !at) return <div className="front" aria-busy="true" />;

  // Out of setup, with what was left for later kept in Home's popup.
  const leave = async (to?: string) => {
    const now = await setupApi.read().catch(() => undefined);
    if (now?.left.length) await setupApi.change({ do: "skip" }).catch(() => undefined);
    onDone(to);
  };
  // On from a step to the next one not done yet. Nothing is read when nothing was given.
  const on = (from: At, didIt?: SetupStep, chose: Plan = plan) => {
    const now = didIt && !done.includes(didIt) ? [...done, didIt] : done;
    setDone(now);
    const given = chose.connected.length + chose.sheets.length + chose.papers.length > 0;
    const next = ORDER.slice(ORDER.indexOf(from) + 1).find((s) => (s === "building" ? from === "data" && given : !now.includes(s as SetupStep)));
    if (next) setAt(next);
    else void leave();
  };

  const steps: Record<At, React.ReactNode> = {
    model: <ModelStep read={data} onNext={() => on("model", "model")} onLater={() => on("model")} />,
    workspace: <WebsiteStep read={data} onBack={() => setAt("model")} onLater={() => on("workspace")} onNext={(name, line) => { setFirm({ name, line }); on("workspace", "workspace"); }} />,
    data: (
      <DataStep
        firm={firm}
        plan={plan}
        onPlan={setPlan}
        onBack={() => setAt("workspace")}
        onConnect={(id) => { setSystem(id); setAt("signin"); }}
        onNext={(chose) => on("data", undefined, chose)}
        onSignedOut={onSignedOut}
      />
    ),
    signin: <SigninStep id={system} plan={plan} onPlan={setPlan} onDone={() => setAt("data")} onSignedOut={onSignedOut} />,
    building: <BuildingStep plan={plan} onNext={() => on("building", "data")} onOpen={(to) => void leave(to)} />,
    team: <TeamStep onDone={() => void setupApi.change({ do: "team" }).catch(() => undefined).then(() => leave())} onSignedOut={onSignedOut} />,
  };
  return (
    <Frame step={at} signedIn>
      {steps[at]}
    </Frame>
  );
}
