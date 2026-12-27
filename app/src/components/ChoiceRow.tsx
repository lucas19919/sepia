// A choice waiting on a person, in one line: what kind it is, what it's about, who it's from, and what's at stake. Home
// lists the first few, and a board's decisions widget the queue, read through the same guard as Decisions. Each opens
// in Decisions.

import { Link } from "../router";
import { formatAmount, label, plural, typeLabel, typePlural } from "../format";
import { k, t } from "../i18n";
import { Value } from "./Value";
import { valueWords } from "./FactView";
import type { DataChoice } from "./DataProblem";
import type { Run } from "./Runs";

export type Kind = "approve" | "handle" | "settle" | "differs" | "new_values" | "duplicate" | "match" | "files" | "data" | "model_change" | "grant" | "erasure" | "backup";

export type Choice = {
  key: string;
  kind: Kind;
  title?: unknown;
  action?: string;
  meaning?: string | null;
  rule?: string;
  object?: string;
  type?: string;
  record?: unknown;
  from?: { name?: string | null; kind?: string | null };
  owner?: string | null;
  owner_kind?: string | null;
  change?: string;
  /** What a proposal would be run with, as the reader may see it. */
  params?: Record<string, unknown>;
  due_at?: string;
  late: boolean;
  since: string;
  approvals_still_needed?: number;
  stake: { severity?: "high" | "medium" | "low"; amount?: { amount: number | string; currency: string }; amount_from?: string };
  /** A possible duplicate's or match's two records, and its score from what the reader may read. */
  records?: { object: string; title: unknown }[];
  score?: number;
  /** Records read from dropped PDFs: how many the reader may accept, the type they were dropped on, and if by them. */
  count?: number;
  on?: string | null;
  mine?: boolean;
  /** What a document says beside what the record holds, and the document. */
  property?: string;
  unit?: string | null;
  says?: unknown;
  holds?: unknown;
  document?: { id: string; title: unknown; kind?: string | null };
  /** An erasure's step: the person's erasure, or what was kept by law once its retention ends. */
  phase?: "erase" | "kept";
  opens: { run?: number; work?: number; change?: string; data?: string; duplicate?: number; match?: number; erasure?: number; files?: number; fact?: number; document?: string; about?: string; backup_check?: number; backup_run?: number; set?: { type: string; flagged: string } };
  /** The same signal on three or more records nobody has picked up, folded into one choice (`fold`). */
  group?: { type: string; rule: string; count: number; more?: boolean; oldest?: string; amounts: Record<string, number>; largest: Choice[] };
} & Partial<Omit<DataChoice, "key" | "title" | "type" | "since">>;

export type Queue = {
  total: number;
  matching: number;
  kinds: Partial<Record<Kind, number>>;
  choices: Choice[];
  more?: boolean;
  /** Runs waiting out their undo window that the reader may stop, soonest first. They aren't choices. */
  going_ahead_soon?: Run[];
};

/** What each kind is called, in the order a person reads them. */
export const KIND_WORDS: Record<Kind, string> = {
  approve: k("Approve"),
  handle: k("Handle"),
  settle: k("Settle"),
  differs: k("Document differs"),
  new_values: k("New from a document"),
  duplicate: k("Possible duplicate"),
  match: k("Possible match"),
  files: k("PDFs"),
  data: k("Data problem"),
  model_change: k("Model change"),
  grant: k("Grant access"),
  erasure: k("Erasure"),
  backup: k("Backups"),
};

// Amber where a person must decide, red where something is wrong, and no colour otherwise.
export const KIND_TONE: Partial<Record<Kind, string>> = { approve: "decide", settle: "decide", differs: "decide", new_values: "decide", files: "decide", handle: "alert", data: "alert", backup: "alert" };

/** What a choice about a document is called: the value that differs, or how many are new. */
export const factTitle = (choice: Choice): string => (choice.kind === "differs" ? label(choice.property ?? "", choice.unit ?? undefined) : plural(choice.count ?? 1, t("new value"), t("new values")));

