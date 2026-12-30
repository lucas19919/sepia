// Ontology's Changes and Versions. Each change waiting on the
// model is a card. A small one that only adds, a new type or new fields, lists its fields and who can read them, and is
// approved and published right there through the change's own steps; any other opens to be reviewed on its own page
// (Change.tsx). Versions are a table, one row each, with a way back to the one before the live one.

import { useState } from "react";
import { manager, type Me } from "../api";
import { describe } from "../load";
import { Link, navigate } from "../router";
import { ago, formatDay, levelName } from "../format";
import { Button, EmptyState, Problem } from "../ui";
import { GapsList } from "../components/Gaps";
import { RowsTable, type Col } from "../components/RowsTable";
import { t } from "../i18n";
import { type Change, type Changes, type Part, useTool, who, Capital, HOW } from "./ChangeShared";
import { typeWords } from "./Model";
import { approveAndPublish, modelChanged } from "./Change";
import { Loading } from "../components/Loading";

type Found = { data?: Changes; problem?: string; reload: () => void };
type Waiting = Changes["waiting"][number];

const changePath = (name: string) => `/build/changes/${encodeURIComponent(name)}`;

/** The changes waiting on the model, then the gaps reported in it. */
export function OntologyChanges({ me, onSignedOut, found }: { me: Me; onSignedOut: () => void; found: Found }) {
  const c = found.data;
  return (
    <div className="cards" data-changes>
      <Problem>{found.problem}</Problem>
      {!c && !found.problem ? <Loading as="plain" n={3} card /> : null}
      {c && c.waiting.length === 0 ? <EmptyState>{t("No changes in progress.")}</EmptyState> : null}
      {c?.waiting.map((w) => <ChangeCard key={w.name} me={me} waiting={w} onSignedOut={onSignedOut} onDone={found.reload} />)}
      <GapsList me={me} onSignedOut={onSignedOut} quiet />
    </div>
  );
}

/** What a change says of itself in a line: how it was started, by whom, and when. */
export function startedLine(me: Me, w: Waiting): string {
  const how = HOW[w.how] ? t(HOW[w.how]) : t("Change#noun");
  const by = w.drafted_with ? t("{with}, as {who}", { with: w.drafted_with, who: who(me, w.started_by) }) : who(me, w.started_by);
  return [how, by, ago(w.started_at)].join(" · ");
}

/** What a change adds when all it does is add new types, with their own actions, or new fields to types: the types,
 * whose fields are listed, and every part, which approving approves. Nothing when it does more, when it isn't drafted,
 * or when it waits on something only its own page shows. */
function onlyAdds(c: Change): { types: Part[]; parts: Part[] } | null {
  if (c.published || c.state !== "drafted" || c.working || c.failed || c.compiles === false) return null;
  if (c.kind === "rollback" || c.kind === "app" || c.kind === "watch") return null;
  if (c.writes_to_review?.length || c.touches?.above || c.touches?.breaks.length) return null;
  const parts = c.parts.filter((p) => p.change !== "unchanged");
  const types = parts.filter((p) => p.kind === "type");
  if (!types.length || types.length > 3 || parts.some((p) => p.widens)) return null;
  // Each line of a type adds a field, or says what a new type is and who may see it. A link, a rule or a worked-out
  // value is more. A new type's own actions, such as making one, come with it.
  const fieldsOnly = (p: Part) => (p.change === "new" || p.change === "changed") && p.lines.every((l) => l.mark === "+" && (l.field || !l.from));
  const born = new Set(types.filter((p) => p.change === "new").map((p) => p.type ?? p.part));
  const its = (p: Part) => p.kind === "action" && p.change === "new" && Boolean(p.type && born.has(p.type));
  if (!types.every(fieldsOnly) || !parts.every((p) => p.kind === "type" || its(p))) return null;
  return types.some((p) => p.lines.some((l) => l.field)) ? { types, parts } : null;
}

