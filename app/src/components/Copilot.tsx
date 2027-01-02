// The copilot, as a panel over any screen. Every number in an answer is one Sepia read itself, with where it came from
// underneath. What's on screen goes to Sepia apart from the question, never inside it, and Sepia reads it again at what
// the copilot's model may receive. Running what it suggests is the person's call.

import { useEffect, useRef, useState, type FormEvent, type KeyboardEvent, type MouseEvent } from "react";
import { IconChevronDown, IconExternalLink, IconHistory, IconLock, IconPin, IconPlus, IconThumbDown, IconThumbUp } from "@tabler/icons-react";
import { copilot, dashboards, tool, type Me } from "../api";
import { aboutArg, closeCopilot, onScreen, usePanel, type About } from "../copilot";
import { Link, navigate, usePath, useSearch } from "../router";
import { describe, useLoad, useTry } from "../load";
import { formatAmount, formatNumber, label, lower, typeLabel, typePlural } from "../format";
import { t } from "../i18n";
import { usePhone } from "../phone";
import { RecordLink } from "./Value";
import { ActionForm, eyesText, outcomeText } from "./Actions";
import { Button, Field, None, Problem, SheetHead, TextInput } from "../ui";
import { AnswerSource, type Fact } from "./AnswerSource";
import { Composer, useModelChoice } from "./Composer";
import { DockFull, useDock } from "./Dock";

type Suggested = { object: string; action: string; params: Record<string, unknown>; why: string; facts: Fact[]; eyes: number; allowed_now: unknown };
/** One tool call of a turn. Build's calls keep what they were asked and what they gave, to be shown; others
 * keep their name only. */
type Call = { call: string; tool: string; args?: Record<string, unknown>; ok: boolean; result?: Record<string, unknown> | null };
export type Answer = { text: string; written_as: string; facts: Fact[]; suggested?: Suggested[]; some_values_were_withheld?: boolean; capped_at?: string; on_screen_withheld?: boolean; calls?: Call[] };
/** One question and its answer. `about` is what was on screen as it was asked, while the conversation is open. */
type Turn = { question: string; answer?: Answer | null; problem?: string | null; asking?: boolean; about?: About };
type Listed = { session: number; state: string; question: string; turns: number; started_at: string };

/** Where a number came from, in words. */
function sourceText(fact: Fact): string {
  const { tool: name, args } = fact.source;
  const metric = typeof args.name === "string" ? args.name : "";
  if (name === "metric" && metric.includes(".")) {
    const [type, fn] = metric.split(".");
    const by = typeof args.group_by === "string" ? `, ${t("by {name}", { name: lower(label(args.group_by.split(".").pop() ?? args.group_by)) })}` : "";
    return t("{name} of {things}{by}", { name: label(fn), things: lower(typePlural(type)), by });
  }
  if (fact.source.part?.startsWith("Document/")) return t("A document");
  if (name === "query" && typeof args.type === "string") return t("{name} that match", { name: typePlural(args.type) });
  if (name === "compute" && typeof args.function === "string") return t("{name} of one record", { name: label(args.function) });
  if (name === "open" || name === "linked") return t("One record");
  if (name === "flags") return t("Open signals");
  if (name === "proposals" || name === "work") return t("Decisions");
  if (name === "proposal") return t("A decision");
  return label(name);
}

/** A number Sepia read, written the way the rest of the app writes numbers. It's the same value either way. */
function shownValue(fact: Fact): string {
  if (fact.source.words) return fact.shown;
  const value = fact.value;
  if (value && typeof value === "object" && "amount" in value && "currency" in value) {
    const money = value as { amount: number | string; currency: string };
    return formatAmount(money.amount, money.currency);
  }
  if (typeof value === "number") return formatNumber(value);
  return fact.shown;
}

/** The answer as it was written, with each number and quote Sepia read in place of its marker. Pressing one opens where
 * it came from under the answer. */
