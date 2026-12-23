// An app's `thread` view, for a person who works in it all day: three panes, the mailboxes and queues, the
// threads, and the open thread. The mailboxes are the `mailboxes` read's, the reader's own and the shared ones they may
// open; with none, one "All threads" lists the type's records through `query`. The queues are the standard
// `Threadable` states. A thread is read through `thread` at the reader's clearance: each message's HTML is shown in a
// sandboxed frame that runs nothing and loads nothing, with its remote images blocked until the reader asks, and its
// trackers always gone. What the agents proposed from it waits for a person's Approve, and a drafted reply for their
// Send, which then has a window in which it can be stopped. Beside it, the records it's linked to and theirs.
//
// Nothing here knows any app: the entry, the type's properties, actions and links, and the two reads say it all. A
// thread the reader may not read isn't listed or counted, and a value they may not read is withheld.

import { useEffect, useRef, useState } from "react";
import { IconArrowLeft, IconDots, IconInbox, IconUser, IconUsers } from "@tabler/icons-react";
import { SignedOut, tool, type Me, type TypeInfo } from "../api";
import type { AppEntry } from "../apps";
import { describe, useLoad } from "../load";
import type { Live } from "../events";
import { ago, formatStamp, label } from "../format";
import { t } from "../i18n";
import { Button, Dialog, Menu, TextInput } from "../ui";
import { Value } from "../components/Value";
import { forThePage } from "../components/DecisionView";
import type { Run } from "../components/Runs";
import { plain } from "../threads";
import { QUEUES, CLOSED, MOST, type Fields, type Row, type Mailbox, type ThreadRead, type Pane, type Mode, linkedObject, runId, queueName, oneLinks } from "./ThreadShared";
import { RecordChip, OpenThread } from "./ThreadMessages";
import { RunWindow } from "./ThreadDrafts";
import { LinkDialog } from "./ThreadComposer";

