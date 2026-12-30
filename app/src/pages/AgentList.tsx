// Build's Agents tab: every agent, and the work no agent does yet, the most waiting first. Pressing that makes an agent for it.

import { useState } from "react";
import { IconPlus, IconRobot } from "@tabler/icons-react";
import { agents, type Me, type TypeInfo } from "../api";
import { useLoad } from "../load";
import { Link, navigate, useSearch } from "../router";
import { formatNumber, label, typePlural } from "../format";
import { t } from "../i18n";
import { Button, Problem } from "../ui";
import { BuildShell } from "../components/BuildTabs";
import { type Agent, triggerWords } from "./AgentShared";
import { NewAgentSheet } from "./AgentNew";
import { exploreCounts } from "../components/ExploreFrame";
import { Loading } from "../components/Loading";
import { RowsTable, type Col } from "../components/RowsTable";

const agentPath = (agent: Agent) => `/build/agents/${encodeURIComponent(agent.id)}`;

/** Jobs the model itself suggests: a flag rule that names actions to take, which no agent handles yet. */
function suggestions(me: Me, taken: string[]): { key: string; type: TypeInfo; rule: string; meaning: string; actions: TypeInfo["actions"] }[] {
  const out = [];
  for (const type of me.catalog?.types ?? []) {
    for (const rule of type.rules ?? []) {
      const key = `${type.name}.${rule.name}`;
      const actions = type.actions.filter((a) => rule.suggests?.includes(a.name));
      if (actions.length && !taken.includes(key)) out.push({ key, type, rule: rule.name, meaning: rule.meaning, actions });
    }
  }
  return out;
}

type Row = { key: string; name: string; on: boolean; works: string; does: string; waiting?: number; week?: number; agent?: Agent };

export function AgentList({
  me,
  onSignedOut,
  initialCreate,
}: {
  me: Me;
  onSignedOut: () => void;
  initialCreate?: { suggest?: string; handles?: string[] };
}) {
  const listed = useLoad<{ agents: Agent[] }>(() => agents.list(), [], onSignedOut);
  const [creating, setCreating] = useState<{ open: boolean; suggest?: string; handles?: string[] }>(() =>
    initialCreate ? { open: true, ...initialCreate } : { open: false },
  );
  const counts = useLoad(exploreCounts, [], onSignedOut).data;
  const waiting = (handles: string[]) => counts?.signals.filter((x) => handles.includes(`${x.type}.${x.rule}`)).reduce((n, x) => n + x.total, 0);
  const all = listed.data?.agents ?? [];
  const suggested = listed.data ? suggestions(me, all.flatMap((a) => ("flags" in (a.trigger ?? { flags: a.handles }) ? a.handles : []))) : [];
  const closeSheet = () => {
    setCreating({ open: false });
    if (initialCreate) navigate("/build/agents");
  };
  const make = (
    <Button variant="primary" size="s" icon={<IconPlus size={14} aria-hidden="true" />} onClick={() => setCreating({ open: true })}>
      {t("New agent")}
    </Button>
  );
  const rows: Row[] = [
    ...all.map((a): Row => ({ key: a.id, name: a.id, on: a.enabled, works: triggerWords(a), does: [...new Set((a.may_do ?? []).map((x) => label(x.action)))].join(", "), waiting: waiting(a.handles), week: a.week?.dealt_with ?? 0, agent: a })),
    ...suggested.map((s): Row => ({ key: s.key, name: label(s.rule), on: false, works: typePlural(s.type.name), does: s.actions.map((x) => label(x.name)).join(", "), waiting: waiting([s.key]) })).sort((a, b) => (b.waiting ?? 0) - (a.waiting ?? 0)),
  ];
  const cols: Col<Row>[] = [
    {
      key: "name",
      label: t("Name"),
      by: (x) => x.name,
      cell: (x) => <><IconRobot size={14} aria-hidden="true" />{x.agent ? <Link href={agentPath(x.agent)}>{x.name}</Link> : x.name}</>,
    },
    { key: "works", label: t("Works on"), cell: (x) => <span title={x.works}>{x.works}</span> },
    { key: "does", label: t("Can do"), cell: (x) => <span title={x.does}>{x.does}</span> },
    { key: "waiting", label: t("Waiting"), number: true, by: (x) => x.waiting, cell: (x) => (x.waiting ? formatNumber(x.waiting) : null) },
    ...(all.length ? [{ key: "week", label: t("Resolved this week"), number: true, by: (x: Row) => x.week, cell: (x: Row) => (x.week === undefined ? null : formatNumber(x.week)) }] : []),
    ...(all.length ? [{ key: "state", label: t("State"), cell: (x: Row) => (x.agent ? <span className={x.on ? "kind ok" : "kind"}>{x.on ? t("Active") : t("Paused")}</span> : null) }] : []),
  ];
  return (
    <BuildShell at="agents" view="agents" list manages={me.may_manage} loaded={Boolean(listed.data || listed.problem)} actions={make}>
      <Problem>{listed.problem}</Problem>
      {listed.data ? (
        <RowsTable
          label={t("Agents")}
          fill
          rows={rows}
          cols={cols}
          rowKey={(x) => x.key}
          rowName={(x) => x.name}
          group={suggested.length ? (x) => (x.agent ? t("Agents") : t("No agent yet")) : undefined}
          attr="data-agent"
          onOpen={(x) => { if (x.agent) navigate(agentPath(x.agent)); else setCreating({ open: true, suggest: x.key }); }}
          empty={t("No agents yet.")}
        />
      ) : listed.problem ? null : <Loading as="table" />}
      {creating.open ? <NewAgentSheet
        key={creating.suggest ?? "blank"}
        me={me}
        suggest={creating.suggest}
        initialHandles={creating.handles}
        taken={all.map((a) => a.id)}
        onClose={closeSheet}
        onCreated={(newId) => {
          setCreating({ open: false });
          listed.reload();
          navigate(`/build/agents/${encodeURIComponent(newId)}`);
        }}
        onSignedOut={onSignedOut}
      /> : null}
    </BuildShell>
  );
}

export function NewAgent({ me, onSignedOut }: { me: Me; onSignedOut: () => void }) {
  const search = useSearch();
  return (
    <AgentList
      me={me}
      onSignedOut={onSignedOut}
      initialCreate={{
        suggest: search.get("suggest") ?? undefined,
        handles: search.getAll("handles"),
      }}
    />
  );
}
