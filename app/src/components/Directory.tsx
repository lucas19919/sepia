// Access's Directory: the firm's identity provider keeps people and groups here over SCIM, signed in
// with a token Sepia makes, shows once and seals, and each group the provider names maps to a role and the most its
// members are cleared for. Once a group is mapped, the provider's people are cleared for exactly what their mapped
// groups give together, and an unmapped group gives nothing. Only someone who may manage sees this, and every look and
// change is on the record.

import { useState, type FormEvent } from "react";
import { IconCopy, IconKey, IconPlus, IconTrash, IconUsersGroup } from "@tabler/icons-react";
import { access } from "../api";
import { describe, useLoad } from "../load";
import { levelName, plural } from "../format";
import { t } from "../i18n";
import { Button, Checkbox, Combobox, Dialog, EmptyState, Field, Section, Select, TextInput, useToast } from "../ui";

type Made = { by: string; at: string };
type Mapping = { group: string; role?: string | null; level: string; compartments: string[] };
type Group = { id: string; name: string; idp_id?: string | null; members: number };
export type AccessRead = {
  scim: { from?: "env" | "sealed" | null; made?: Made | null; variable: string };
  sealing: boolean;
  how_to_seal: string;
  people: number;
  groups: Group[];
  mappings: Mapping[];
  levels: string[];
  compartments: string[];
};

/** What a mapping gives, in words. */
function gives(m: Mapping): string {
  const level = t("Up to {level}", { level: m.level });
  return m.compartments.length ? `${level} · ${m.compartments.join(", ")}` : level;
}

function CopyLine({ label, value }: { label: string; value: string }) {
  const toast = useToast();
  return (
    <Field label={label}>
      <div className="setup-copy">
        <TextInput className="grow mono" readOnly value={value} aria-label={label} onFocus={(e) => e.target.select()} />
        <Button icon={<IconCopy size={14} aria-hidden="true" />} onClick={() => void navigator.clipboard?.writeText(value).then(() => toast({ text: t("Copied.") }), () => undefined)}>{t("Copy")}</Button>
      </div>
    </Field>
  );
}

/** The SCIM token: where it comes from, making a new one, which is shown once, and stopping SCIM. */
function Provisioning({ r, onChanged }: { r: AccessRead; onChanged: () => void }) {
  const [shown, setShown] = useState<string>();
  const [confirming, setConfirming] = useState<"rotate" | "remove">();
  const [problem, setProblem] = useState<string>();
  const toast = useToast();
  const address = `${window.location.origin}/scim/v2`;
  const from = r.scim.from;
  const run = async (what: "rotate" | "remove") => {
    setProblem(undefined);
    try {
      const done = await access.change({ do: what === "rotate" ? "rotate_scim_token" : "remove_scim_token" });
      setConfirming(undefined);
      if (what === "rotate") setShown(done.token);
      else toast({ text: t("SCIM is stopped.") });
      onChanged();
    } catch (error) {
      setProblem(describe(error));
      setConfirming(undefined);
    }
  };
  const state = from === "env"
    ? t("Set where Sepia runs, in {variable}", { variable: r.scim.variable })
    : from === "sealed" && r.scim.made
      ? t("Made by {name} on {date}, sealed", { name: r.scim.made.by, date: r.scim.made.at.slice(0, 10) })
      : t("No token yet, so SCIM is off");
  return (
    <Section title={t("Provisioning")} meaning={t("SCIM 2.0 sync. Deactivating a user revokes sessions and tokens immediately.")}>
      {problem ? <p className="problem mb-4" role="alert">{problem}</p> : null}
      <div className="card rows" data-scim={from ?? "off"}>
        <div className="row">
          <span className="glyph"><IconKey size={16} aria-hidden="true" /></span>
          <span className="grow">
            <span className="strong">{t("SCIM token")}</span> <span className="quiet t-s">{state}</span>
          </span>
          {from === "env" ? null : (
            <>
              <Button size="s" variant={from ? "ghost" : "primary"} disabled={!r.sealing} onClick={() => (from ? setConfirming("rotate") : void run("rotate"))}>{from ? t("Make a new token") : t("Make a token")}</Button>
              {from ? <Button size="s" variant="ghost" icon={<IconTrash size={14} />} label={t("Stop SCIM")} onClick={() => setConfirming("remove")} /> : null}
            </>
          )}
        </div>
        {!r.sealing && from !== "env" ? <div className="row soft small">{r.how_to_seal}</div> : null}
        <div className="row">
          <span className="grow"><CopyLine label={t("SCIM address")} value={address} /></span>
        </div>
        <div className="row soft small">{t("{people} from the provider, in {groups}.", { people: plural(r.people, t("person"), t("people")), groups: plural(r.groups.length, t("group"), t("groups")) })}</div>
      </div>
      <Dialog
        open={Boolean(confirming)}
        onOpenChange={(open) => !open && setConfirming(undefined)}
        title={confirming === "remove" ? t("Stop SCIM?") : t("Make a new token?")}
        footer={
          <>
            <Button variant="ghost" onClick={() => setConfirming(undefined)}>{t("Cancel")}</Button>
            <Button variant="primary" onClick={() => confirming && void run(confirming)}>{confirming === "remove" ? t("Stop SCIM") : t("Make a new token")}</Button>
          </>
        }
      >
        <p>{confirming === "remove" ? t("The token is deleted, and the provider can't change anyone here until you make a new one.") : t("The token the provider has now stops working at once. Give it the new one straight away.")}</p>
      </Dialog>
      <Dialog
        open={Boolean(shown)}
        onOpenChange={(open) => !open && setShown(undefined)}
        title={t("Your SCIM token")}
        footer={<Button variant="primary" onClick={() => setShown(undefined)}>{t("Done")}</Button>}
      >
        <div className="ui-form">
          <p>{t("Copy it into your identity provider now. It isn't shown again.")}</p>
          {shown ? <CopyLine label={t("SCIM token")} value={shown} /> : null}
          <CopyLine label={t("SCIM address")} value={address} />
        </div>
      </Dialog>
    </Section>
  );
}

