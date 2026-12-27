// Gaps: what agents, the copilot or outside clients needed and couldn't find in the model, for whoever looks
// after it, on Build's Changes tab. Several saying the same thing are one group, and each group starts a change in one
// step, with Sepia's draft of what to ask for. A system asked for in Connect comes as a gap too, but the model's drafter
// can't build a connector, so those are listed apart, and can only be dismissed. Everything comes from the `gaps` tool,
// at the reader's own clearance: a gap reported above them, or about a type or record they can't read, isn't shown or
// counted.

import { useEffect, useState } from "react";
import { manager, Refused, SignedOut, tool, type Me } from "../api";
import { describe } from "../load";
import { Link, navigate } from "../router";
import { ago, plural, typeLabel } from "../format";
import { Button, Dialog, Field, TextArea } from "../ui";
import { isConnectorRequest } from "./BuildTabs";
import { k, t } from "../i18n";

/** Words an agent wrote, which come back marked as untrusted text. */
type Said = string | { untrusted_text: string } | null | undefined;

export type GapGroup = {
  key: string;
  kind: "link" | "value" | "measure" | "action" | "type" | "other";
  type?: string | null;
  name?: string | null;
  title: string;
  reports: number;
  reporters: { id: string; kind: string }[];
  first_reported_at: string;
  last_reported_at: string;
  said: { by: string; by_kind: string; what: Said; why: Said; object?: string | null; times: number; at: string }[];
  more_said: number;
  records: string[];
  draft?: { text: string; left_out: number; model?: string | null };
  change?: { name: string; state?: string | null };
};
type Gaps = { open: GapGroup[]; drafted: GapGroup[]; reports: number };

const KIND: Record<GapGroup["kind"], string> = { link: k("Link"), value: k("Value"), measure: k("Measure"), action: k("Action"), type: k("Type"), other: k("Other") };

/** What an agent wrote, as plain text. */
function saidText(said: Said): string {
  if (!said) return "";
  return typeof said === "string" ? said : said.untrusted_text;
}

/** Who reported a gap, concisely. */
function reporter(me: Me, r: { id: string; kind: string }): string {
  if (r.kind === "copilot") return r.id === me.id ? t("Copilot (you)") : t("Copilot ({id})", { id: r.id });
  if (r.kind === "documents") return t("Documents");
  return r.id === me.id ? t("you") : r.id;
}

/** Where a record opens: its dossier in Explore. */
function recordHref(object: string): string | undefined {
  const at = object.indexOf("/");
  if (at <= 0) return undefined;
  return `/explore/${encodeURIComponent(object.slice(0, at))}/${encodeURIComponent(object.slice(at + 1))}`;
}

function recordText(object: string): string {
  const at = object.indexOf("/");
  if (at <= 0) return object;
  return `${typeLabel(object.slice(0, at))} ${object.slice(at + 1)}`;
}

function changeStatus(state?: string | null): string | null {
  if (state === "published") return t("Published");
  if (state === "abandoned") return t("Abandoned");
  return null;
}

