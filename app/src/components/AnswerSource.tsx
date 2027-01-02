// Where one number or quote in an answer came from, opened under the answer: the sentence in its document with the
// words marked, or the records behind it. Each is read again as it's opened, at the clearance of whoever opens it.

import { tool } from "../api";
import { formatNumber, lower, recordPath, typePlural } from "../format";
import { t } from "../i18n";
import { setHref, type SetDef } from "../listquery";
import { useLoad } from "../load";
import { Link } from "../router";
import { Problem } from "../ui";
import { plainText } from "../values";
import { Loading } from "./Loading";
import { RecordLink, SheetLink } from "./Value";

type Behind = { tool: string; args: Record<string, unknown> };
export type Fact = {
  id: number;
  shown: string;
  value: unknown;
  source: { tool: string; args: Record<string, unknown>; path: string; objects?: string[]; records_behind?: Behind; /** The passage it's in, and the words quoted. */ part?: string; words?: string };
};

/** How many records show before the link to the rest, and how much of a page shows either side of a quote. */
const FIRST = 5;
const AROUND = 180;

/** A passage's words round the quote, cut at a space. */
function around(text: string, words?: string): { before: string; said: string; after: string } {
  // Line breaks in a page's text are only where its lines ended.
  const flat = text.replace(/\s+/g, " ").trim();
  const at = words ? flat.indexOf(words) : -1;
  if (at < 0 || !words) return { before: "", said: "", after: flat.length > 2 * AROUND ? `${flat.slice(0, 2 * AROUND).replace(/\s\S*$/, "")} …` : flat };
  const [before, after] = [flat.slice(0, at), flat.slice(at + words.length)];
  return {
    before: before.length > AROUND ? `… ${before.slice(-AROUND).replace(/^\S*\s/, "")}` : before,
    said: words,
    after: after.length > AROUND ? `${after.slice(0, AROUND).replace(/\s\S*$/, "")} …` : after,
  };
}

type Read = { title: unknown; filename: unknown; page_count: number; chunks: { page: number; text: unknown }[] };

function FromDocument({ part, words }: { part: string; words?: string }) {
  const [document, chunk] = [part.slice(0, part.lastIndexOf("#chunk.")), Number(part.slice(part.lastIndexOf(".") + 1))];
  const read = useLoad<Read>(() => tool("read_document", { id: document, chunk_index: chunk }) as Promise<Read>, [part]);
  if (read.problem) return <Problem>{read.problem}</Problem>;
  if (!read.data) return <Loading as="words" n={2} />;
  const passage = read.data.chunks[0];
  const said = around(plainText(passage?.text), words);
  return (
    <>
      <p className="answer-quote" data-said>
        {said.before}{said.said ? <mark className="quote" data-quote>{said.said}</mark> : null}{said.after}
      </p>
      <p className="meta">
        <Link href={recordPath(document)}><span data-said>{plainText(read.data.title) || plainText(read.data.filename)}</span></Link>
        {passage && Math.max(passage.page, read.data.page_count) > 1 ? ` · ${t("Page {n}", { n: passage.page })}` : ""}
      </p>
    </>
  );
}

function FromRecords({ behind, counted }: { behind: Behind; /** A figure worked out from them, which may count fewer. */ counted?: boolean }) {
  const read = useLoad<{ records: { object: string; title?: unknown }[]; total?: number }>(() => tool(behind.tool, { ...behind.args, fields: [], limit: FIRST }) as Promise<{ records: { object: string; title?: unknown }[]; total?: number }>, [JSON.stringify(behind)]);
  if (read.problem) return <Problem>{read.problem}</Problem>;
  if (!read.data) return <Loading as="words" n={2} />;
  const { records, total = records.length } = read.data;
  const { type, filter, via, flagged, text, ids } = behind.args as SetDef;
  return (
    <>
      {counted && type ? <p className="meta">{t("Worked out from {n} {things}", { n: formatNumber(total), things: lower(typePlural(type)) })}</p> : null}
      <ul className="answer-rows">{records.map((r) => <li key={r.object}>{typeof r.title === "string" ? <SheetLink object={r.object}>{r.title}</SheetLink> : <RecordLink object={r.object} />}</li>)}</ul>
      {behind.tool === "query" && total > records.length ? <p className="meta"><Link href={setHref({ type, filter, via, flagged, text, ids })}>{t("All {n}", { n: formatNumber(total) })}</Link></p> : null}
    </>
  );
}

/** One source, opened from its number or quote in the answer. */
export function AnswerSource({ fact }: { fact: Fact }) {
  const { part, words, objects = [], records_behind: behind, tool: name } = fact.source;
  let body = null;
  if (part?.includes("#chunk.")) body = <FromDocument part={part} words={words} />;
  // A count or a total is of the records behind it. Anything else was read from the one it names.
  else if (behind && (name === "metric" || !objects.length)) body = <FromRecords behind={behind} counted={name === "metric"} />;
  else if (objects.length) body = <ul className="answer-rows">{objects.slice(0, FIRST).map((object) => <li key={object}><RecordLink object={object} /></li>)}</ul>;
  if (!body) return null;
  return <div className="card answer-source" data-source={fact.id}>{body}</div>;
}