/** A form for mapping one group, in a dialog off the section's button. */
function MapGroup({ r, roles, onChanged }: { r: AccessRead; roles: { id: string; name: string }[]; onChanged: () => void }) {
  const blank = { group: "", level: r.levels[0] ?? "", compartments: [] as string[], role: "" };
  const [open, setOpen] = useState(false);
  const [form, setForm] = useState(blank);
  const [problem, setProblem] = useState<string>();
  const toast = useToast();
  const toggle = (next: boolean) => {
    setOpen(next);
    setProblem(undefined);
    if (next) setForm(blank);
  };
  const submit = async (event: FormEvent) => {
    event.preventDefault();
    try {
      const done = await access.change({ do: "map_group", group: form.group.trim(), level: form.level, compartments: form.compartments, role: form.role || null });
      toast({ text: t("Mapped {group}: {raised} raised, {lowered} lowered.", { group: form.group.trim(), raised: done.raised ?? 0, lowered: done.lowered ?? 0 }) });
      onChanged();
      toggle(false);
    } catch (error) {
      setProblem(describe(error));
    }
  };
  const known = r.groups.filter((g) => !r.mappings.some((m) => m.group.toLowerCase() === g.name.toLowerCase()));
  return (
    <>
      <Button size="s" icon={<IconPlus size={14} aria-hidden="true" />} onClick={() => toggle(true)}>{t("Map group")}</Button>
      <Dialog
        open={open}
        onOpenChange={toggle}
        title={t("Map group")}
        footer={
          <>
            <Button variant="ghost" onClick={() => toggle(false)}>{t("Cancel")}</Button>
            <Button type="submit" form="map-group" variant="primary" disabled={!form.group.trim()}>{t("Map group")}</Button>
          </>
        }
      >
        <form id="map-group" className="ui-form" onSubmit={submit}>
          {problem ? <p className="problem" role="alert">{problem}</p> : null}
          <Field label={t("Group")} hint={t("Its name or id, as your identity provider has it.")}>
            <div className="setup-copy">
              <TextInput className="grow" value={form.group} onChange={(e) => setForm({ ...form, group: e.target.value })} placeholder={t("Finance")} aria-label={t("Group")} autoComplete="off" autoFocus />
              {known.length ? (
                <Combobox
                  value=""
                  onChange={(g) => g && setForm({ ...form, group: g })}
                  options={known.map((g) => ({ value: g.name, label: g.name }))}
                  searchPlaceholder={t("Find group")}
                  empty={t("No match")}
                  trigger={<Button variant="ghost" size="s">{t("From the provider")}</Button>}
                />
              ) : null}
            </div>
          </Field>
          <Field label={t("Highest clearance it gives")}>
            <Select value={form.level} onChange={(level) => setForm({ ...form, level })} options={r.levels.map((l) => ({ value: l, label: t("Up to {level}", { level: levelName(l) }) }))} />
          </Field>
          {r.compartments.length ? (
            <div className="ui-field">
              <span className="ui-label">{t("Compartments")}</span>
              <div className="settings-compartments" role="group" aria-label={t("Compartments")}>
                {r.compartments.map((c) => (
                  <Checkbox key={c} label={c} checked={form.compartments.includes(c)} onChange={() => setForm({ ...form, compartments: form.compartments.includes(c) ? form.compartments.filter((x) => x !== c) : [...form.compartments, c] })} />
                ))}
              </div>
            </div>
          ) : null}
          <Field label={t("Role")}>
            <Select value={form.role} onChange={(role) => setForm({ ...form, role })} options={[{ value: "", label: t("No role") }, ...roles.map((x) => ({ value: x.id, label: x.name }))]} />
          </Field>
        </form>
      </Dialog>
    </>
  );
}