/** Build's list of gaps, and of the systems asked for in Connect. Nothing for someone without Build. */
/** `quiet` shows nothing when nothing's reported, for Ontology's Changes, where the changes come first. */
export function GapsList({ me, onSignedOut, quiet }: { me: Me; onSignedOut: () => void; quiet?: boolean }) {
  const [state, setState] = useState<{ data?: Gaps; refused?: string; problem?: string }>({});
  const [round, setRound] = useState(0);
  const [open, setOpen] = useState<GapGroup>();
  const [more, setMore] = useState("");
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string>();
  useEffect(() => {
    let current = true;
    tool("gaps", {}).then(
      (data) => current && setState({ data: data as Gaps }),
      (error) => {
        if (!current) return;
        if (error instanceof SignedOut) onSignedOut();
        setState({ refused: error instanceof Refused ? error.code : undefined, problem: describe(error) });
      },
    );
    return () => {
      current = false;
    };
    // Read again after a group is dismissed.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [round]);
  const g = state.data;
  if (state.refused === "not_a_model_manager" || (!g && !state.problem)) return null;
  const close = () => {
    setOpen(undefined);
    setMore("");
    setProblem(undefined);
  };
  const draft = async (group: GapGroup) => {
    setBusy(true);
    setProblem(undefined);
    try {
      const started = (await manager.fromLive({ gap: group.key, more: more.trim() || undefined })) as { name: string };
      navigate(`/build/changes/${encodeURIComponent(started.name)}`);
    } catch (error) {
      if (error instanceof SignedOut) onSignedOut();
      setProblem(describe(error));
      setBusy(false);
    }
  };
  const dismiss = async (group: GapGroup) => {
    setBusy(true);
    setProblem(undefined);
    try {
      await tool("set_gap_aside", { key: group.key });
      close();
      setRound((r) => r + 1);
    } catch (error) {
      if (error instanceof SignedOut) onSignedOut();
      setProblem(describe(error));
    }
    setBusy(false);
  };
  const all = [...(g?.open ?? []), ...(g?.drafted ?? [])];
  const groups = all.filter((group) => !isConnectorRequest(group));
  const asked = all.filter(isConnectorRequest);
  if (quiet && g && !groups.length && !asked.length && !state.problem) return null;
  return (
    <div className="gaps" data-gaps>
      <div className="section-head">
        <h2 className="section-title">{t("Gaps")}</h2>
        <span className="count">{groups.length}</span>
      </div>
      {state.problem ? <p className="problem" role="alert">{state.problem}</p> : null}
      {problem && !open ? <p className="problem" role="alert">{problem}</p> : null}
      <div className="card rows" role="list" aria-label={t("Gaps")}>
        {g && groups.length === 0 ? <div className="row soft" role="listitem">{t("No open gaps.")}</div> : null}
        {groups.map((group) => {
          const why = group.said[0] ? saidText(group.said[0].why).trim() : "";
          const status = group.change ? changeStatus(group.change.state) : null;
          return (
            <div key={`${group.key}:${group.change?.name ?? ""}`} className="row" role="listitem" data-gap={group.key} data-drafted={group.change ? "" : undefined}>
              <div className="grow">
                <div className="row-title">{group.title}</div>
                <div className="row-sub">
                  {KIND[group.kind] ? t(KIND[group.kind]) : t("Gap")} · {plural(group.reports, t("report"), t("reports"))} · {group.reporters.map((r) => reporter(me, r)).join(", ")} · {ago(group.last_reported_at)}
                </div>
                {why ? <div className="row-sub gap-why">“{why}”</div> : null}
              </div>
              {group.change ? (
                <>
                  {status ? <span className="kind">{status}</span> : null}
                  <Link className="btn" href={`/build/changes/${encodeURIComponent(group.change.name)}`}>{t("Open change")}</Link>
                </>
              ) : (
                <Button onClick={() => setOpen(group)}>{t("Draft change")}</Button>
              )}
            </div>
          );
        })}
      </div>
      {asked.length ? (
        <div className="connector-requests" data-connector-requests>
          <div className="section-head">
            <h2 className="section-title">{t("Connector requests")}</h2>
            <span className="count">{asked.length}</span>
          </div>
          <div className="card rows" role="list" aria-label={t("Connector requests")}>
            {asked.map((group) => (
              <div key={group.key} className="row" role="listitem" data-gap={group.key} data-connector-request>
                <div className="grow">
                  <div className="row-title">{saidText(group.said[0]?.what).trim() || group.title}</div>
                  <div className="row-sub">
                    {plural(group.reports, t("request"), t("requests"))} · {group.reporters.map((r) => reporter(me, r)).join(", ")} · {ago(group.last_reported_at)}
                  </div>
                </div>
                <Button variant="ghost" disabled={busy} onClick={() => dismiss(group)}>{t("Dismiss")}</Button>
              </div>
            ))}
          </div>
        </div>
      ) : null}
      <Dialog
        open={!!open}
        onOpenChange={(o) => (o ? undefined : close())}
        title={open?.title ?? ""}
        wide
        footer={
          open ? (
            <>
              <Button variant="ghost" disabled={busy} onClick={() => dismiss(open)}>{t("Dismiss")}</Button>
              <span className="grow" />
              <Button onClick={close}>{t("Cancel")}</Button>
              <Button variant="primary" disabled={busy} onClick={() => draft(open)}>{busy ? t("Starting…") : t("Draft")}</Button>
            </>
          ) : null
        }
      >
        {open?.draft ? <p className="gap-draft" data-gap-draft>{open.draft.text}</p> : null}
        {open?.draft && open.draft.left_out > 0 ? <p className="meta">{t("{reports} left out (above the model's clearance).", { reports: plural(open.draft.left_out, t("report"), t("reports")) })}</p> : null}
        {open && open.said.length > 0 ? (
          <ul className="guesses gap-said" aria-label={t("Reports")}>
            {open.said.map((r, i) => {
              const why = saidText(r.why).trim();
              const href = r.object ? recordHref(r.object) : undefined;
              return (
                <li key={i}>
                  <b>{reporter(me, { id: r.by, kind: r.by_kind })}</b>
                  {r.times > 1 ? ` ${t("({n} times)", { n: r.times })}` : ""}: {saidText(r.what)}
                  {why ? <> <span className="soft">{t("Why: {why}", { why })}</span></> : null}
                  {r.object ? <> · {href ? <Link href={href}>{recordText(r.object)}</Link> : r.object}</> : null}
                </li>
              );
            })}
            {open.more_said > 0 ? <li className="soft">{plural(open.more_said, t("more report"), t("more reports"))}</li> : null}
          </ul>
        ) : null}
        <Field label={t("Additional notes (optional)")}>
          <TextArea rows={3} value={more} onChange={(e) => setMore(e.target.value)} />
        </Field>
        {problem ? <p className="problem" role="alert">{problem}</p> : null}
      </Dialog>
    </div>
  );
}