export function Cited({ answer }: { answer: Answer }) {
  const [open, setOpen] = useState<number>();
  const facts = new Map(answer.facts.map((f) => [f.id, f]));
  const pieces = answer.written_as.split(/(\[\[\d+\]\])/);
  const opened = open === undefined ? undefined : facts.get(open);
  return (
    <>
      <p className="answer-text">
        {pieces.map((piece, i) => {
          const marker = piece.match(/^\[\[(\d+)\]\]$/);
          const fact = marker ? facts.get(Number(marker[1])) : undefined;
          if (!fact) return <span key={i}>{piece}</span>;
          const on = open === fact.id;
          return (
            <button key={i} type="button" className={on ? "cited cite-open on" : "cited cite-open"} title={sourceText(fact)} aria-expanded={on} data-cite={fact.id} onClick={() => setOpen(on ? undefined : fact.id)}>
              {shownValue(fact)}
            </button>
          );
        })}
      </p>
      {opened ? <AnswerSource key={opened.id} fact={opened} /> : null}
    </>
  );
}

/** How a read is best drawn: one number, bars for groups, or a table of records. */
function kindOf(source: Fact["source"]): string {
  if (source.tool === "metric") return typeof source.args.group_by === "string" ? "bars" : "number";
  return "table";
}

/** Pins what one fact was read from to the person's Home, so it runs again whenever they look. */
function PinPanel({ fact, session, onClose }: { fact: Fact; session?: number; onClose: () => void }) {
  const [title, setTitle] = useState(sourceText(fact));
  const [problem, setProblem] = useState<string>();
  const [pinned, setPinned] = useState<string>();
  const pin = async (event: FormEvent) => {
    event.preventDefault();
    setProblem(undefined);
    try {
      await dashboards.pin({
        dashboard: "home",
        title: title.trim(),
        kind: kindOf(fact.source),
        source: { tool: fact.source.tool, args: fact.source.args },
        ...(session ? { session_id: session } : {}),
      });
      setPinned(t("Pinned to {name}.", { name: t("your home") }));
    } catch (error) {
      setProblem(describe(error));
    }
  };
  if (pinned) return <div className="pin-done" role="status">{pinned} <Button variant="ghost" size="s" onClick={onClose}>{t("Close")}</Button></div>;
  return (
    <form className="card pin-form" onSubmit={pin}>
      <Field label={t("Chart title")} className="pin-title">
        <TextInput value={title} onChange={(e) => setTitle(e.target.value)} />
      </Field>
      <div className="btn-row">
        <Button variant="primary" type="submit">{kindOf(fact.source) === "bars" ? t("Pin bars") : kindOf(fact.source) === "number" ? t("Pin number") : t("Pin table")}</Button>
        <Button onClick={onClose}>{t("Cancel")}</Button>
      </div>
      <Problem inline className="pin-problem">{problem}</Problem>
    </form>
  );
}

export function Sources({ facts, session }: { facts: Fact[]; session?: number }) {
  const [pinning, setPinning] = useState<number>();
  if (facts.length === 0) return null;
  // The same read can back several numbers, and it's only offered for pinning once.
  const firstOfItsRead = new Set<number>();
  const seen = new Set<string>();
  for (const fact of facts) {
    const key = JSON.stringify([fact.source.tool, fact.source.args]);
    if (!seen.has(key)) {
      seen.add(key);
      firstOfItsRead.add(fact.id);
    }
  }
  const pinnable = (fact: Fact) => firstOfItsRead.has(fact.id) && ["metric", "query", "flags"].includes(fact.source.tool);
  return (
    <ol className="sources">
      {facts.map((fact) => (
        <li key={fact.id}>
          <span className="source-value truncate">{shownValue(fact)}</span>
          <span className="grow">
            {sourceText(fact)}
            {typeof fact.source.args.filter === "string" ? <code className="filter">{fact.source.args.filter}</code> : null}
            {fact.source.objects && fact.source.objects.length > 0 ? (
              <span>
                {fact.source.objects.slice(0, 5).map((object, i) => (
                  <span key={object}>{i > 0 ? ", " : " · "}<RecordLink object={object} /></span>
                ))}
                {fact.source.objects.length > 5 ? <span className="quiet"> {t("and {n} more", { n: fact.source.objects.length - 5 })}</span> : null}
              </span>
            ) : null}
          </span>
          {pinnable(fact) && pinning !== fact.id ? (
            <Button variant="ghost" size="s" className="ml-2" icon={<IconPin size={13} aria-hidden="true" />} onClick={() => setPinning(fact.id)}>{t("Pin")}</Button>
          ) : null}
          {pinning === fact.id ? <PinPanel fact={fact} session={session} onClose={() => setPinning(undefined)} /> : null}
        </li>
      ))}
    </ol>
  );
}