/** Groups: each mapping, and the provider's groups that map to nothing yet. */
function Groups({ r, roles, onChanged }: { r: AccessRead; roles: { id: string; name: string }[]; onChanged: () => void }) {
  const toast = useToast();
  const [problem, setProblem] = useState<string>();
  const unmap = async (group: string) => {
    setProblem(undefined);
    try {
      const done = await access.change({ do: "unmap_group", group });
      toast({ text: t("Unmapped {group}: {lowered} lowered.", { group, lowered: done.lowered ?? 0 }) });
      onChanged();
    } catch (error) {
      setProblem(describe(error));
    }
  };
  const roleName = (id?: string | null) => (id ? roles.find((x) => x.id === id)?.name ?? id : null);
  const members = (group: string) => r.groups.find((g) => g.name.toLowerCase() === group.toLowerCase() || g.idp_id?.toLowerCase() === group.toLowerCase())?.members;
  const unmapped = r.groups.filter((g) => !r.mappings.some((m) => [g.name.toLowerCase(), g.idp_id?.toLowerCase()].includes(m.group.toLowerCase())));
  return (
    <Section
      title={t("Groups")}
      meaning={r.mappings.length ? t("Users inherit the combined clearance of their mapped groups.") : undefined}
      actions={<MapGroup r={r} roles={roles} onChanged={onChanged} />}
    >
      {problem ? <p className="problem mb-4" role="alert">{problem}</p> : null}
      {r.mappings.length || unmapped.length ? (
        <div className="card rows" data-mappings={r.mappings.length}>
          {r.mappings.map((m) => {
            const count = members(m.group);
            return (
              <div key={m.group} className="row settings-role" data-group={m.group}>
                <span className="settings-team-name">
                  <span className="strong">{m.group}</span> {count === undefined ? null : <span className="quiet t-s">{plural(count, t("person"), t("people"))}</span>}
                </span>
                <span className="grow">
                  {gives(m)}
                  {roleName(m.role) ? <span className="quiet"> · {t("Role: {role}", { role: roleName(m.role) ?? "" })}</span> : null}
                </span>
                <Button variant="ghost" size="s" icon={<IconTrash size={14} />} label={t("Unmap {group}", { group: m.group })} onClick={() => void unmap(m.group)} />
              </div>
            );
          })}
          {unmapped.map((g) => (
            <div key={g.id} className="row soft" data-group={g.name}>
              <span className="settings-team-name">
                <span className="strong">{g.name}</span> <span className="quiet t-s">{plural(g.members, t("person"), t("people"))}</span>
              </span>
              <span className="grow quiet">{t("Gives nothing")}</span>
            </div>
          ))}
        </div>
      ) : (
        <EmptyState icon={<IconUsersGroup size={20} />}>{t("No mapped groups yet.")}</EmptyState>
      )}
    </Section>
  );
}

/** Access's Directory: provisioning over SCIM, and what each group gives. */
export function DirectoryView({ roles, onChanged, onSignedOut }: { roles: { id: string; name: string }[]; onChanged?: () => void; onSignedOut?: () => void }) {
  const read = useLoad<AccessRead>(() => access.read(), [], onSignedOut);
  if (read.problem) return <p className="problem mb-4" role="alert">{read.problem}</p>;
  const r = read.data;
  if (!r) return <div className="quiet">{t("Loading…")}</div>;
  const changed = () => {
    read.reload();
    onChanged?.();
  };
  return (
    <div data-loaded data-directory>
      <Provisioning r={r} onChanged={changed} />
      <Groups r={r} roles={roles} onChanged={changed} />
    </div>
  );
}