/** The two values in a few words, as "21 or 30 days", or nothing when they're long. */
function eitherWords(choice: Choice): string | undefined {
  if (choice.kind !== "differs") return undefined;
  const both = [choice.says, choice.holds];
  const words = both.every((v) => typeof v === "number") ? t("{a} or {b}", { a: valueWords(both[0]), b: valueWords(both[1], choice.unit) }) : t("{a} or {b}", { a: valueWords(both[0], choice.unit), b: valueWords(both[1], choice.unit) });
  return words.length <= 28 ? words : undefined;
}

/** Where a card of PDFs was dropped, and by whom: "Dropped on Invoices by you". */
export function droppedWords(choice: Choice): string {
  const place = choice.on ? typePlural(choice.on) : t("Sources");
  return choice.mine ? t("Dropped on {place} by you", { place }) : t("Dropped on {place} by {name}", { place, name: `${choice.from?.name ?? ""}` });
}

/** When it's due, said plainly, or nothing if it isn't. */
export function dueWords(choice: Choice): string | undefined {
  if (!choice.due_at) return undefined;
  const at = new Date(choice.due_at.replace(" ", "T").replace(/\+00$/, "Z")).getTime();
  const days = Math.round((at - Date.now()) / 86_400_000);
  if (choice.late) return days === 0 ? t("due today") : Math.abs(days) === 1 ? t("{n} day late", { n: Math.abs(days) }) : t("{n} days late", { n: Math.abs(days) });
  return days <= 0 ? t("due today") : days === 1 ? t("due tomorrow") : t("due in {n} days", { n: days });
}

export function ChoiceRow({ choice }: { choice: Choice }) {
  const tone = KIND_TONE[choice.kind];
  const amount = choice.stake.amount;
  const fact = choice.kind === "differs" || choice.kind === "new_values";
  const either = eitherWords(choice);
  const what = choice.kind === "files" ? t("Records from PDFs") : fact ? factTitle(choice) : choice.action ? label(choice.action) : choice.rule ? label(choice.rule) : null;
  const name = choice.from?.name;
  const from = choice.kind === "files" ? droppedWords(choice) : name ? (choice.kind === "grant" ? t("asked by {name}", { name }) : choice.kind === "approve" ? t("proposed by {name}", { name }) : t("from {name}", { name })) : choice.kind === "model_change" ? t("waiting for review") : null;
  const due = dueWords(choice);
  return (
    <Link className="row" href={`/decisions?choice=${encodeURIComponent(choice.key)}`}>
      <div className="grow">
        <span className={`kind${tone ? ` ${tone}` : ""}`}>{t(KIND_WORDS[choice.kind])}</span>
        <div className="row-title">
          {what ?? ((choice.kind === "duplicate" || choice.kind === "match") && typeof choice.title === "string" ? choice.title : typeof choice.title === "string" ? <span data-said>{choice.title}</span> : <Value value={choice.title} />)}
        </div>
        <div className="row-sub">
          {choice.object ? (
            <>
              {typeLabel(choice.object.split("/")[0])} <Value value={choice.record ?? choice.object} />
            </>
          ) : null}
          {choice.records?.length === 2 ? (
            <>
              <Value value={choice.records[0].title ?? choice.records[0].object} /> {t("and")} <Value value={choice.records[1].title ?? choice.records[1].object} />
            </>
          ) : null}
          {choice.object && (from || fact) ? " · " : null}
          {from}
          {fact ? <Value value={choice.document?.title} /> : null}
        </div>
      </div>
      {amount || due || either ? (
        <div className="amount">
          {either ? <b className="num">{either}</b> : null}
          {amount ? <b className="num">{formatAmount(amount.amount, amount.currency)}</b> : null}
          {due ? <div className="meta">{due.charAt(0).toUpperCase() + due.slice(1)}</div> : null}
        </div>
      ) : null}
    </Link>
  );
}
