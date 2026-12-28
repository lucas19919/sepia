// Access's Directory: people and groups kept by the firm's identity provider over SCIM. A mapped group gives its role and
// clearance, and an unmapped one gives nothing.

import { useState, type FormEvent } from "react";
import { IconKey, IconUsersGroup } from "@tabler/icons-react";
import { access } from "../api";
import { describe, useLoad } from "../load";
import { formatDay, levelName, plural } from "../format";
import { t } from "../i18n";
import { navigate, useSearch } from "../router";
import { Button, Checkbox, Dialog, Field, Section, Select, TextInput, useToast } from "../ui";
import { accessHref } from "./AccessSettings";
import { SettingRows, SideSheet, type SettingItem } from "./SideSheet";
import { CopyField } from "./Copy";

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
  const level = t("Up to {level}", { level: levelName(m.level) });
  return m.compartments.length ? `${level} · ${m.compartments.join(", ")}` : level;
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
      ? t("Made by {name} on {date}, sealed", { name: r.scim.made.by, date: formatDay(r.scim.made.at) })
      : t("No token yet, so SCIM is off");
  return (
    <div className="sheet-form" data-scim={from ?? "off"}>
      <p className="soft small mb-0">{state}</p>
      {!r.sealing && from !== "env" ? <p className="soft small mb-0">{r.how_to_seal}</p> : null}
      <CopyField label={t("SCIM address")} value={address} />
      {r.people ? <p className="soft small mb-0">{t("{people} from the provider, in {groups}.", { people: plural(r.people, t("person"), t("people")), groups: plural(r.groups.length, t("group"), t("groups")) })}</p> : null}
      {problem ? <p className="problem" role="alert">{problem}</p> : null}
      {from === "env" ? null : (
        <div className="connect-foot">
          <Button className="wide" variant="primary" disabled={!r.sealing} onClick={() => (from ? setConfirming("rotate") : void run("rotate"))}>{from ? t("Make a new token") : t("Make a token")}</Button>
          {from ? <Button className="wide mt-2" variant="ghost" onClick={() => setConfirming("remove")}>{t("Stop SCIM")}</Button> : null}
        </div>
      )}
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
          {shown ? <CopyField label={t("SCIM token")} value={shown} /> : null}
          <CopyField label={t("SCIM address")} value={address} />
        </div>
      </Dialog>
    </div>
  );
}

/** What one group gives its members, in its sheet: a new one's name first, and the way to give nothing again. */
function GroupForm({ r, group, roles, onChanged }: { r: AccessRead; group?: string; roles: { id: string; name: string }[]; onChanged: () => void }) {
  const was = r.mappings.find((m) => m.group === group);
  const [name, setName] = useState(group ?? "");
  const [level, setLevel] = useState(was?.level ?? r.levels[0] ?? "");
  const [compartments, setCompartments] = useState(was?.compartments ?? []);
  const [role, setRole] = useState(was?.role ?? "");
  const [problem, setProblem] = useState<string>();
  const toast = useToast();
  const send = async (body: Record<string, unknown>, said: (done: { raised?: number; lowered?: number }) => string) => {
    setProblem(undefined);
    try {
      toast({ text: said(await access.change(body)) });
      onChanged();
      navigate(accessHref("directory"));
    } catch (error) {
      setProblem(describe(error));
    }
  };
  const submit = (event: FormEvent) => {
    event.preventDefault();
    void send({ do: "map_group", group: name.trim(), level, compartments, role: role || null }, (done) => t("Mapped {group}: {raised} raised, {lowered} lowered.", { group: name.trim(), raised: done.raised ?? 0, lowered: done.lowered ?? 0 }));
  };
  return (
    <form className="sheet-form" onSubmit={submit}>
      {group === undefined ? (
        <Field label={t("Group")} hint={t("Its name or id, as your identity provider has it.")}>
          <TextInput value={name} onChange={(e) => setName(e.target.value)} placeholder={t("Finance")} autoComplete="off" />
        </Field>
      ) : null}
      <Field label={t("Highest clearance it gives")}>
        <Select value={level} onChange={setLevel} options={r.levels.map((l) => ({ value: l, label: t("Up to {level}", { level: levelName(l) }) }))} />
      </Field>
      {r.compartments.length ? (
        <div className="ui-field">
          <span className="ui-label">{t("Compartments")}</span>
          <div className="card connect-checks" role="group" aria-label={t("Compartments")}>
            {r.compartments.map((c) => (
              <div key={c} className="connect-check"><Checkbox label={c} checked={compartments.includes(c)} onChange={() => setCompartments((all) => (all.includes(c) ? all.filter((x) => x !== c) : [...all, c]))} /></div>
            ))}
          </div>
        </div>
      ) : null}
      <Field label={t("Role")}>
        <Select value={role} onChange={setRole} options={[{ value: "", label: t("No role") }, ...roles.map((x) => ({ value: x.id, label: x.name }))]} />
      </Field>
      {problem ? <p className="problem" role="alert">{problem}</p> : null}
      <div className="connect-foot">
        <Button type="submit" className="wide" variant="primary" disabled={!name.trim()}>{was ? t("Save") : t("Map group")}</Button>
        {was ? <Button type="button" className="wide mt-2" variant="ghost" onClick={() => void send({ do: "unmap_group", group: was.group }, (done) => t("Unmapped {group}: {lowered} lowered.", { group: was.group, lowered: done.lowered ?? 0 }))}>{t("Remove")}</Button> : null}
      </div>
    </form>
  );
}

