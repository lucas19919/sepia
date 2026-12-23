// Build's Agents tab: every agent, what it did this week, and the agents a model suggests.

import { useState } from "react";
import { IconPlus, IconRobot, IconSparkles } from "@tabler/icons-react";
import { agents, type Me, type TypeInfo } from "../api";
import { useLoad } from "../load";
import { Link, navigate, useSearch } from "../router";
import { label, typePlural } from "../format";
import { t } from "../i18n";
import { Button } from "../ui";
import { BuildShell } from "../components/BuildTabs";
import { type Agent, triggerWords } from "./AgentShared";
import { NewAgentDialog } from "./AgentNew";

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
  const [filter, setFilter] = useState<"all" | "active" | "suggested">("all");
  const [creating, setCreating] = useState<{ open: boolean; suggest?: string; handles?: string[] }>(() =>
    initialCreate ? { open: true, ...initialCreate } : { open: false },
  );
  const all = listed.data?.agents ?? [];
  const suggested = listed.data ? suggestions(me, all.flatMap((a) => ("flags" in (a.trigger ?? { flags: a.handles }) ? a.handles : []))) : [];
  const closeModal = () => {
    setCreating({ open: false });
    if (initialCreate) navigate("/build/agents");
  };
  const make = (
    <Button variant="primary" size="s" icon={<IconPlus size={14} aria-hidden="true" />} onClick={() => setCreating({ open: true })}>
      {t("New agent")}
    </Button>
  );
  const showActive = filter === "all" || filter === "active";
  const showSuggested = filter === "all" || filter === "suggested";
  return (
    <BuildShell at="agents" title={t("Agents")} loaded={Boolean(listed.data || listed.problem)} actions={make}>
      {listed.problem ? <p className="problem">{listed.problem}</p> : null}
      {!listed.data ? <div className="skeleton tall" aria-label={t("Loading")} /> : null}
      {listed.data && all.length > 0 && suggested.length > 0 ? (
        <div className="connect-filter">
          <div className="connect-chips" role="group" aria-label={t("Filter agents")}>
            {([
              ["all", t("All")],
              ["active", t("Active ({n})", { n: all.length })],
              ["suggested", t("Suggested ({n})", { n: suggested.length })],
            ] as const).map(([id, text]) => (
              <button key={id} type="button" className={`connect-chip${filter === id ? " on" : ""}`} aria-pressed={filter === id} onClick={() => setFilter(id)}>{text}</button>
            ))}
          </div>
        </div>
      ) : null}
      {listed.data && all.length === 0 && suggested.length === 0 ? (
        <div className="card rows">
          <div className="row soft small">{t("No agents yet.")}</div>
        </div>
      ) : null}
      {listed.data && (all.length > 0 || suggested.length > 0) ? (
        <div className="setup-board" aria-label={t("Agents")}>
          {showActive && all.map((a) => (
            <Link key={a.id} href={`/build/agents/${a.id}`} className="bento-tile setup-tile no-underline">
              <span className="glyph">
                <IconRobot size={16} color={a.enabled ? "var(--brand)" : "var(--ink-3)"} aria-hidden="true" />
              </span>
              {a.enabled ? <span className="bento-on">{t("Active")}</span> : <span className="setup-flag"><span className="meta">{t("Paused")}</span></span>}
              <span className="setup-tile-text">
                <span className="bento-name">{a.id}</span>
                <span className="setup-tile-state">{t("{n} resolved", { n: a.week?.dealt_with ?? 0 })} · {triggerWords(a)}</span>
              </span>
            </Link>
          ))}
          {showSuggested && suggested.map((s) => (
            <button
              key={s.key}
              type="button"
              className="bento-tile setup-tile"
              onClick={() => setCreating({ open: true, suggest: s.key })}
            >
              <span className="glyph">
                <IconSparkles size={16} color="var(--brand)" aria-hidden="true" />
              </span>
              <span className="setup-tile-text">
                <span className="bento-name">{label(s.rule)}</span>
                <span className="setup-tile-state">{typePlural(s.type.name)} · {s.actions.map((a) => label(a.name)).join(", ")}</span>
              </span>
            </button>
          ))}
        </div>
      ) : null}
      <NewAgentDialog
        key={creating.suggest ?? "blank"}
        open={creating.open}
        me={me}
        suggest={creating.suggest}
        initialHandles={creating.handles}
        onClose={closeModal}
        onCreated={(newId) => {
          setCreating({ open: false });
          listed.reload();
          navigate(`/build/agents/${encodeURIComponent(newId)}`);
        }}
        onSignedOut={onSignedOut}
      />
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
