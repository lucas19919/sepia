// Who gets each signal's work. A row says the signal and who has it; its sheet says what the signal means and changes
// who gets it and how many days they have. Setting it hands over the signal's unowned work.

import { useState, type FormEvent } from "react";
import { IconRoute } from "@tabler/icons-react";
import { label, plural, typePlural } from "../format";
import { t } from "../i18n";
import { Link, navigate, useSearch } from "../router";
import { Button, Combobox, Field, TextInput } from "../ui";
import type { Account, Attempt, Team } from "./AccessSettings";
import { OpenRow, SideSheet } from "./SideSheet";

export type Route = { rule: string; meaning: string; severity?: string | null; owner_kind?: string | null; owner?: string | null; due_days?: number | null };
type Owner = { value: string; label: string; hint: string };

const href = (rule?: string) => `/settings?tab=routing${rule ? `&sheet=${encodeURIComponent(rule)}` : ""}`;
const nameOf = (rule: string) => label(rule.split(".")[1] ?? rule);
const ownerOf = (route: Route) => (route.owner ? `${route.owner_kind}:${route.owner}` : "");

function RouteSheet({ route, owners, agentsOn, attempt }: { route: Route; owners: Owner[]; agentsOn: string[]; attempt: Attempt }) {
  const [owner, setOwner] = useState(ownerOf(route));
  const [days, setDays] = useState(route.due_days ? String(route.due_days) : "");
  const [problem, setProblem] = useState<string>();
  const name = nameOf(route.rule);
  const changed = owner !== ownerOf(route) || (owner !== "" && days !== (route.due_days ? String(route.due_days) : ""));
  const save = async (event: FormEvent) => {
    event.preventDefault();
    const [kind, ...id] = owner.split(":");
    const why = owner
      ? await attempt({ do: "set_routing", rule: route.rule, owner_kind: kind, owner: id.join(":"), ...(days ? { due_days: Number(days) } : {}) }, t("{rule} assigned to {owner}.", { rule: name, owner: id.join(":") }))
      : await attempt({ do: "clear_routing", rule: route.rule }, t("{rule} unassigned.", { rule: name }));
    setProblem(why);
    if (!why) navigate(href());
  };
  return (
    <SideSheet mark={<span className="glyph brand"><IconRoute size={16} aria-hidden="true" /></span>} label={name} onClose={() => navigate(href())}>
      <h2 className="h2 connect-title" data-said>{name}</h2>
      {route.meaning ? <p className="soft small mt-1" data-said>{route.meaning}</p> : null}
      <form className="sheet-form" onSubmit={save}>
        <Field label={t("Goes to")}>
          <Combobox value={owner} placeholder={t("Nobody")} options={[{ value: "", label: t("Nobody") }, ...owners]} onChange={setOwner} aria-label={t("Goes to")} />
        </Field>
        {owner ? (
          <Field label={t("Days to deal with it")}>
            <TextInput value={days} inputMode="numeric" placeholder={t("No limit")} onChange={(e) => setDays(e.target.value.replace(/\D/g, ""))} />
          </Field>
        ) : null}
        {agentsOn.length ? (
          <div className="ui-field">
            <span className="ui-label">{t("Agents on it")}</span>
            <span className="small">{agentsOn.map((a, i) => <span key={a}>{i ? ", " : null}<Link href={`/build/agents/${encodeURIComponent(a)}`}>{a}</Link></span>)}</span>
          </div>
        ) : null}
        {problem ? <p className="problem" role="alert">{problem}</p> : null}
        <div className="connect-foot"><Button type="submit" className="wide" variant="primary" disabled={!changed}>{t("Save")}</Button></div>
      </form>
    </SideSheet>
  );
}

export function RoutingSettings({ routing, accounts, teams, agents, attempt }: { routing: Route[]; accounts: Account[]; teams: Team[]; agents: { id: string; enabled: boolean; handles?: string[]; trigger?: { flags?: string[] } | null }[]; attempt: Attempt }) {
  const at = useSearch().get("sheet");
  const open = routing.find((r) => r.rule === at);
  const owners: Owner[] = [
    ...accounts.filter((a) => !a.disabled && a.kind === "person").map((a) => ({ value: `person:${a.id}`, label: a.name ?? a.id, hint: t("Person") })),
    ...teams.map((team) => ({ value: `team:${team.id}`, label: team.name, hint: t("Team") })),
    ...accounts.filter((a) => !a.disabled && a.kind === "agent").map((a) => ({ value: `agent:${a.id}`, label: a.id, hint: t("Agent") })),
  ];
  const agentsOn = (rule: string) => agents.filter((a) => a.enabled && (a.trigger ? (a.trigger.flags ?? []) : (a.handles ?? [])).includes(rule)).map((a) => a.id);
  if (routing.length === 0) return <div className="card rows"><div className="row soft small">{t("No signals in the model.")}</div></div>;
  return (
    <>
      <div className="card rows" aria-label={t("Signal routing")}>
        {routing.map((route) => {
          const has = owners.find((o) => o.value === ownerOf(route))?.label ?? route.owner;
          return (
            <OpenRow
              key={route.rule}
              data-rule={route.rule}
              title={<><span className={`severity ${route.severity ?? "low"}`} aria-hidden="true" /> <span data-said>{nameOf(route.rule)}</span></>}
              sub={typePlural(route.rule.split(".")[0])}
              end={<span className={has ? "small" : "meta"}>{has ?? t("Nobody")}{has && route.due_days ? <span className="meta"> · {plural(route.due_days, t("day"), t("days"))}</span> : null}</span>}
              onOpen={() => navigate(href(route.rule))}
            />
          );
        })}
      </div>
      {open ? <RouteSheet key={open.rule} route={open} owners={owners} agentsOn={agentsOn(open.rule)} attempt={attempt} /> : null}
    </>
  );
}
