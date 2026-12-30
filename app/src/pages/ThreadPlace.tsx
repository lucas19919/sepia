// An app's mail: its threads as any other table, one queue at a time, each opening beside the list as what was said
// (ThreadSheet). Where Sepia runs the firm's mail server, the list is one mailbox's.

import { useEffect, useState } from "react";
import { IconCheck, IconChevronDown, IconInbox, IconUser, IconUsers } from "@tabler/icons-react";
import { SignedOut, tool, type Me, type TypeInfo } from "../api";
import type { AppEntry } from "../apps";
import { useLoad } from "../load";
import { lower, typeLabel, typePlural } from "../format";
import { t } from "../i18n";
import { stateQuery, type ListState, type Row } from "../listquery";
import type { Reply } from "../reads";
import { Badge, Button, Menu, SearchField, Segmented } from "../ui";
import { PlaceBar } from "../components/ListFind";
import { RecordTable, type Asked } from "../components/RecordTable";
import { plain } from "../threads";
import { CLOSED, isClosing, keepOrder, queueName, QUEUES, useClosing, type Fields, type Mailbox } from "./ThreadShared";

/** Which mailbox and queue were last looked at, for as long as Sepia is open. */
const last: { box?: string; queue?: string } = {};
const ALL = "all";

type InBox = { object: string; title: unknown; last?: string | null; messages?: number; fields?: Fields };

