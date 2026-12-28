// Build's Agents tab: every agent, what it did this week, and the agents a model suggests.

import { useState } from "react";
import { IconPlus, IconRobot } from "@tabler/icons-react";
import { agents, type Me, type TypeInfo } from "../api";
import { useLoad } from "../load";
import { Link, navigate, useSearch } from "../router";
import { label, typePlural } from "../format";
import { t } from "../i18n";
import { Button } from "../ui";
import { BuildShell } from "../components/BuildTabs";
import { type Agent, triggerWords } from "./AgentShared";
import { NewAgentSheet } from "./AgentNew";
import { Loading } from "../components/Loading";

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
  const [creating, setCreating] = useState<{ open: boolean; suggest?: string; handles?: string[] }>(() =>
    initialCreate ? { open: true, ...initialCreate } : { open: false },
  );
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
  return (
    <BuildShell at="agents" view="agents" manages={me.may_manage} loaded={Boolean(listed.data || listed.problem)} actions={make}>
      {listed.problem ? <p className="problem">{listed.problem}</p> : null}
      {!listed.data ? <Loading as="tiles" /> : null}
      {listed.data && all.length === 0 && suggested.length === 0 ? (
        <div className="card rows">
          <div className="row soft small">{t("No agents yet.")}</div>
        </div>
      ) : null}
      {listed.data && (all.length > 0 || suggested.length > 0) ? (
        <div className="setup-board" aria-label={t("Agents")}>
          {all.map((a) => (
            <Link key={a.id} href={`/build/agents/${a.id}`} className="bento-tile no-underline">
              <span className={`glyph${a.enabled ? " agent" : ""}`}><IconRobot size={18} aria-hidden="true" /></span>
              {a.enabled ? <span className="bento-on">{t("Active")}</span> : <span className="setup-flag"><span className="meta">{t("Paused")}</span></span>}
              <span className="setup-tile-text">
                <span className="bento-name">{a.id}</span>
                <span className="meta truncate">{t("{n} resolved", { n: a.week?.dealt_with ?? 0 })} · {triggerWords(a)}</span>
              </span>
            </Link>
          ))}
          {suggested.map((s) => (
            <button
              key={s.key}
              type="button"
              className="bento-tile"
              onClick={() => setCreating({ open: true, suggest: s.key })}
            >
              <span className="glyph agent"><IconRobot size={18} aria-hidden="true" /></span>
              <span className="setup-flag"><span className="tile-add"><IconPlus size={14} aria-hidden="true" />{t("Add")}</span></span>
              <span className="setup-tile-text">
                <span className="bento-name">{label(s.rule)}</span>
                <span className="meta truncate">{typePlural(s.type.name)} · {s.actions.map((a) => label(a.name)).join(", ")}</span>
              </span>
            </button>
          ))}
        </div>
      ) : null}
      {creating.open ? <NewAgentSheet
        key={creating.suggest ?? "blank"}
        me={me}
        suggest={creating.suggest}
        initialHandles={creating.handles}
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