function ChangeCard({ me, waiting: w, onSignedOut, onDone }: { me: Me; waiting: Waiting; onSignedOut: () => void; onDone: () => void }) {
  // Only a drafted change can be small enough to approve here, so only one is read in full.
  const ready = w.state === "drafted" && !w.working && w.parts > 0;
  const full = useTool<Change>("change", { name: w.name }, ready ? `${w.name}:${w.changed_at}` : undefined, onSignedOut);
  const adds = full.data ? onlyAdds(full.data) : null;
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string>();

  if (!adds) {
    return (
      <article className="card build-change closed" data-change={w.name}>
        <div className="grow">
          <h3 className="h3"><Link href={changePath(w.name)}>{w.title}</Link></h3>
          <p className="row-sub">{startedLine(me, w)}</p>
        </div>
        {w.working ? <span className="kind">{t("Drafting")}</span> : null}
        <Link className="btn" href={changePath(w.name)}>{t("Review")}</Link>
      </article>
    );
  }

  // Approves each part this change adds that isn't approved yet, then publishes, through the change's own steps.
  const publish = async () => {
    setBusy(true);
    setProblem(undefined);
    try {
      await approveAndPublish(full.data!);
      modelChanged();
      onDone();
    } catch (error) {
      setProblem(describe(error));
      setBusy(false);
      // It may have changed since it was shown.
      full.reload();
    }
  };
  const readers = [...new Set(adds.types.map((p) => p.needs))].join(", ");
  // One type says what it adds, as the mock does; more keep the change's own title.
  const only = adds.types.length === 1 ? adds.types[0] : undefined;
  const fields = only ? only.lines.filter((l) => l.field).length : 0;
  const title = !only
    ? w.title
    : only.change === "new"
      ? fields === 1 ? t("Add {name}, with one field", { name: only.name }) : t("Add {name}, with {n} fields", { name: only.name, n: fields })
      : fields === 1 ? t("Add a field to {name}", { name: only.name }) : t("Add {n} fields to {name}", { name: only.name, n: fields });

  return (
    <article className="card build-change" data-change={w.name} data-inline="">
      <header>
        <h3 className="h3"><Link href={changePath(w.name)}>{title}</Link></h3>
        <p className="row-sub">{startedLine(me, w)}</p>
      </header>
      {adds.types.map((p) => (
        <div key={p.part} className="stack-2">
          {adds.types.length > 1 ? <h4 className="row-title">{p.name}</h4> : null}
          <ul className="build-fields" aria-label={t("Fields")}>
            {p.lines.filter((l) => l.field).map((l) => (
              <li key={l.field!.name}>
                <span>{l.field!.name}</span>
                <span className="meta">{typeWords(l.field!.kind, Array(l.field!.values).fill(""))}</span>
              </li>
            ))}
          </ul>
        </div>
      ))}
      <Problem>{problem}</Problem>
      <footer className="build-change-foot">
        <span data-readers>{t("Who can read: {level}", { level: levelName(readers) })}</span>
        <Button variant="primary" disabled={busy} onClick={publish}>{busy ? t("Publishing…") : t("Approve and publish")}</Button>
      </footer>
    </article>
  );
}

/** The versions the model has been, newest first: the live one, and a way back to the one before it, which is as far
 * as the engine rolls back in one step. */
export function OntologyVersions({ me, found }: { me: Me; found: Found }) {
  const [busy, setBusy] = useState<number>();
  const [problem, setProblem] = useState<string>();
  const c = found.data;
  const live = c?.versions.find((v) => v.live)?.number;
  const rollBack = async (to: number) => {
    setBusy(to);
    setProblem(undefined);
    try {
      const started = (await manager.fromLive({ roll_back: to })) as { name: string; published?: { error?: string } | null };
      if (started.published && !started.published.error) {
        modelChanged();
        found.reload();
        setBusy(undefined);
      } else {
        navigate(changePath(started.name));
      }
    } catch (error) {
      setProblem(describe(error));
      setBusy(undefined);
    }
  };
  if (!c) return found.problem ? <Problem>{found.problem}</Problem> : <Loading as="table" card />;
  const cols: Col<Changes["versions"][number]>[] = [
    { key: "number", label: t("Version"), by: (v) => v.number, cell: (v) => `v${v.number}` },
    { key: "title", label: t("Change"), said: true, cell: (v) => (v.change ? <Link href={changePath(v.change)}>{v.title}</Link> : v.title) },
    { key: "who", label: t("Published by"), cell: (v) => <Capital text={v.published_by === me.id ? t("You") : who(me, v.published_by)} /> },
    { key: "when", label: t("Published"), by: (v) => v.published_at, cell: (v) => formatDay(v.published_at) },
    {
      key: "state",
      label: t("State"),
      cell: (v) =>
        v.live ? (
          <span className="kind ok">{t("Live")}</span>
        ) : v.latest ? (
          <span className="meta">{t("Pending sync")}</span>
        ) : live !== undefined && v.number === live - 1 && c.versions[0]?.number === live ? (
          <Button variant="ghost" size="s" disabled={busy !== undefined} onClick={() => rollBack(v.number)}>{t("Roll back")}</Button>
        ) : null,
    },
  ];
  return (
    <>
      <Problem>{problem}</Problem>
      <RowsTable label={t("Versions")} fill rows={c.versions} cols={cols} rowKey={(v) => String(v.number)} rowName={(v) => `v${v.number}`} attr="data-version" empty={t("No published versions.")} />
    </>
  );
}