export function ThreadPlace({ me, type, entry, made, state, setState, onSignedOut }: { me: Me; type: TypeInfo; entry: AppEntry; made: number; state: ListState; setState: (next: ListState) => void; onSignedOut: () => void }) {
  const [box, setBox] = useState(last.box);
  const states = type.members.find((m) => m.name === "state")?.values ?? Object.keys(QUEUES);
  const [picked, setPicked] = useState(last.queue);
  const queue = picked && states.includes(picked) ? picked : states[0] ?? "";
  useEffect(() => {
    Object.assign(last, { box, queue: picked });
  }, [box, picked]);
  const closing = useClosing();
  const about = (entry.columns ?? []).find((c) => c.path !== "state" && c.kind === "enum")?.path;
  // The queue says whose turn it is, so no column does.
  const columns = (entry.columns ?? []).map((c) => c.path).filter((p) => p !== type.title && p !== "state");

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
  const current = box === ALL ? undefined : mailboxes.find((m) => m.address === box) ?? mailboxes[0];

  // A mailbox's threads come whole, so what's typed, the queue and the order are worked out here.
  const inBox = async (): Promise<InBox[]> => {
    const read = (await tool("mailboxes", { address: current!.address })) as { threads?: InBox[] };
    return (read.threads ?? [])
      .filter((r) => r.object.startsWith(`${type.name}/`))
      .map((r) => ({ ...r, fields: { ...r.fields, last_message_at: r.last, message_count: r.messages } }));
  };
  const queueOf = (r: { object: string; fields?: Fields }) => (isClosing(r.object) ? CLOSED : String(r.fields?.state ?? ""));
  const words = (state.text ?? "").trim().toLowerCase();
  const matches = (r: InBox) => !words || `${plain(r.title)} ${plain(r.fields?.correspondent)}`.toLowerCase().includes(words);

  const inQueue: Row = { path: "state", op: "==", value: queue };
  const narrowed: ListState = { ...state, rows: [...(state.rows ?? []), inQueue] };
  const go = (next: ListState) => setState({ ...next, rows: next.rows?.filter((r) => !(r.path === "state" && r.value === queue)) });

  const warns = columns.length > 0 && type.members.some((m) => m.name === "warned");
  const load = async (asked: Asked): Promise<Reply> => {
    const args = warns ? { ...asked, fields: [...new Set([...asked.fields, "warned"])] } : asked;
    let read: Reply;
    if (current) {
      const by = args.sort ?? "last_message_at";
      const of = (r: InBox) => (by === type.title ? plain(r.title) : r.fields?.[by]);
      const all = (await inBox())
        .filter((r) => queueOf(r) === queue && matches(r))
        .sort((a, b) => plain(of(a)).localeCompare(plain(of(b)), undefined, { numeric: true }) * (args.descending ?? !args.sort ? -1 : 1));
      const records = all.slice(args.offset, args.offset + args.limit).map((r) => ({ object: r.object, title: r.title, fields: r.fields ?? {} }));
      read = { total: all.length, returned: records.length, records };
    } else {
      const found = (await tool("query", { ...stateQuery(me, type, narrowed), ...args })) as Reply;
      const records = found.records.filter((r) => queue === CLOSED || !isClosing(r.object));
      read = { ...found, records, total: found.total - (found.records.length - records.length) };
    }
    keepOrder(read.records.map((r) => r.object), args.offset);
    return read;
  };

  const counts = useLoad<Record<string, number>>(
    async () => {
      if (!boxes.data) return {};
      if (current) {
        const all = await inBox();
        return Object.fromEntries(states.map((s) => [s, all.filter((r) => queueOf(r) === s).length]));
      }
      const each = await Promise.all(
        states.map((s) => tool("query", { ...stateQuery(me, type, { rows: [{ path: "state", op: "==", value: s }] }), limit: 0, fields: [] }).then((r: Reply) => r.total, () => 0)),
      );
      return Object.fromEntries(states.map((s, i) => [s, each[i]]));
    },
    [type.name, made, closing, current?.address ?? "", boxes.data ? "read" : "reading"],
    onSignedOut,
    { live: { kinds: ["records", "runs"], types: [type.name] } },
  );

  const queues = (
    <Segmented
      aria-label={t("Queues")}
      value={queue}
      onChange={setPicked}
      options={states.map((s) => ({
        value: s,
        label: (
          <span className="app-tab" data-queue={s}>
            {queueName(s)}
            {counts.data?.[s] !== undefined ? <span className="count">{counts.data[s]}</span> : null}
          </span>
        ),
      }))}
    />
  );
  const boxMenu = mailboxes.length ? (
    <Menu
      label={t("Mailboxes")}
      trigger={<Button data-mailbox={current?.address ?? ALL}>{current?.address ?? t("All threads")}<IconChevronDown size={14} aria-hidden="true" /></Button>}
      items={[
        ...mailboxes.map((m) => ({ label: m.address, icon: m.address === current?.address ? <IconCheck size={16} /> : m.mine ? <IconUser size={16} /> : <IconUsers size={16} />, onSelect: () => setBox(m.address) })),
        { label: t("All threads"), icon: current ? <IconInbox size={16} /> : <IconCheck size={16} />, onSelect: () => setBox(ALL) },
      ]}
    />
  ) : null;

  return (
    <section aria-label={t(entry.label)} data-view="thread">
      {current ? (
        <div className="list-filters">
          {queues}
          <SearchField className="list-find" value={state.text ?? ""} onChange={(text) => setState({ ...state, text: text || undefined })} placeholder={t("Search {name}", { name: lower(typePlural(type.name)) })} />
          {boxMenu}
        </div>
      ) : (
        <PlaceBar me={me} type={type} state={state} go={setState} first={entry.filters} start={queues} onSignedOut={onSignedOut}>{boxMenu}</PlaceBar>
      )}
      <RecordTable
        key={current?.address ?? ALL}
        me={me}
        type={type}
        columns={columns}
        first
        sorted={entry.sort ?? { by: "last_message_at", descending: true }}
        narrow={current ? undefined : { state: narrowed, go, fixed: true }}
        counted={[lower(typeLabel(type.name)), lower(typePlural(type.name))]}
        keys={[type.name, current?.address ?? ALL, queue, JSON.stringify(state), made, closing]}
        onSignedOut={onSignedOut}
        load={load}
        // The tab and the queue say how many there are.
        onTotal={() => undefined}
        // What Sepia warned about says so where its label is.
        cell={(record, path) => (path === about && record.fields.warned === true ? <Badge tone="alert">{t("Warned")}</Badge> : undefined)}
      />
    </section>
  );
}