function Suggestion({ suggested }: { suggested: Suggested }) {
  const [open, setOpen] = useState(false);
  const [outcome, setOutcome] = useState<string>();
  return (
    <div className="card suggestion">
      <div>
        <div className="grow">
          <div className="small strong">
            {t("Suggested: {name}", { name: label(suggested.action) })} · <RecordLink object={suggested.object} />
          </div>
          <div className="soft small">{suggested.why}</div>
          <div className="meta">
            {suggested.allowed_now === false ? t("Not allowed") : eyesText(suggested.eyes)}
          </div>
        </div>
        {!open && suggested.allowed_now !== false && !outcome ? (
          <Button onClick={() => setOpen(true)}>{suggested.eyes > 0 ? t("Propose") : t("Execute")}</Button>
        ) : null}
      </div>
      {open ? (
        <ActionForm
          object={suggested.object}
          action={suggested.action}
          initialParams={suggested.params}
          initialReason={suggested.why}
          onCancel={() => setOpen(false)}
          onDone={(state) => {
            setOpen(false);
            setOutcome(outcomeText(state));
          }}
        />
      ) : null}
      {outcome ? <p className="soft small mt-2 mb-0" role="status">{outcome}</p> : null}
    </div>
  );
}

/** Under an answer, one line: what its numbers were read from, a click away, and whether it was right, with a note when
 * it wasn't, kept at the person's clearance. */
function AnswerFoot({ facts, session, turn }: { facts: Fact[]; session?: number; turn: number }) {
  const [open, setOpen] = useState(false);
  const [saved, setSaved] = useState<"right" | "wrong" | null>(null);
  const [askingWhy, setAskingWhy] = useState(false);
  const [note, setNote] = useState("");
  const { busy, problem, attempt } = useTry();

  const send = (rating: "right" | "wrong", text = "") =>
    attempt(async () => {
      await tool("rate_answer", { session, turn, rating, ...(text.trim() ? { note: text.trim() } : {}) });
      setSaved(rating);
      setAskingWhy(false);
    });

  return (
    <>
      <div className="answer-foot">
        {facts.length ? (
          <button type="button" className="answer-sources" aria-expanded={open} onClick={() => setOpen((on) => !on)}>
            {facts.length === 1 ? t("1 source") : t("{n} sources", { n: facts.length })}
            <IconChevronDown size={14} aria-hidden="true" />
          </button>
        ) : null}
        <span className="grow" />
        {saved ? (
          <span className="meta" role="status">{saved === "right" ? t("Marked helpful.") : t("Marked wrong. Thank you.")}</span>
        ) : session ? (
          <>
            <Button variant="ghost" size="s" icon={<IconThumbUp size={16} aria-hidden="true" />} label={t("Right")} disabled={busy} onClick={() => void send("right")} />
            <Button variant="ghost" size="s" icon={<IconThumbDown size={16} aria-hidden="true" />} label={t("Wrong")} aria-pressed={askingWhy} disabled={busy} onClick={() => setAskingWhy((w) => !w)} />
          </>
        ) : null}
      </div>
      {open ? <Sources facts={facts} session={session} /> : null}
      {askingWhy ? (
        <form
          className="btn-row mt-2"
          onSubmit={(e) => {
            e.preventDefault();
            void send("wrong", note);
          }}
        >
          <TextInput className="grow" value={note} onChange={(e) => setNote(e.target.value)} placeholder={t("What was wrong? (optional)")} aria-label={t("What was wrong?")} />
          <Button type="submit" variant="primary" disabled={busy}>{t("Send")}</Button>
        </form>
      ) : null}
      <Problem className="mt-1">{problem}</Problem>
    </>
  );
}

