// Who gets each signal's work. A row says the signal and who has it, and its page says what the signal means and changes
// who gets it and how many days they have. Setting it hands over the signal's unowned work.

import { useState, type FormEvent } from "react";
import { label, typePlural } from "../format";
import { t } from "../i18n";
import { Link, navigate, useSearch } from "../router";
import { Button, Combobox, Field, PageHead, Problem, TextInput } from "../ui";
import type { Account, Attempt, Team } from "./AccessSettings";
import { Block, EditBlock, FactLine, RecordFrame } from "./RecordParts";
import { RowsTable, type Col } from "./RowsTable";

export type Route = { rule: string; meaning: string; severity?: string | null; owner_kind?: string | null; owner?: string | null; due_days?: number | null };
type Owner = { value: string; label: string; hint: string };

const href = (rule?: string) => `/settings?tab=routing${rule ? `&sheet=${encodeURIComponent(rule)}` : ""}`;
const nameOf = (rule: string) => label(rule.split(".")[1] ?? rule);
const ownerOf = (route: Route) => (route.owner ? `${route.owner_kind}:${route.owner}` : "");

function RouteForm({ route, owners, attempt, onDone }: { route: Route; owners: Owner[]; attempt: Attempt; onDone: () => void }) {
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
    if (!why) onDone();
  };
  return (
    <form className="sheet-form" onSubmit={save}>
      <Field label={t("Goes to")}>
        <Combobox value={owner} placeholder={t("Nobody")} options={[{ value: "", label: t("Nobody") }, ...owners]} onChange={setOwner} aria-label={t("Goes to")} />
      </Field>
      {owner ? (
        <Field label={t("Days to deal with it")}>
          <TextInput value={days} inputMode="numeric" placeholder={t("No limit")} onChange={(e) => setDays(e.target.value.replace(/\D/g, ""))} />
        </Field>
      ) : null}
      <Problem>{problem}</Problem>
      <div className="sheet-foot"><Button type="submit" className="wide" variant="primary" disabled={!changed}>{t("Save")}</Button></div>
    </form>
  );
}

/** One signal on its own page: who gets its work, what it means and which agents deal with it. */
function RoutePage({ route, owners, agentsOn, attempt }: { route: Route; owners: Owner[]; agentsOn: string[]; attempt: Attempt }) {
  const [editing, setEditing] = useState(false);
  const type = route.rule.split(".")[0];
  const owner = owners.find((o) => o.value === ownerOf(route))?.label ?? route.owner;
  return (
    <RecordFrame
      data-loaded
      inside={href()}
      title={nameOf(route.rule)}
      sub={`${t("Signal")} · ${typePlural(type)}`}
      main={
        <EditBlock title={t("Routing")} open={editing} onOpen={setEditing} form={<RouteForm route={route} owners={owners} attempt={attempt} onDone={() => setEditing(false)} />}>
          <FactLine name={t("Goes to")}>{owner ?? t("Nobody")}</FactLine>
          {owner ? <FactLine name={t("Days to deal with it")}>{route.due_days ?? t("No limit")}</FactLine> : null}
          {agentsOn.map((a) => <FactLine key={a} name={t("Agent on it")} href={`/build/agents/${encodeURIComponent(a)}`}>{a}</FactLine>)}
        </EditBlock>
      }
      side={
        <Block title={t("Details")} className="record-details" data-said>
          {route.meaning ? <p className="block-text">{route.meaning}</p> : null}
          <FactLine name={t("Type")} href={`/build/model/${encodeURIComponent(type)}`}>{typePlural(type)}</FactLine>
          {route.severity ? <FactLine name={t("Severity")}>{label(route.severity)}</FactLine> : null}
        </Block>
      }
    />
  );
}

/** Every signal and who gets its work, a row leading to its page. */
export function RoutingPage({ routing, accounts, teams, agents, attempt }: { routing: Route[]; accounts: Account[]; teams: Team[]; agents: { id: string; enabled: boolean; handles?: string[]; trigger?: { flags?: string[] } | null }[]; attempt: Attempt }) {
  const at = useSearch().get("sheet");
  const owners: Owner[] = [
    ...accounts.filter((a) => !a.disabled && a.kind === "person").map((a) => ({ value: `person:${a.id}`, label: a.name ?? a.id, hint: t("Person") })),
    ...teams.map((team) => ({ value: `team:${team.id}`, label: team.name, hint: t("Team") })),
    ...accounts.filter((a) => !a.disabled && a.kind === "agent").map((a) => ({ value: `agent:${a.id}`, label: a.id, hint: t("Agent") })),
  ];
  const agentsOn = (rule: string) => agents.filter((a) => a.enabled && (a.trigger ? (a.trigger.flags ?? []) : (a.handles ?? [])).includes(rule)).map((a) => a.id);
  const open = routing.find((route) => route.rule === at);
  if (open) return <RoutePage key={open.rule} route={open} owners={owners} agentsOn={agentsOn(open.rule)} attempt={attempt} />;
  const ownerName = (route: Route) => owners.find((o) => o.value === ownerOf(route))?.label ?? route.owner ?? undefined;
  const cols: Col<Route>[] = [
    { key: "signal", label: t("Signal"), by: (x) => nameOf(x.rule), cell: (x) => <><Link href={href(x.rule)}>{nameOf(x.rule)}</Link></> },
    { key: "type", label: t("Type"), by: (x) => typePlural(x.rule.split(".")[0]), cell: (x) => typePlural(x.rule.split(".")[0]) },
    { key: "severity", label: t("Severity"), by: (x) => ["low", "medium", "high"].indexOf(x.severity ?? "low"), cell: (x) => <span className={`sig ${x.severity ?? "low"}`}><i />{label(x.severity ?? "low")}</span> },
    { key: "owner", label: t("Goes to"), by: ownerName, cell: (x) => ownerName(x) ?? <span className="same">{t("Nobody")}</span> },
    { key: "agents", label: t("Agents"), cell: (x) => agentsOn(x.rule).join(", ") },
    { key: "days", label: t("Days"), number: true, by: (x) => x.due_days ?? undefined, cell: (x) => x.due_days },
  ];
  return (
    <div className="page list-page" data-loaded>
      <PageHead title={t("Routing")} />
      <RowsTable label={t("Signal routing")} fill rows={routing} cols={cols} rowKey={(x) => x.rule} rowName={(x) => nameOf(x.rule)} attr="data-rule" onOpen={(x) => navigate(href(x.rule))} empty={t("No signals in the model.")} />
    </div>
  );
}
