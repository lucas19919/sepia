// A person's name as people read it, in Me: "Ida Berg" beside the sign-in name `ida`. It's kept with
// `set_name`, which only lets a person change their own, and a manager anyone's, in Settings' People.

import { useState, type FormEvent } from "react";
import { tool, type Me } from "../api";
import { describe } from "../load";
import { rememberNames } from "../people";
import { t } from "../i18n";
import { Button, Section, TextInput, useToast } from "../ui";

export function NameSetting({ me, onChanged }: { me: Me; onChanged?: () => void }) {
  const toast = useToast();
  const [editing, setEditing] = useState(false);
  const [name, setName] = useState(me.name ?? "");
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string>();
  const save = async (event: FormEvent) => {
    event.preventDefault();
    setBusy(true);
    setProblem(undefined);
    try {
      const kept = (await tool("set_name", { name })) as { name?: string | null };
      rememberNames({ [me.id]: kept.name ?? null });
      setEditing(false);
      toast({ text: t("Name saved.") });
      onChanged?.();
    } catch (error) {
      setProblem(describe(error));
    } finally {
      setBusy(false);
    }
  };
  return (
    <Section>
      {problem ? <p className="problem mb-3" role="alert">{problem}</p> : null}
      <div className="card rows">
        {editing ? (
          <form className="row" onSubmit={save} aria-label={t("Your name")}>
            <TextInput className="grow" autoFocus autoComplete="name" maxLength={80} aria-label={t("Your name")} value={name} onChange={(e) => setName(e.target.value)} />
            <div className="settings-row-actions">
              <Button variant="ghost" onClick={() => { setEditing(false); setName(me.name ?? ""); }}>{t("Cancel")}</Button>
              <Button variant="primary" type="submit" disabled={busy}>{t("Save")}</Button>
            </div>
          </form>
        ) : (
          <div className="row" data-my-name="">
            <div className="grow">
              <div className={`row-title${me.name ? "" : " muted"}`}>{me.name ?? t("No name yet")}</div>
              <div className="row-sub">{t("Signs in as {name}", { name: me.id })}</div>
            </div>
            <div className="settings-row-actions">
              <Button variant="ghost" size="s" onClick={() => setEditing(true)}>{me.name ? t("Change") : t("Add your name")}</Button>
            </div>
          </div>
        )}
      </div>
    </Section>
  );
}