/** A Build call's arguments, as one short line: the values it named, never more than a few. */
function callArgs(call: Call): string {
  const args = call.args ?? {};
  return Object.values(args)
    .filter((v) => typeof v === "string" || typeof v === "number")
    .slice(0, 2)
    .join(", ");
}

/** What a Build call came back with, in a few words. */
function callLine(call: Call): string {
  const r = call.result ?? {};
  if (!call.ok) return typeof r.message === "string" ? r.message : t("Refused");
  const count = (key: string) => (Array.isArray(r[key]) ? (r[key] as unknown[]).length : undefined);
  switch (call.tool) {
    case "list_packs":
      return count("apps") !== undefined ? t("{n} packs", { n: count("apps")! }) : t("Done");
    case "list_connectors":
      return count("systems") !== undefined ? t("{n} ways", { n: count("systems")! }) : t("Done");
    case "list_changes":
      return count("waiting") !== undefined ? t("{n} waiting", { n: count("waiting")! }) : t("Done");
    case "start_connect":
      return t("Sign-in link");
    case "probe_source":
      return r.ok === false ? t("Doesn't work yet") : t("Works");
    case "install_pack":
    case "edit_pack":
    case "save_pack":
      return t("Change drafted");
    case "test_pack":
      return r.ok === false ? t("Something to look at") : t("Works");
    case "build_status":
      return t("Where Build stands");
    default:
      return t("Done");
  }
}

/** Ask in Build's calls, one line each, opened on click for what came back. */
function BuildCalls({ calls }: { calls: Call[] }) {
  return (
    <div className="build-calls">
      {calls.map((c) =>
        c.result == null ? (
          <div key={c.call} className="break min-w-0"><code>{c.tool}</code></div>
        ) : (
          <details key={c.call} className="step-call" data-call={c.tool} data-ok={c.ok ? "" : undefined}>
            <summary>
              <code>{c.tool}({callArgs(c)})</code>
              <span className="quiet">{callLine(c)}</span>
            </summary>
            <pre className="card step-result">{JSON.stringify(c.result, null, 2)}</pre>
          </details>
        ),
      )}
    </div>
  );
}

/** A sealing link Ask asked for: the person opens it, and types the login there, where no model sees it. */
function SignInCard({ call }: { call: Call }) {
  const r = call.result ?? {};
  const target = r.for as { name?: string } | undefined;
  const link = typeof r.link === "string" ? r.link : "";
  // The link may be absolute, from SEPIA_PUBLIC_URL; it's opened here, in Sepia, either way.
  const path = link.replace(/^https?:\/\/[^/]+/, "");
  return (
    <section className="card build-signin" aria-label={t("Sign in to {name}", { name: target?.name ?? "" })} data-signin="">
      <span className="strong">{t("Sign in to {name}", { name: target?.name ?? "" })}</span>
      <p className="meta">{t("The AI never sees the login.")}</p>
      <div className="btn-row">
        <Button variant="primary" icon={<IconExternalLink size={14} aria-hidden="true" />} onClick={() => navigate(path)}>{t("Open sign-in")}</Button>
      </div>
    </section>
  );
}

