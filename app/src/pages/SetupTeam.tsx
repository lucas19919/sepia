// Setup's last step: who else uses Sepia. Each person added gets a link of their own, to send them, on which they choose
// their password.

import { useState } from "react";
import { settings } from "../api";
import { CopyButton } from "../components/Copy";
import { levelName } from "../format";
import { t } from "../i18n";
import { useLoad, useTry } from "../load";
import { Button, Field, Problem, Select, TextInput } from "../ui";
import type { AccessRead } from "../components/AccessSettings";
import { Panel } from "./SetupFrame";

type Added = { id: string; name: string; sees: string; link: string };

export function TeamStep({ onDone, onSignedOut }: { onDone: () => void; onSignedOut: () => void }) {
  const read = useLoad<AccessRead>(() => settings.read() as Promise<AccessRead>, [], onSignedOut);
  const [name, setName] = useState("");
  const [picked, setPicked] = useState<string>();
  const [added, setAdded] = useState<Added[]>([]);
  const { busy, problem, attempt } = useTry();

  // What someone may see: one of the firm's roles, where it has any, else a level.
  const roles = read.data?.roles ?? [];
  const levels = read.data?.levels ?? [];
  const options = roles.length ? [{ value: "", label: t("Role") }, ...roles.map((r) => ({ value: r.id, label: r.name }))] : levels.map((l) => ({ value: l, label: levelName(l) }));
  // No role is picked for them, since the first one may see everything. Without roles, they start as anyone in the firm.
  const sees = picked ?? (roles.length ? "" : levels.includes("internal") ? "internal" : levels[0]) ?? "";
  const add = () =>
    attempt(async () => {
      const made = (await settings.change({ do: "add_person", name: name.trim(), ...(roles.length ? { role: sees } : { level: sees, compartments: [] }), invite: true })) as { added: string; link: string };
      setAdded((now) => [...now, { id: made.added, name: name.trim(), sees: options.find((o) => o.value === sees)?.label ?? sees, link: `${window.location.origin}${made.link}` }]);
      setName("");
    });
  return (
    <Panel at="team" title={t("Your team")} line={t("Each gets a link that works once.")} go={t("Open Sepia")} onGo={onDone}>
      <div className="setup-row">
        <Field label={t("Name")}>
          <TextInput
            autoFocus
            maxLength={80}
            value={name}
            onChange={(e) => setName(e.target.value)}
            onKeyDown={(e) => { if (e.key === "Enter" && name.trim()) { e.preventDefault(); if (sees && !busy) void add(); } }}
          />
        </Field>
        {options.length > 1 ? <Select aria-label={t("May see")} value={sees} onChange={setPicked} options={options} /> : null}
        <Button disabled={busy || !sees || !name.trim()} onClick={() => void add()}>{t("Add")}</Button>
      </div>
      <Problem>{problem ?? read.problem}</Problem>
      {added.length ? (
        <ul className="wizard-queue" aria-label={t("Your team")}>
          {added.map((a) => (
            <li key={a.id} data-added={a.id}>
              <span>
                <span className="grow">{a.name}</span>
                <span className="meta">{a.sees}</span>
                <CopyButton value={a.link}>{t("Copy link")}</CopyButton>
              </span>
            </li>
          ))}
        </ul>
      ) : null}
    </Panel>
  );
}
