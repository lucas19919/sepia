// Access's Directory: people and groups kept by the firm's identity provider over SCIM. A mapped group gives its role and
// clearance, and an unmapped one gives nothing.

import { useState, type FormEvent, type ReactNode } from "react";
import { access } from "../api";
import { describe, useLoad } from "../load";
import { formatDay, levelName, plural } from "../format";
import { t } from "../i18n";
import { Link, navigate, useSearch } from "../router";
import { Button, Checkbox, Dialog, Field, Problem, Select, TextInput, useToast } from "../ui";
import { accessHref } from "./AccessSettings";
import { Block, RecordFrame } from "./RecordParts";
import { RowsTable, type Col } from "./RowsTable";
import { CopyField } from "./Copy";
import { Loading } from "./Loading";

type Made = { by: string; at: string };
type Mapping = { group: string; role?: string | null; level: string; compartments: string[] };
type Group = { id: string; name: string; idp_id?: string | null; members: number };
type AccessRead = {
  scim: { from?: "env" | "sealed" | null; made?: Made | null; variable: string };
  sealing: boolean;
  how_to_seal: string;
  people: number;
  groups: Group[];
  mappings: Mapping[];
  levels: string[];
  compartments: string[];
};

/** A group in the table, mapped or not. */
type Listed = { name: string; mapping?: Mapping };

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
      <Problem>{problem}</Problem>
      {from === "env" ? null : (
        <div className="sheet-foot">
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
      <Problem>{problem}</Problem>
      <div className="sheet-foot">
        <Button type="submit" className="wide" variant="primary" disabled={!name.trim()}>{was ? t("Save") : t("Map group")}</Button>
        {was ? <Button type="button" className="wide mt-2" variant="ghost" onClick={() => void send({ do: "unmap_group", group: was.group }, (done) => t("Unmapped {group}: {lowered} lowered.", { group: was.group, lowered: done.lowered ?? 0 }))}>{t("Remove")}</Button> : null}
      </div>
    </form>
  );
}

/** Access's Directory: provisioning over SCIM, then each group and what it gives, a row leading to its own page. `frame`
 * puts it under Access's own head. */
export function DirectoryView({ roles, onChanged, onSignedOut, frame }: { roles: { id: string; name: string }[]; onChanged?: () => void; onSignedOut?: () => void; frame: (body: ReactNode) => ReactNode }) {
  const read = useLoad<AccessRead>(() => access.read(), [], onSignedOut);
  const sheet = useSearch().get("sheet") ?? "";
  if (read.problem) return frame(<Problem className="mb-4">{read.problem}</Problem>);
  const r = read.data;
  if (!r) return frame(<Loading as="facts" />);
  const changed = () => {
    read.reload();
    onChanged?.();
  };
  const members = (group: string) => r.groups.find((g) => [g.name.toLowerCase(), g.idp_id?.toLowerCase()].includes(group.toLowerCase()))?.members;
  const unmapped = r.groups.filter((g) => !r.mappings.some((m) => [g.name.toLowerCase(), g.idp_id?.toLowerCase()].includes(m.group.toLowerCase())));
  const rows: Listed[] = [...r.mappings.map((m) => ({ name: m.group, mapping: m })), ...unmapped.map((g) => ({ name: g.name }))];
  const roleName = (id?: string | null) => (id ? (roles.find((x) => x.id === id)?.name ?? id) : undefined);
  const group = sheet.startsWith("group:") ? rows.find((x) => x.name === sheet.slice("group:".length)) : undefined;
  if (group || sheet === "map") {
    return (
      <RecordFrame
        data-loaded
        title={group?.name ?? t("Map group")}
        sub={group ? t("Group") : undefined}
        moves={<Button onClick={() => navigate(accessHref("directory"))}>{t("Cancel")}</Button>}
        main={<Block title={t("Access")}><div className="block-form" data-editing=""><GroupForm key={group?.name} r={r} group={group?.name} roles={roles} onChanged={changed} /></div></Block>}
      />
    );
  }
  const cols: Col<Listed>[] = [
    { key: "name", label: t("Group"), by: (x) => x.name, cell: (x) => <Link href={accessHref(`group:${x.name}`)}>{x.name}</Link> },
    { key: "gives", label: t("Clearance"), cell: (x) => (x.mapping ? gives(x.mapping) : t("Gives nothing")) },
    { key: "role", label: t("Role"), by: (x) => roleName(x.mapping?.role), cell: (x) => roleName(x.mapping?.role) },
    { key: "people", label: t("People"), number: true, by: (x) => members(x.name), cell: (x) => members(x.name) },
  ];
  return frame(
    <div data-loaded data-directory className="cards">
      <Block title={t("SCIM")} data-setting="scim"><div className="block-form"><Provisioning r={r} onChanged={changed} /></div></Block>
      {rows.length ? <RowsTable label={t("Groups")} rows={rows} cols={cols} rowKey={(x) => x.name} rowName={(x) => x.name} onOpen={(x) => navigate(accessHref(`group:${x.name}`))} empty={null} /> : null}
    </div>,
  );
}