export function ThreadPlace({ me, type, entry, made, onSignedOut }: { me: Me; type: TypeInfo; entry: AppEntry; made: number; onSignedOut: () => void }) {
  const [box, setBox] = useState<string>();
  const [queue, setQueue] = useState<string>();
  const [selected, setSelected] = useState<string>();
  const [pane, setPane] = useState<Pane>("list");
  const [search, setSearch] = useState("");
  const [shortcuts, setShortcuts] = useState(false);
  const [composing, setComposing] = useState<{ mode: Mode; text?: string; replaces?: number }>();
  const [linking, setLinking] = useState(false);
  const [closing, setClosing] = useState<{ object: string; run: number; title: unknown }[]>([]);
  const [problem, setProblem] = useState<string>();
  const [round, setRound] = useState(0);
  const searchRef = useRef<HTMLInputElement>(null);

  const actions = new Set((entry.actions ?? []).map((a) => a.name).filter((n) => type.actions.some((x) => x.name === n)));
  const links = oneLinks(type);
  const columns = (entry.columns ?? []).map((c) => c.path).filter((p) => p !== type.title);
  // The chip beside a thread: the entry's first enum column that isn't the state.
  const chipColumn = (entry.columns ?? []).find((c) => c.path !== "state" && c.kind === "enum")?.path;
  const states = type.members.find((m) => m.name === "state")?.values ?? Object.keys(QUEUES);
  const live: Live = { kinds: ["records", "runs"], types: [type.name] };

  const boxes = useLoad<Mailbox[]>(
    // Where Sepia runs no mail server, or has no mailboxes yet, there are none, and the type's threads are listed whole.
    {
      key: `thread boxes ${type.name}`,
      load: () =>
        tool("mailboxes", {}).then(
          (r: { mailboxes?: Mailbox[] }) => r.mailboxes ?? [],
          (error) => {
            if (error instanceof SignedOut) throw error;
            return [];
          },
        ),
    },
    [made],
    onSignedOut,
  );
  const mailboxes = boxes.data ?? [];
  const current = box ?? mailboxes[0]?.address ?? "";

  const listed = useLoad<Row[]>({
    key: `thread list ${type.name} ${current}`,
    load: async () => {
      // Which list it is waits for the mailboxes.
      if (!boxes.data) return [];
      if (current) {
        const read = (await tool("mailboxes", { address: current })) as { threads?: { object: string; title: unknown; last?: string | null; messages?: number; fields?: Fields }[] };
        return (read.threads ?? [])
          .filter((r) => r.object.startsWith(`${type.name}/`))
          .map((r) => ({ object: r.object, title: r.title, fields: { last_message_at: r.last, message_count: r.messages, ...(r.fields ?? {}) } }));
      }
      const fields = Array.from(new Set([...columns, "state", "correspondent", ...links]));
      const read = (await tool("query", { type: type.name, fields: fields.filter((f) => type.members.some((m) => m.name === f)), sort: entry.sort?.by, descending: entry.sort ? entry.sort.descending : undefined, limit: MOST })) as { records: Row[] };
      return read.records;
    },
  }, [type.name, current, made, round, boxes.data ? "read" : "reading"], onSignedOut, { live });
  const shut = new Set(closing.map((c) => c.object));
  const all = (listed.data ?? []).slice().sort((a, b) => String(b.fields.last_message_at ?? "").localeCompare(String(a.fields.last_message_at ?? "")));
  const stateOf = (r: Row) => (shut.has(r.object) ? CLOSED : String(r.fields.state ?? ""));
  const shownQueue = queue ?? states[0] ?? "";
  const needle = search.trim().toLowerCase();
  const rows = all.filter((r) => stateOf(r) === shownQueue && (!needle || `${plain(r.title)} ${plain(r.fields.correspondent)}`.toLowerCase().includes(needle)));
  const active = rows.find((r) => r.object === selected) ?? (selected ? all.find((r) => r.object === selected) : undefined) ?? rows[0];

  const thread = useLoad<ThreadRead | null>(
    () => (active ? (tool("thread", { object: active.object }) as Promise<ThreadRead>) : Promise.resolve(null)),
    [active?.object ?? "", round, made],
    onSignedOut,
    { live },
  );

  const open = (object: string | undefined) => {
    setSelected(object);
    setComposing(undefined);
    setLinking(false);
    setProblem(undefined);
    if (object) setPane("read");
  };

  const done = async () => {
    if (!active || !actions.has("close")) return;
    setProblem(undefined);
    const at = rows.findIndex((r) => r.object === active.object);
    const next = rows[at + 1] ?? rows[at - 1];
    try {
      const ran = (await tool("run_action", { object: active.object, action: "close", params: {}, reason: t("Done from the thread"), key: crypto.randomUUID() })) as Run;
      if (ran.state === "scheduled" || ran.state === "pending") setClosing((c) => [...c, { object: active.object, run: runId(ran), title: active.title }]);
      setSelected(next && next.object !== active.object ? next.object : undefined);
      setComposing(undefined);
      setRound((n) => n + 1);
    } catch (error) {
      setProblem(describe(error));
    }
  };

  // The keys a person triages with, each ignored while they type in a field or a dialog is open.
  const keys = useRef({ rows, active, done, compose: (mode: Mode) => setComposing({ mode }), link: () => setLinking(true) });
  keys.current = { rows, active, done, compose: (mode: Mode) => { if (active) { setComposing({ mode }); setPane("read"); } }, link: () => { if (active) setLinking(true); } };
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (!forThePage(event)) return;
      const { rows, active, done, compose, link } = keys.current;
      const at = rows.findIndex((r) => r.object === active?.object);
      const key = event.key;
      if (key === "j") open(rows[Math.min(at + 1, rows.length - 1)]?.object);
      else if (key === "k") open(rows[Math.max(at - 1, 0)]?.object);
      else if (key === "e") void done();
      else if (key === "r") compose("reply");
      else if (key === "a") compose("all");
      else if (key === "f") compose("forward");
      else if (key === "l") link();
      else if (key === "/") searchRef.current?.focus();
      else return;
      event.preventDefault();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  const boxName = current || t("All threads");
  const countIn = (state: string) => all.filter((r) => stateOf(r) === state).length;
  const mine = mailboxes.filter((m) => m.mine);
  const shared = mailboxes.filter((m) => !m.mine);
  const boxItem = (m: Mailbox | undefined) => {
    const address = m?.address ?? "";
    return (
      <button
        key={address || "all"}
        type="button"
        className={`tp-box${address === current ? " on" : ""}`}
        data-mailbox={address || "all"}
        aria-current={address === current ? "true" : undefined}
        onClick={() => {
          setBox(address);
          setSelected(undefined);
          setComposing(undefined);
          setPane("list");
        }}
      >
        {m ? m.mine ? <IconUser size={16} aria-hidden="true" /> : <IconUsers size={16} aria-hidden="true" /> : <IconInbox size={16} aria-hidden="true" />}
        <span className="tp-box-name">{m ? m.address : t("All threads")}</span>
        {m?.threads ? <span className="count">{m.threads}</span> : null}
      </button>
    );
  };

  return (
    <section aria-label={t(entry.label)} data-view="thread" className="tp">
      <div className="tp-bar">
        <TextInput
          ref={searchRef}
          type="search"
          className="tp-search"
          value={search}
          onChange={(e) => setSearch(e.target.value)}
          placeholder={t("Search threads")}
          aria-label={t("Search threads")}
        />
        <span className="grow" />
        <Menu
          label={t("More")}
          trigger={<Button variant="ghost" icon={<IconDots size={16} aria-hidden="true" />} label={t("More")} data-more />}
          items={[{ label: t("Shortcuts"), onSelect: () => setShortcuts(true) }]}
        />
      </div>
      <div className="tp-grid" data-pane={pane}>
        <nav className="tp-pane tp-boxes" aria-label={t("Mailboxes")}>
          {mailboxes.length === 0 ? (
            boxItem(undefined)
          ) : (
            <>
              {mine.length ? <p className="subnav-heading">{t("Mine")}</p> : null}
              {mine.map(boxItem)}
              {shared.length ? <p className="subnav-heading tp-group">{t("Shared")}</p> : null}
              {shared.map(boxItem)}
            </>
          )}
          <p className="subnav-heading tp-group">{t("Queues")}</p>
          {states.map((s) => (
            <button
              key={s}
              type="button"
              className={`tp-box${s === shownQueue ? " on" : ""}`}
              data-queue={s}
              aria-current={s === shownQueue ? "true" : undefined}
              onClick={() => {
                setQueue(s);
                setSelected(undefined);
                setComposing(undefined);
                setPane("list");
              }}
            >
              <span className="tp-box-name">{queueName(s)}</span>
              <span className="count">{listed.data ? countIn(s) : ""}</span>
            </button>
          ))}
        </nav>

        <section className="tp-pane tp-list" aria-label={t("Threads")}>
          <div className="tp-list-head">
            <Button variant="ghost" className="tp-m-only" icon={<IconArrowLeft size={16} aria-hidden="true" />} label={t("Mailboxes")} onClick={() => setPane("boxes")} />
            <div className="grow min-w-0">
              <div className="h3 mt-0 mb-0">{queueName(shownQueue)}</div>
              <div className="meta truncate">{boxName}</div>
            </div>
            <span className="meta">{listed.data ? rows.length : ""}</span>
          </div>
          {closing.map((c) => (
            <div className="tp-closing" key={c.run}>
              <RunWindow
                id={c.run}
                going={<>{t("Done#thread")}: <Value value={c.title} /></>}
                gone={t("Done.")}
                onSettled={(state) => {
                  setClosing((all) => all.filter((x) => x.run !== c.run));
                  setRound((n) => n + 1);
                  if (state === "stopped") setSelected(c.object);
                }}
              />
            </div>
          ))}
          {listed.problem ? <p className="problem tp-pad">{listed.problem}</p> : null}
          {(listed.loading && !listed.data) || !boxes.data ? <p className="meta tp-pad">{t("Loading…")}</p> : null}
          {rows.map((r) => {
            const record = links.map((l) => linkedObject(r.fields[l])).find(Boolean);
            const chip = chipColumn ? r.fields[chipColumn] : undefined;
            return (
              <button
                key={r.object}
                type="button"
                className={`tp-row${r.object === active?.object ? " on" : ""}${r.fields.state === states[0] ? " tp-waiting" : ""}`}
                data-record={r.object}
                aria-current={r.object === active?.object ? "true" : undefined}
                onClick={() => open(r.object)}
              >
                <span className="tp-row-top">
                  <span className="tp-from">{plain(r.fields.correspondent) || "—"}</span>
                  {typeof r.fields.last_message_at === "string" ? <span className="meta" title={formatStamp(r.fields.last_message_at)}>{ago(r.fields.last_message_at)}</span> : null}
                </span>
                <span className="tp-subj">{plain(r.title)}</span>
                <span className="tp-tags">
                  {record ? <RecordChip object={record} /> : <span className="tp-rec none">{t("Not linked")}</span>}
                  {typeof chip === "string" && chip ? <span className="tag" data-label={chip}>{label(chip)}</span> : null}
                  {r.fields.warned === true ? <span className="tag alert">{t("Warned")}</span> : null}
                </span>
              </button>
            );
          })}
          {listed.data && boxes.data && !listed.loading && rows.length === 0 ? <p className="meta tp-pad">{t("Nothing here.")}</p> : null}
        </section>

        <section className="tp-pane tp-read" aria-label={t("Thread")}>
          <Button variant="ghost" className="tp-m-only tp-back" icon={<IconArrowLeft size={16} aria-hidden="true" />} onClick={() => setPane("list")}>
            {queueName(shownQueue)}
          </Button>
          {active ? (
            <OpenThread
              key={active.object}
              me={me}
              type={type}
              row={active}
              read={thread.data && thread.data.object === active.object ? thread.data : undefined}
              loading={thread.loading}
              problem={thread.problem ?? problem}
              mailbox={current}
              actions={actions}
              links={links}
              chip={chipColumn ? active.fields[chipColumn] : undefined}
              composing={composing}
              onCompose={(c) => setComposing(c)}
              onLink={() => setLinking(true)}
              onDone={actions.has("close") && stateOf(active) !== CLOSED ? () => void done() : undefined}
              onChanged={() => setRound((n) => n + 1)}
            />
          ) : (
            <div className="tp-empty">
              <p className="meta">{listed.data ? t("Pick a thread.") : ""}</p>
            </div>
          )}
        </section>
      </div>

      {linking && active ? <LinkDialog object={active.object} actions={[...actions].filter((a) => a.startsWith("link_"))} onClose={() => setLinking(false)} onLinked={() => { setLinking(false); setRound((n) => n + 1); }} /> : null}

      <Dialog open={shortcuts} onOpenChange={setShortcuts} title={t("Shortcuts")}>
        <dl className="tp-keys">
          <dt><kbd>j</kbd> <kbd>k</kbd></dt>
          <dd>{t("Next, previous")}</dd>
          <dt><kbd>e</kbd></dt>
          <dd>{t("Done#thread")}</dd>
          <dt><kbd>r</kbd></dt>
          <dd>{t("Reply")}</dd>
          <dt><kbd>a</kbd></dt>
          <dd>{t("Reply all")}</dd>
          <dt><kbd>f</kbd></dt>
          <dd>{t("Forward")}</dd>
          <dt><kbd>l</kbd></dt>
          <dd>{t("Link to record")}</dd>
          <dt><kbd>/</kbd></dt>
          <dd>{t("Search")}</dd>
        </dl>
      </Dialog>
    </section>
  );
}
