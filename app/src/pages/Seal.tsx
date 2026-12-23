// A sealing link's page. An AI working for someone asked to connect a system; it never handles the login, so
// it gives a link, and a person who may manage sources opens it here, signed in to Sepia, and types the login. It's
// checked as Connect checks one and sealed, and never shown again. The link works once, for 15 minutes. Anyone who
// can't manage sources, and a link that isn't there, are told the same: there's nothing here.

import { useState, type FormEvent } from "react";
import { IconCheck, IconLock } from "@tabler/icons-react";
import { Refused, sealing, type SealLink } from "../api";
import { describe, useLoad } from "../load";
import { Link } from "../router";
import { formatStamp } from "../format";
import { openCopilot } from "../copilot";
import { t } from "../i18n";
import { Button, Field, Select, TextInput } from "../ui";

/** A link that can't be used, saying only why. */
function Nothing({ title }: { title: string }) {
  return (
    <div className="seal" data-seal-state="nothing">
      <section className="card seal-card">
        <div className="seal-icon off"><IconLock size={22} aria-hidden="true" /></div>
        <h1 className="h2 seal-title">{title}</h1>
        <p className="soft t-s">{t("Ask whoever sent it for a new one.")}</p>
        <div className="btn-row mt-4">
          <Link className="btn" href="/">{t("Go home")}</Link>
        </div>
      </section>
    </div>
  );
}

/** Who asked, as the page names them: the AI they used, and as whom. */
function askedBy(link: SealLink): string {
  const through = link.asked_client ?? (link.asked_through === "mcp" ? t("An AI over MCP") : link.asked_through === "copilot" ? t("Ask") : undefined);
  const when = formatStamp(link.made_at);
  return through ? t("{through}, as {person}, {when}", { through, person: link.asked_by, when }) : t("{person}, {when}", { person: link.asked_by, when });
}

export function SealPage({ token }: { token: string }) {
  // A link that can't be used says why, as a refusal; those are its states here, not problems.
  const read = useLoad<SealLink | { refused: string }>(() => sealing.read(token).catch((error) => (error instanceof Refused ? { refused: error.code } : Promise.reject(error))), [token]);
  const [values, setValues] = useState<Record<string, string>>({});
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string>();
  const [sealed, setSealed] = useState<{ name: string; address?: string }>();
  const [cancelled, setCancelled] = useState(false);

  if (read.problem) return <Nothing title={t("There's nothing here")} />;
  if (!read.data) return <p className="meta seal">{t("Loading…")}</p>;
  if ("refused" in read.data) {
    const code = read.data.refused;
    if (code === "expired") return <Nothing title={t("This link has expired")} />;
    if (code === "used") return <Nothing title={t("This link was already used")} />;
    if (code === "cancelled") return <Nothing title={t("This link was cancelled")} />;
    return <Nothing title={t("There's nothing here")} />;
  }
  const link = read.data;
  if (cancelled) return <Nothing title={t("This link was cancelled")} />;
  if (sealed) {
    return (
      <div className="seal" data-seal-state="sealed">
        <section className="card seal-card">
          <div className="seal-icon"><IconCheck size={22} aria-hidden="true" /></div>
          <h1 className="h2 seal-title">{t("{name} is connected", { name: sealed.name })}</h1>
          {sealed.address ? <p className="soft t-s">{t("As {address}", { address: sealed.address })}</p> : null}
          <div className="btn-row mt-4">
            {link.asked_through === "copilot" ? (
              <Button variant="primary" onClick={() => openCopilot({ about: { kind: "build" } })}>{t("Back to Ask")}</Button>
            ) : null}
            <Link className="btn" href="/build/data">{t("Sources")}</Link>
          </div>
        </section>
      </div>
    );
  }

  const login = link.login ?? { fields: [] };
  const set = (name: string, value: string) => setValues((now) => ({ ...now, [name]: value }));
  const submit = async (event: FormEvent) => {
    event.preventDefault();
    setBusy(true);
    setProblem(undefined);
    try {
      // A choice left as it was is its first option.
      const chosen = login.choice ? { [login.choice.name]: login.choice.options[0]?.value ?? "" } : {};
      const said = await sealing.seal(token, { ...chosen, ...values });
      if (said.sealed) {
        setSealed({ name: said.name ?? link.name, address: said.address });
        setValues({});
      } else {
        setProblem(said.message ?? t("The login didn't pass. Try again."));
      }
    } catch (error) {
      setProblem(describe(error));
    } finally {
      setBusy(false);
    }
  };
  const cancel = async () => {
    try {
      await sealing.cancel(token);
      setCancelled(true);
    } catch (error) {
      setProblem(describe(error));
    }
  };
  return (
    <div className="seal" data-seal-state="open">
      <section className="card seal-card" aria-label={t("Sign-in link")}>
        <div className="eyebrow">{t("Sign-in link")}</div>
        <h1 className="h2 seal-title">{t("Connect {name}", { name: link.name })}</h1>
        <dl className="pairs">
          <dt>{t("Asked by")}</dt>
          <dd data-asked-by="">{askedBy(link)}</dd>
          {link.app ? (
            <>
              <dt>{t("For")}</dt>
              <dd>{link.app}</dd>
            </>
          ) : null}
          <dt>{t("Goes only to")}</dt>
          <dd>{link.hosts.length ? link.hosts.map((h) => <span key={h} className="seal-host">{h}</span>) : t("The address you give")}</dd>
          <dt>{t("Expires")}</dt>
          <dd>{t("{when}, one use", { when: formatStamp(link.ends_at) })}</dd>
        </dl>
        <form className="seal-fields" onSubmit={submit} autoComplete="off">
          {login.fields.map((f) => (
            <Field key={f.name} label={f.optional ? t("{label} (optional)", { label: t(f.label) }) : t(f.label)}>
              <TextInput value={values[f.name] ?? ""} onChange={(e) => set(f.name, e.target.value)} autoComplete="off" />
            </Field>
          ))}
          {login.choice ? (
            <Field label={t(login.choice.label)}>
              <Select
                value={values[login.choice.name] ?? login.choice.options[0]?.value ?? ""}
                onChange={(v) => set(login.choice!.name, v)}
                options={login.choice.options.map((o) => ({ value: o.value, label: t(o.label) }))}
              />
            </Field>
          ) : null}
          {login.secret ? (
            <Field label={t(login.secret.label)}>
              <TextInput type="password" value={values[login.secret.name] ?? ""} onChange={(e) => set(login.secret!.name, e.target.value)} autoComplete="off" />
            </Field>
          ) : null}
          {problem ? <p className="problem" role="alert">{problem}</p> : null}
          <Button variant="primary" type="submit" className="seal-go" disabled={busy} icon={<IconLock size={16} aria-hidden="true" />}>{busy ? t("Checking…") : t("Seal")}</Button>
        </form>
        <p className="meta seal-cancel">
          {t("Didn't expect this?")} <button type="button" className="link-button" onClick={() => void cancel()}>{t("Cancel")}</button>
        </p>
      </section>
    </div>
  );
}
