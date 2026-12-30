// Who handles what: every signal, how many records it's open on, and who deals with it, picked in its line: a person, a
// team, an agent, or a new agent made for it. An agent that starts on a signal deals with it while nobody else is
// picked. Picking someone hands them the signal's unowned work.

import { formatNumber, label, plural, typePlural } from "../format";
import { t } from "../i18n";
import { useLoad } from "../load";
import { navigate } from "../router";
import { Select, useToast, type Option } from "../ui";
import type { Account, Attempt, Team } from "./AccessSettings";
import { exploreCounts } from "./ExploreFrame";
import { SettingPage, type Setting } from "./SettingForm";

export type Route = { rule: string; meaning: string; severity?: string | null; owner_kind?: string | null; owner?: string | null; due_days?: number | null };
type Agent = { id: string; enabled: boolean; handles?: string[]; trigger?: { flags?: string[] } | null };

const NEW = "new";
const DAYS = [1, 2, 3, 5, 7, 14, 30];
const typeOfRule = (rule: string) => rule.split(".")[0];
const nameOf = (rule: string) => label(rule.split(".")[1] ?? rule);
const ownerOf = (route: Route) => (route.owner ? `${route.owner_kind}:${route.owner}` : "");

export function RoutingPage({ title, routing, accounts, teams, agents, attempt }: { title: string; routing: Route[]; accounts: Account[]; teams: Team[]; agents: Agent[]; attempt: Attempt }) {
  const toast = useToast();
  const counts = useLoad(exploreCounts, []).data;
  const waiting = (rule: string) => counts?.signals.find((s) => `${s.type}.${s.rule}` === rule)?.total ?? 0;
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
  const settings = routing.slice().sort((a, b) => waiting(b.rule) - waiting(a.rule)).map((route): Setting => {
    const n = waiting(route.rule);
    return {
      id: route.rule,
      part: t("Signals"),
      name: nameOf(route.rule),
      icon: <span className={`sig ${route.severity ?? "low"}`}><i /></span>,
      note: <span title={route.meaning}>{[typePlural(typeOfRule(route.rule)), n ? t("{n} waiting", { n: formatNumber(n) }) : ""].filter(Boolean).join(" · ")}</span>,
      control: (
        <>
          <Select aria-label={`${nameOf(route.rule)}, ${t("Handled by")}`} value={ownerOf(route)} options={owners(route)} onChange={(owner) => pick(route, owner)} />
          {/* Only someone picked has a time to deal with it. */}
          {route.owner ? <Select aria-label={`${nameOf(route.rule)}, ${t("Time to deal with it")}`} value={route.due_days ? String(route.due_days) : ""} options={days(route)} onChange={(due) => void save(route, ownerOf(route), Number(due))} /> : null}
        </>
      ),
    };
  });
  return <SettingPage title={title} settings={settings} />;
}