function TurnView({ turn, session, n }: { turn: Turn; session?: number; n: number }) {

  const [started] = useState(() => Date.now());
  const [now, setNow] = useState(Date.now());
  useEffect(() => {
    if (!turn.asking) return;
    const tick = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(tick);
  }, [turn.asking]);
  const answer = turn.answer;
  return (
    <div className="stack-2">
      {turn.about ? <div className="turn-about meta">{t("About")} <AboutName about={turn.about} /></div> : null}
      <div className="bubble">{turn.question}</div>
      {turn.asking ? (
        <p className="quiet small" role="status">{t("Working… {n}s", { n: Math.round((now - started) / 1000) })}</p>
      ) : null}
      {turn.problem && !answer ? <Problem>{turn.problem}</Problem> : null}
      {answer?.calls?.some((c) => c.result != null) ? <BuildCalls calls={answer.calls} /> : null}
      {answer?.calls?.filter((c) => c.tool === "start_connect" && c.ok && c.result?.link).map((c) => <SignInCard key={c.call} call={c} />)}
      {answer ? (
        <div>
          <Cited answer={answer} />
          {answer.some_values_were_withheld ? (
            <p className="quiet note-line"><IconLock size={13} aria-hidden="true" /> {t("Some values are hidden from you.")}</p>
          ) : null}
          {answer.capped_at ? (
            <p className="quiet note-line">
              <IconLock size={13} aria-hidden="true" /> {t("Excludes data above {level}.", { level: answer.capped_at })}
            </p>
          ) : null}
          {answer.on_screen_withheld ? (
            <p className="quiet note-line">
              <IconLock size={13} aria-hidden="true" /> {t("The AI may not see what's on this screen.")}
            </p>
          ) : null}
          {answer.suggested?.map((s, i) => <Suggestion key={i} suggested={s} />)}
          <AnswerFoot facts={answer.facts} session={session} turn={n} />
        </div>
      ) : null}
    </div>
  );
}

/** One conversation: its turns, and asking the next question in it. */
function useThread(onAnswered?: (session: number | undefined) => void) {
  const [turns, setTurns] = useState<Turn[]>([]);
  const [session, setSession] = useState<number>();
  const [asking, setAsking] = useState(false);
  // A new conversation drops the answer still on its way for the last one.
  const round = useRef(0);
  const ask = async (text: string, about?: About | null, model?: string) => {
    const asked = text.trim();
    if (!asked || asking) return;
    const mine = round.current;
    setAsking(true);
    const shown = about ?? undefined;
    setTurns((all) => [...all, { question: asked, asking: true, about: shown }]);
    try {
      const reply = await copilot.ask(asked, session, about ? aboutArg(about) : undefined, model);
      if (mine !== round.current) return;
      const answered: Turn = reply.state === "answered" ? { question: asked, answer: reply, about: shown } : { question: asked, problem: reply.problem ?? t("No answer returned."), about: shown };
      setTurns((all) => [...all.slice(0, -1), answered]);
      if (reply.session) setSession(reply.session);
      onAnswered?.(reply.session ?? session);
    } catch (error) {
      if (mine !== round.current) return;
      setTurns((all) => [...all.slice(0, -1), { question: asked, problem: describe(error), about: shown }]);
    } finally {
      if (mine === round.current) setAsking(false);
    }
  };
  /** Starts over, or opens an earlier conversation with its turns. */
  const restart = (to?: { session: number; turns: Turn[] }) => {
    round.current += 1;
    setAsking(false);
    setSession(to?.session);
    setTurns(to?.turns ?? []);
  };
  return { turns, session, asking, ask, restart };
}

