// An invite's link: the person invited chooses their password once, and is signed in. The link opens only this,
// for their account, and a link that's used, ended or wrong opens nothing and says the same either way.

import { useEffect, useState, type FormEvent } from "react";
import { invite } from "../api";
import { describe } from "../load";
import { Wordmark } from "../components/Shell";
import { t, useLanguage } from "../i18n";
import { Button, Field, TextInput } from "../ui";

export function InviteView({ secret }: { secret: string }) {
  useLanguage();
  const [found, setFound] = useState<{ name: string; workspace?: string | null } | null>();
  const [problem, setProblem] = useState<string>();
  const [name, setName] = useState("");
  const [password, setPassword] = useState("");
  const [again, setAgain] = useState("");
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    invite.open(secret).then(setFound, (error) => {
      setFound(null);
      setProblem(describe(error));
    });
  }, [secret]);

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (password !== again) {
      setProblem(t("The two passwords aren't the same."));
      return;
    }
    setBusy(true);
    setProblem(undefined);
    try {
      await invite.accept(secret, password, name.trim());
      // Signed in now: Sepia opens as them, and the link's address is left behind.
      window.location.replace("/");
    } catch (error) {
      setProblem(describe(error));
      setBusy(false);
    }
  };

  if (found === undefined) return <main className="sign-in" aria-busy="true" />;
  return (
    <main className="sign-in">
      <form className="card sign-in-card" onSubmit={submit} aria-label={t("Join {workspace}", { workspace: found?.workspace ?? "Sepia" })}>
        <div className="mb-5">
          <Wordmark height={36} />
        </div>
        {found ? (
          <>
            <h1 className="h2 mb-2">{found.workspace ? t("Welcome to {workspace}", { workspace: found.workspace }) : t("Welcome to Sepia")}</h1>
            <p className="soft small mb-4">{t("You sign in as {name}.", { name: found.name })}</p>
            <div className="ui-form">
              <Field label={t("What's your name?")}>
                <TextInput autoFocus autoComplete="name" maxLength={80} value={name} onChange={(e) => setName(e.target.value)} />
              </Field>
              <Field label={t("Password")} hint={t("At least 12 characters.")}>
                <TextInput type="password" autoComplete="new-password" value={password} onChange={(e) => setPassword(e.target.value)} />
              </Field>
              <Field label={t("The same again")}>
                <TextInput type="password" autoComplete="new-password" value={again} onChange={(e) => setAgain(e.target.value)} />
              </Field>
              {problem ? <p className="problem" role="alert">{problem}</p> : null}
              <Button className="fill" variant="primary" type="submit" disabled={busy || !password || !name.trim()}>
                {busy ? t("Signing in…") : t("Set password and sign in")}
              </Button>
            </div>
          </>
        ) : (
          <>
            <h1 className="h2 mb-2">{t("This link doesn't open anything")}</h1>
            <p className="soft small" role="alert">{problem}</p>
          </>
        )}
      </form>
    </main>
  );
}
