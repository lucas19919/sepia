// A person's name as people read it, in Me: "Ida Berg" beside the sign-in name `ida`. It's kept with
// `set_name`, which only lets a person change their own, and a manager anyone's, in Settings' People.

import { useState, type FormEvent } from "react";
import { tool, type Me } from "../api";
import { useTry } from "../load";
import { rememberNames } from "../people";
import { t } from "../i18n";
import { Button, Field, TextInput, useToast } from "../ui";

export function NameSetting({ me, onSaved }: { me: Me; onSaved: () => void }) {
  const toast = useToast();
  const [name, setName] = useState(me.name ?? "");
  const { busy, problem, attempt } = useTry();
  const save = async (event: FormEvent) => {
    event.preventDefault();
    await attempt(async () => {
      const kept = (await tool("set_name", { name })) as { name?: string | null };
      rememberNames({ [me.id]: kept.name ?? null });
      toast({ text: t("Name saved.") });
      onSaved();
    });
  };
  return (
    <form className="sheet-form" onSubmit={save}>
      <Field label={t("Your name")} hint={t("Signs in as {name}", { name: me.id })}>
        <TextInput autoComplete="name" maxLength={80} value={name} onChange={(e) => setName(e.target.value)} />
      </Field>
      {problem ? <p className="problem" role="alert">{problem}</p> : null}
      <div className="connect-foot"><Button className="wide" variant="primary" type="submit" disabled={busy || name.trim() === (me.name ?? "")}>{t("Save")}</Button></div>
    </form>
  );
}