/** What's on screen, named the way the person sees it. */
function AboutName({ about }: { about: About }) {
  switch (about.kind) {
    case "record":
      return <RecordLink object={about.object} />;
    case "set": {
      if (!about.ids) return <>{t("the {name} in this list", { name: lower(typePlural(about.type)) })}</>;
      const n = about.ids.length;
      return <>{n === 1 ? t("this {name}", { name: lower(typeLabel(about.type)) }) : t("these {n} {name}", { n, name: lower(typePlural(about.type)) })}</>;
    }
    case "board":
      return <>{about.title ?? t("this board")}</>;
    case "decision":
      return <>{about.title ?? t("this decision")}</>;
    case "build":
      return <>{t("Build")}</>;
  }
}

/** Questions to start with, about what's on screen: Sepia's own words, so they fit any firm. */
function starters(me: Me, about: About | null): string[] {
  switch (about?.kind) {
    case "record":
      return [t("Sum this up"), t("What changed lately?"), t("What should happen next?")];
    case "set":
      return [t("Which of these need attention?"), t("What stands out here?")];
    case "board":
      return [t("What stands out here?"), t("What changed lately?")];
    case "decision":
      return [t("What should I decide?"), t("What happens if I wait?")];
    case "build":
      return [t("What's left to set up?"), t("What isn't used yet?")];
    default: {
      const type = me.catalog.types.find((x) => x.rules?.length) ?? me.catalog.types[0];
      return [t("What needs a decision today?"), ...(type ? [t("How many {things} are there?", { things: lower(typePlural(type.name)) })] : [])];
    }
  }
}

/** The copilot panel, over any screen. It opens with Ctrl+J, from Ask, and from the old copilot addresses, and keeps
 * the person's earlier conversations a click away. */
