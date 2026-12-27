import { lazy, Suspense, useEffect, useState, type FormEvent } from "react";
import { Refused, firstRun, makeFirstAdmin, signIn } from "../api";
import { describe } from "../load";
import { Wordmark } from "../components/Shell";
import { Button, Field, TextInput } from "../ui";
import { t } from "../i18n";

// The guided setup is only for a new install, so it loads only when one is opened.
const Setup = lazy(() => import("./Setup").then((m) => ({ default: m.Setup })));

/** The sign-in screen, or on a new install that nobody may manage yet, the form that makes its first admin: inside the
 * guided setup's frame on a new, empty workspace, and on its own on one that already has a model. */
export function SignIn({ onSignedIn }: { onSignedIn: () => void }) {
  // Asked once as the screen opens; wait for the answer so the sign-in form never flashes on first setup.
  const [first, setFirst] = useState<"admin" | "setup" | false | null>(null);
  useEffect(() => {
    firstRun().then((open) => setFirst(open.first_admin === true ? (open.setup ? "setup" : "admin") : false), () => setFirst(false));
  }, []);
  if (first === null) return <main className="sign-in" aria-busy="true" />;
  if (first === "setup") return <Suspense fallback={<main className="sign-in" aria-busy="true" />}><Setup onSignedIn={onSignedIn} /></Suspense>;
  if (first) return <FirstAdmin onSignedIn={onSignedIn} onSignIn={() => setFirst(false)} />;
  return <PasswordSignIn onSignedIn={onSignedIn} />;
}

function PasswordSignIn({ onSignedIn }: { onSignedIn: () => void }) {
  const [name, setName] = useState("");
  const [password, setPassword] = useState("");
  // A sign-in through the firm's provider that didn't work comes back with what went wrong.
  const [problem, setProblem] = useState<string | undefined>(() => new URLSearchParams(window.location.search).get("sign_in_problem") ?? undefined);
  const [busy, setBusy] = useState(false);
  const [provider, setProvider] = useState<string>();

  useEffect(() => {
    if (problem) window.history.replaceState(null, "", "/");
    fetch("/api/sign-in/options", { credentials: "same-origin" })
      .then((r) => r.json())
      .then((offered) => setProvider(offered?.oidc?.name ?? undefined), () => undefined);
    // Only when the screen opens.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (!name.trim() || !password) {
      setProblem(t("Enter your username and password."));
      return;
    }
    setBusy(true);
    setProblem(undefined);
    try {
      await signIn(name.trim(), password);
      onSignedIn();
    } catch (error) {
      setProblem(describe(error));
    } finally {
      setBusy(false);
    }
  };

  return (
    <main className="sign-in">
      <form className="card sign-in-card" onSubmit={submit}>
        <div className="mb-5">
          <Wordmark height={36} />
        </div>
        <div className="ui-form">
          {provider ? (
            <>
              <a className="btn primary fill" href="/api/sign-in/oidc">
                {t("Sign in with {provider}", { provider })}
              </a>
              <div className="meta sign-in-or">{t("or with a password")}</div>
            </>
          ) : null}
          <Field label={t("Username")}>
            <TextInput autoFocus={!provider} autoComplete="username" value={name} onChange={(e) => setName(e.target.value)} />
          </Field>
          <Field label={t("Password")}>
            <TextInput type="password" autoComplete="current-password" value={password} onChange={(e) => setPassword(e.target.value)} />
          </Field>
          {problem ? <p className="problem" role="alert">{problem}</p> : null}
          <Button className="fill" variant={provider ? "secondary" : "primary"} type="submit" disabled={busy}>
            {busy ? t("Signing in…") : t("Sign in")}
          </Button>
        </div>
      </form>
    </main>
  );
}

/** Makes a new install's first admin, with the one-time code Sepia printed to its log as it started. */
function FirstAdmin({ onSignedIn, onSignIn }: { onSignedIn: () => void; onSignIn: () => void }) {
  const [code, setCode] = useState("");
  const [name, setName] = useState("");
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
      await makeFirstAdmin(code.trim(), name.trim(), password);
      onSignedIn();
    } catch (error) {
      // Someone else made the first admin meanwhile, so it's the sign-in form from here.
      if (error instanceof Refused && error.code === "already_set_up") onSignIn();
      else setProblem(describe(error));
    } finally {
      setBusy(false);
    }
  };

  return (
    <main className="sign-in">
      <form className="card sign-in-card" onSubmit={submit} aria-label={t("Create admin account")}>
        <div className="mb-5">
          <Wordmark height={36} />
        </div>
        <h1 className="h2 mb-2">{t("Create admin account")}</h1>
        <p className="soft small mb-4">
          {t("Enter the one-time setup code from the server logs")} (<code>docker compose logs sepia</code>).
        </p>
        <div className="ui-form">
          <Field label={t("One-time code")} hint={t("Expires after 1 hour.")}>
            <TextInput autoFocus autoComplete="one-time-code" spellCheck={false} value={code} onChange={(e) => setCode(e.target.value)} />
          </Field>
          <Field label={t("Username")} hint={t("Lowercase letters, digits, dots, dashes and underscores.")}>
            <TextInput autoComplete="username" value={name} onChange={(e) => setName(e.target.value)} />
          </Field>
          <Field label={t("Password")} hint={t("At least 12 characters.")}>
            <TextInput type="password" autoComplete="new-password" value={password} onChange={(e) => setPassword(e.target.value)} />
          </Field>
          {problem ? <p className="problem" role="alert">{problem}</p> : null}
          <Button className="fill" variant="primary" type="submit" disabled={busy}>
            {busy ? t("Creating account…") : t("Create account")}
          </Button>
        </div>
      </form>
    </main>
  );
}
