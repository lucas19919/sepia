// Who handles what: every signal, how many records it's open on, and who deals with it, picked in its row: a person, a
// team, an agent, or a new agent made for it. An agent that starts on a signal deals with it while nobody else is
// picked. Picking someone hands them the signal's unowned work.

import { useState } from "react";
import { formatNumber, label, plural, typePlural } from "../format";
import { t } from "../i18n";
import { useLoad } from "../load";
import { usePhone } from "../phone";
import { navigate } from "../router";
import { Field, PageHead, Select, useToast, type Option } from "../ui";
import type { Account, Attempt, Team } from "./AccessSettings";
import { exploreCounts } from "./ExploreFrame";
import { RowsTable, type Col } from "./RowsTable";
import { SideSheet } from "./SideSheet";

export type Route = { rule: string; meaning: string; severity?: string | null; owner_kind?: string | null; owner?: string | null; due_days?: number | null };
type Agent = { id: string; enabled: boolean; handles?: string[]; trigger?: { flags?: string[] } | null };

const NEW = "new";
const DAYS = [1, 2, 3, 5, 7, 14, 30];
const typeOfRule = (rule: string) => rule.split(".")[0];
const nameOf = (rule: string) => label(rule.split(".")[1] ?? rule);
const ownerOf = (route: Route) => (route.owner ? `${route.owner_kind}:${route.owner}` : "");

export function RoutingPage({ routing, accounts, teams, agents, attempt }: { routing: Route[]; accounts: Account[]; teams: Team[]; agents: Agent[]; attempt: Attempt }) {
  const phone = usePhone();
  const toast = useToast();
  const [at, setAt] = useState<string>();
  const counts = useLoad(exploreCounts, []).data;
  const waiting = (rule: string) => counts?.signals.find((s) => `${s.type}.${s.rule}` === rule)?.total;
  const agentsOn = (rule: string) => agents.filter((a) => a.enabled && (a.trigger ? (a.trigger.flags ?? []) : (a.handles ?? [])).includes(rule)).map((a) => a.id);

  const owners = (route: Route): Option[] => {
    const on = agentsOn(route.rule);
    const named = (kind: string, id: string, name: string, hint: string): Option => ({ value: `${kind}:${id}`, label: name, hint });
    return [
      { value: "", label: on.length ? on.join(", ") : t("Nobody"), hint: on.length ? t("Agent") : undefined },
      ...accounts.filter((a) => !a.disabled && a.kind === "person").map((a) => named("person", a.id, a.name ?? a.id, t("Person"))),
      ...teams.map((team) => named("team", team.id, team.name, t("Team"))),
      ...accounts.filter((a) => a.kind === "agent" && !a.disabled && (!on.includes(a.id) || route.owner === a.id)).map((a) => named("agent", a.id, a.id, t("Agent"))),
      ...(on.length ? [] : [{ value: NEW, label: t("New agent") }]),
    ];
  };
  const days = (route: Route): Option[] => [
    { value: "", label: t("No limit") },
    ...[...new Set([...DAYS, ...(route.due_days ? [route.due_days] : [])])].sort((a, b) => a - b).map((n) => ({ value: String(n), label: plural(n, t("day"), t("days")) })),
  ];
  const said = (options: Option[], value: string) => options.find((o) => o.value === value)?.label;

  const save = async (route: Route, owner: string, due?: number | null) => {
    const [kind, ...id] = owner.split(":");
    const why = await attempt(owner
      ? { do: "set_routing", rule: route.rule, owner_kind: kind, owner: id.join(":"), ...(due ? { due_days: due } : {}) }
      : { do: "clear_routing", rule: route.rule });
    if (why) toast({ text: why });
  };
  const pick = (route: Route, owner: string) => {
    if (owner === NEW) return navigate(`/build/agents/new?handles=${encodeURIComponent(route.rule)}`);
    void save(route, owner, route.due_days);
  };
  const who = (route: Route, held?: { open: boolean; onOpenChange: (open: boolean) => void }) => (
    <Select aria-label={`${nameOf(route.rule)}, ${t("Handled by")}`} value={ownerOf(route)} options={owners(route)} onChange={(owner) => pick(route, owner)} {...held} />
  );
  const by = (route: Route) => (
    <Select aria-label={`${nameOf(route.rule)}, ${t("Time to deal with it")}`} value={route.due_days ? String(route.due_days) : ""} options={days(route)} onChange={(n) => void save(route, ownerOf(route), Number(n))} />
  );
  const cols: Col<Route>[] = [
    { key: "signal", label: t("Signal"), cell: (x) => <span title={x.meaning}><span className={`sig ${x.severity ?? "low"}`}><i /></span>{nameOf(x.rule)}</span> },
    {
      key: "owner",
      label: t("Handled by"),
      cell: (x) => (phone ? said(owners(x), ownerOf(x)) : who(x, { open: at === x.rule, onOpenChange: (open) => setAt(open ? x.rule : undefined) })),
    },
    // Only someone picked has a time to deal with it.
    { key: "days", label: t("Time to deal with it"), cell: (x) => (x.owner ? (phone ? said(days(x), String(x.due_days ?? "")) : by(x)) : null) },
    { key: "waiting", label: t("Waiting"), number: true, cell: (x) => (waiting(x.rule) ? formatNumber(waiting(x.rule)!) : null) },
  ];
  const open = phone ? routing.find((x) => x.rule === at) : undefined;
  return (
    <div className="page list-page" data-loaded>
      <PageHead title={t("Who handles what")} />
      <RowsTable
        label={t("Who handles what")}
        fill
        rows={routing}
        cols={cols}
        rowKey={(x) => x.rule}
        rowName={(x) => nameOf(x.rule)}
        group={(x) => typePlural(typeOfRule(x.rule))}
        uncounted
        attr="data-rule"
        onOpen={(x) => setAt(x.rule)}
        empty={t("No signals in the model.")}
      />
      {open ? (
        <SideSheet title={nameOf(open.rule)} sub={typePlural(typeOfRule(open.rule))} onClose={() => setAt(undefined)}>
          <Field label={t("Handled by")}>{who(open)}</Field>
          {open.owner ? <Field label={t("Time to deal with it")}>{by(open)}</Field> : null}
          <p className="meta">{open.meaning}</p>
        </SideSheet>
      ) : null}
    </div>
  );
}