/** Access's Directory: provisioning over SCIM, each group and what it gives, and mapping another. */
export function DirectoryView({ roles, onChanged, onSignedOut }: { roles: { id: string; name: string }[]; onChanged?: () => void; onSignedOut?: () => void }) {
  const read = useLoad<AccessRead>(() => access.read(), [], onSignedOut);
  const mapping = useSearch().get("sheet") === "map";
  if (read.problem) return <p className="problem mb-4" role="alert">{read.problem}</p>;
  const r = read.data;
  if (!r) return <div className="skeleton tall" aria-label={t("Loading")} />;
  const changed = () => {
    read.reload();
    onChanged?.();
  };
  const glyph = <span className="glyph brand"><IconUsersGroup size={16} aria-hidden="true" /></span>;
  const members = (group: string) => r.groups.find((g) => [g.name.toLowerCase(), g.idp_id?.toLowerCase()].includes(group.toLowerCase()))?.members;
  const unmapped = r.groups.filter((g) => !r.mappings.some((m) => [g.name.toLowerCase(), g.idp_id?.toLowerCase()].includes(m.group.toLowerCase())));
  const group = (name: string, state: string): SettingItem => {
    const count = members(name);
    return {
      id: `group:${name}`,
      name,
      state,
      end: count === undefined ? undefined : <span className="meta">{plural(count, t("person"), t("people"))}</span>,
      mark: glyph,
      body: <GroupForm r={r} group={name} roles={roles} onChanged={changed} />,
    };
  };
  const role = (id?: string | null) => (id ? (roles.find((x) => x.id === id)?.name ?? id) : undefined);
  const href = (id?: string) => accessHref(id ?? "directory");
  const scim: SettingItem = {
    id: "scim",
    name: t("SCIM"),
    state: r.scim.from ? t("People come from your provider") : t("Off"),
    mark: <span className="glyph brand"><IconKey size={16} aria-hidden="true" /></span>,
    body: <Provisioning r={r} onChanged={changed} />,
  };
  const groups = [
    ...r.mappings.map((m) => group(m.group, [gives(m), role(m.role)].filter(Boolean).join(" · "))),
    ...unmapped.map((g) => group(g.name, t("Gives nothing"))),
  ];
  return (
    <div data-loaded data-directory>
      <Section><SettingRows label={t("Directory")} items={[scim]} href={href} /></Section>
      {groups.length ? <Section title={t("Groups")}><SettingRows label={t("Groups")} items={groups} href={href} /></Section> : null}
      {mapping ? (
        <SideSheet mark={glyph} label={t("Map group")} onClose={() => navigate(href())}>
          <h2 className="h2 connect-title">{t("Map group")}</h2>
          <GroupForm r={r} roles={roles} onChanged={changed} />
        </SideSheet>
      ) : null}
    </div>
  );
}
