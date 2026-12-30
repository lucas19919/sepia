// An invite's link: the person invited chooses their password once, and is signed in. The link opens only this,
// for their account, and a link that's used, ended or wrong opens nothing and says the same either way.

import { useEffect, useState, type FormEvent } from "react";
import { invite } from "../api";
import { describe } from "../load";
import { Front, FrontForm } from "../components/Front";
import { t, useLanguage } from "../i18n";
import { Button, Field, Problem, TextInput } from "../ui";

export function InviteView({ secret }: { secret: string }) {
  useLanguage();
  const [found, setFound] = useState<{ name: string; full_name?: string | null; workspace?: string | null } | null>();
  const [problem, setProblem] = useState<string>();
  const [name, setName] = useState("");
  const [password, setPassword] = useState("");
  const [again, setAgain] = useState("");
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    invite.open(secret).then((whose) => {
      setFound(whose);
      setName(whose.full_name ?? "");
    }, (error) => {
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

  if (found === undefined) return <div className="front" aria-busy="true" />;
  if (!found) return <Front centered title={t("This link doesn't open anything")} line={<p role="alert">{problem}</p>}>{null}</Front>;
  return (
    <Front centered title={found.workspace ? t("Welcome to {workspace}", { workspace: found.workspace }) : t("Welcome to Sepia")} line={<p>{t("You sign in as {name}.", { name: found.name })}</p>}>
      <FrontForm
        label={t("Join {workspace}", { workspace: found.workspace ?? "Sepia" })}
        onSubmit={submit}
        button={<Button variant="primary" type="submit" disabled={busy || !password || !name.trim()}>{busy ? t("Signing in…") : t("Set password and sign in")}</Button>}
      >
        <Field label={t("What's your name?")}>
          <TextInput autoFocus autoComplete="name" maxLength={80} value={name} onChange={(e) => setName(e.target.value)} />
        </Field>
        <Field label={t("Password")} hint={t("At least 12 characters.")}>
          <TextInput type="password" autoComplete="new-password" value={password} onChange={(e) => setPassword(e.target.value)} />
        </Field>
        <Field label={t("The same again")}>
          <TextInput type="password" autoComplete="new-password" value={again} onChange={(e) => setAgain(e.target.value)} />
        </Field>
        <Problem>{problem}</Problem>
      </FrontForm>
    </Front>
  );
}