export function CopilotPanel({ me }: { me: Me }) {
  const state = usePanel();
  // What it's asked about: one thing Ask gave it, or what's on screen as the person moves. What they took away stays
  // away, and the next thing on screen is offered again.
  const [pinned, setPinned] = useState<About | null | undefined>();
  const [dropped, setDropped] = useState<string>();
  usePath();
  useSearch();
  const offered = pinned !== undefined ? pinned : (onScreen(me) ?? null);
  const about = offered && JSON.stringify(offered) !== dropped ? offered : null;
  const [question, setQuestion] = useState("");
  const [earlier, setEarlier] = useState(false);
  const [problem, setProblem] = useState<string>();
  const [listRound, setListRound] = useState(0);
  const input = useRef<HTMLTextAreaElement>(null);
  // The model the open conversation last ran on, until another is picked.
  const [held, setHeld] = useState<string>();
  const choice = useModelChoice(state.open, held);
  const end = useRef<HTMLDivElement>(null);
  const thread = useThread(() => setListRound((n) => n + 1));
  const listed = useLoad<{ sessions: Listed[] }>(() => (state.open ? copilot.list() : Promise.resolve({ sessions: [] })), [listRound, state.open]);

  const startOver = () => {
    thread.restart();
    setHeld(undefined);
  };

  const openEarlier = (session: number) => {
    setEarlier(false);
    setProblem(undefined);
    setPinned(undefined);
    copilot.read(session).then(
      (read: { turns: Turn[]; model?: string }) => {
        thread.restart({ session, turns: read.turns });
        setHeld(read.model);
      },
      (error) => setProblem(describe(error)),
    );
  };

  // Each opening says what the panel is about now: what's on screen, a draft to finish, a question to ask at once, or
  // an earlier conversation. Ask on something starts a new conversation about it.
  useEffect(() => {
    if (!state.open) return;
    setEarlier(false);
    setProblem(undefined);
    if (state.session !== undefined) {
      openEarlier(state.session);
    } else {
      if (state.fresh) startOver();
      setPinned(state.about);
      setDropped(undefined);
      if (state.draft !== undefined) setQuestion(state.draft);
      if (state.ask) void thread.ask(state.ask, state.about === undefined ? onScreen(me) : state.about, choice.name);
    }
    window.setTimeout(() => input.current?.focus(), 0);
    // Only when it's opened again.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [state.round, state.open]);

  useEffect(() => {
    end.current?.scrollIntoView({ block: "end" });
  }, [thread.turns.length, thread.asking]);

  const dock = useDock("ask");
  const phone = usePhone();
  if (!state.open) return null;
  const submit = (asked: string) => {
    setEarlier(false);
    setQuestion("");
    void thread.ask(asked, about, choice.name);
  };
  const leave = (event: KeyboardEvent) => {
    if (event.key === "Escape") {
      event.stopPropagation();
      closeCopilot();
    }
  };
  // On a phone it fills the screen, so a link in it closes it to show where it leads.
  const follow = (event: MouseEvent) => {
    if (phone && event.target instanceof Element && event.target.closest("a[href^='/']")) closeCopilot();
  };
  // Ask in Build: its tools are Build's, and what it drafts waits in Changes for a person to publish.
  const building = about?.kind === "build";
  const sessions = listed.data?.sessions ?? [];
  return (
    <aside className={`panel copilot-panel docked${dock.full ? " full" : ""}`} style={dock.full ? undefined : { width: dock.width }} aria-label={t("Ask")} onKeyDown={leave} onClick={follow}>
      {dock.grip}
      <SheetHead
        title={earlier ? t("Earlier conversations") : thread.turns[0]?.question ?? t("Ask")}
        sub={building && !earlier ? t("Build, as {name}", { name: me.id }) : null}
        onClose={closeCopilot}
      >
        <Button variant="ghost" className={earlier ? "on" : undefined} icon={<IconHistory size={16} aria-hidden="true" />} label={t("Earlier conversations")} aria-pressed={earlier} onClick={() => setEarlier((on) => !on)} />
        <Button
          variant="ghost"
          icon={<IconPlus size={16} aria-hidden="true" />}
          label={t("New conversation")}
          onClick={() => {
            setEarlier(false);
            setProblem(undefined);
            startOver();
            input.current?.focus();
          }}
        />
        <DockFull dock={dock} />
      </SheetHead>
      <>
        <div className="panel-body">
          {earlier ? (
            <nav aria-label={t("Earlier conversations")} className="stack-1">
              {sessions.length === 0 ? <None>{t("Nothing yet.")}</None> : null}
              {sessions.map((s) => (
                <button
                  key={s.session}
                  type="button"
                  className={`conversation${s.session === thread.session ? " current" : ""}${s.state === "answered" || s.state === "running" ? "" : " unanswered"}`}
                  title={s.state === "answered" || s.state === "running" ? s.question : t("{question} (no answer)", { question: s.question })}
                  onClick={() => openEarlier(s.session)}
                >
                  {s.question}
                </button>
              ))}
            </nav>
          ) : (
            <>
              {thread.turns.length === 0 && choice.name ? (
                <div className="starters">
                  {starters(me, about).map((question) => (
                    <button key={question} type="button" className="starter" onClick={() => submit(question)}>{question}</button>
                  ))}
                </div>
              ) : null}
              {thread.turns.map((turn, i) => <TurnView key={i} turn={turn} session={thread.session} n={i} />)}
              <Problem>{problem}</Problem>
              {building ? (
                <p className="meta build-mcp-line">
                  {t("Any AI you use can do this.")} <Link href="/settings?sheet=ai">{t("Connect yours")}</Link>
                </p>
              ) : null}
              <div ref={end} />
            </>
          )}
        </div>
      </>
      <Composer
        ref={input}
        me={me}
        value={question}
        onChange={setQuestion}
        onSend={() => submit(question)}
        busy={thread.asking}
        placeholder={building ? t("Ask Build to do something") : thread.session ? t("Ask a follow-up") : t("Ask anything")}
        about={about ? <AboutName about={about} /> : undefined}
        onDropAbout={() => setDropped(JSON.stringify(about))}
        choice={{ ...choice, pick: (name) => { setHeld(undefined); choice.pick(name); } }}
      />
    </aside>
  );
}
