// The one way the app reaches Sepia. Every screen goes through the same tools and guard as an agent does.

import type { ChartResult } from "./components/Chart";
import { learnNames } from "./format";

export type Member = {
  name: string;
  kind: "property" | "function" | "metric" | "link";
  type?: string;
  returns?: string;
  of?: string;
  unit?: string;
  values?: string[];
  to?: string;
  cardinality?: "one" | "many";
  meaning?: string;
  /** What people read, in the letters of the file it came from, when the name can't say it. */
  label?: string;
  /** The same for a list's values, by value. */
  value_labels?: Record<string, string>;
  /** On Sepia's own types: text a person or an agent wrote, which can't be filtered or sorted by. */
  written?: boolean;
};

export type ActionParam = { name: string; type: string; meaning: string; required: boolean; unit?: string | null; values?: string[]; of?: string | null };

export type TypeAction = { name: string; meaning: string; use_when: string; target: string; eyes: number; params: ActionParam[] };

type TypeRule = { name: string; meaning: string; severity?: string | null; suggests?: string[] };

export type TypeInfo = {
  name: string;
  /** What people read, in the letters of the file it came from, when the name can't say it. */
  label?: string | null;
  meaning: string;
  aliases: string[];
  title: string;
  /** The icon the model names for it, as a word, if it names one. */
  icon?: string | null;
  actions: TypeAction[];
  rules?: TypeRule[];
  key_properties: string[];
  members: Member[];
  members_you_cant_read: number;
  /** Questions the model was written to answer, as places to start. */
  questions?: string[];
  /** What the model says this type's dossier shows first: parts of its semantic object, and measures. */
  shows_first?: { parts?: string[]; measures?: string[] };
  /** One of Sepia's own types, such as decisions and agents, the same in every model. */
  builtin?: boolean;
};

export type Me = {
  id: string;
  kind: string;
  level: string;
  compartments: string[];
  levels: string[];
  may_manage?: boolean;
  /** The person's role, which decides the spaces their rail shows, if they have one. */
  role?: { id: string; name: string } | null;
  /** The spaces the rail shows, in its order. Navigation only: the guard decides every read. */
  spaces?: import("./spaces").SpaceId[];
  model_version?: string;
  /** The language the person chose for Sepia's own screens, kept with them so it follows them to any device. */
  language?: import("./i18n").Language;
  catalog: { types: TypeInfo[] };
  /** The guided first-run setup, for the install's first admin until it's complete: whether its frame shows, or
   * after a skip Home's card, and the steps left. Null for anyone else. */
  setup?: { open: boolean; card: boolean; left: SetupStep[] } | null;
  /** The workspace's name, as people see it, if setup gave one. */
  workspace?: string | null;
  /** Their name as people read it, such as "Ida Berg", if they gave one: `id` is their sign-in name. */
  name?: string | null;
};

/** The first-run setup's steps, in order. */
export type SetupStep = "account" | "model" | "workspace" | "data" | "team";

/** What setup keeps of something the data step set up: its kind, its names, and whether it went live. */
export type SetupMade = { what: "connect" | "import"; names: string[]; count?: number; state?: "live" | "waiting" };

/** Where the first-run setup stands, and what its steps start from. */
export type SetupRead = {
  done: SetupStep[];
  left: SetupStep[];
  skipped: boolean;
  made?: {
    model?: { how: "hosted" | "local" | "none"; endpoint?: string; model?: string };
    data?: SetupMade[];
  } | null;
  language: string;
  firm?: string | null;
  workspace?: string | null;
  sealing: boolean;
  how_to_seal: string;
  models: { name: string; model: string; jobs?: string[] }[];
  modelling?: string | null;
  levels: string[];
  compartments: string[];
  invite_days: number;
};

/** Sepia said no, and why. */
export class Refused extends Error {
  code: string;
  fix?: string;
  /** Every problem a check found, each with its fix, when there was more than one thing to say. */
  problems?: string[];
  /** What another system said, with any key taken out, for a person to open under Details. */
  said?: string;
  constructor(body: { error: string; message?: string; fix?: string; problems?: unknown; said?: unknown }) {
    super(body.message ?? body.error);
    this.code = body.error;
    this.fix = body.fix;
    if (typeof body.said === "string") this.said = body.said;
    if (Array.isArray(body.problems)) this.problems = body.problems.filter((p): p is string => typeof p === "string");
  }
}

/** Whether an error is Build saying the page isn't this person's, rather than a failure. */
export function isRestricted(error: unknown): boolean {
  return error instanceof Refused && (error.code.startsWith("not_a_") || error.code === "people_only");
}

/** The sign-in has ended, or never was. */
export class SignedOut extends Error {}

/** A request as the cache knows it: how it's sent, where, and with what, the same whatever order its fields were set. */
export function requestKey(path: string, body?: unknown): string {
  return body === undefined ? `GET ${path}` : `POST ${path} ${steady(body)}`;
}

/** JSON with every object's fields in order of name, and what's undefined left out, as JSON leaves it out. */
function steady(value: unknown): string {
  return JSON.stringify(value, (_, v) =>
    v && typeof v === "object" && !Array.isArray(v) ? Object.fromEntries(Object.keys(v).sort().map((k) => [k, v[k]])) : v,
  );
}

/** A request made by `listening`, and its reply. */
type Heard = { key: string; reply: Promise<unknown> };

let ears: Heard[] | undefined;
let fetchingAhead = false;

/** Requests started ahead, when a link was pointed at, that the screen it opens can take as its own fresh read. Each
 * is taken once, and only while it runs or for a moment after, so a screen never takes an old answer as new. */
const AHEAD = new Map<string, { reply: Promise<unknown>; settled?: number }>();
const AHEAD_FRESH_MS = 3000;

function takeAhead(key: string): Promise<unknown> | undefined {
  const kept = AHEAD.get(key);
  if (!kept) return undefined;
  if (kept.settled !== undefined && Date.now() - kept.settled > AHEAD_FRESH_MS) {
    AHEAD.delete(key);
    return undefined;
  }
  // Fetching ahead again shares what's there. A screen takes it, so the next screen reads afresh.
  if (!fetchingAhead) AHEAD.delete(key);
  return kept.reply;
}

/** Runs `run`, and says which requests it made before it first waited. With `ahead`, they're kept for the screen a
 * link opens to take (see `takeAhead`). */
export function listening<T>(run: () => T, ahead = false): { result: T; heard: Heard[] } {
  const outer = ears;
  const outerAhead = fetchingAhead;
  const heard: Heard[] = [];
  ears = heard;
  fetchingAhead = ahead;
  try {
    return { result: run(), heard };
  } finally {
    ears = outer;
    fetchingAhead = outerAhead;
  }
}

/** Drops every request fetched ahead, as when the person signs out or someone else signs in. */
export function forgetAhead() {
  AHEAD.clear();
}

function send(path: string, body?: unknown): Promise<any> {
  const key = requestKey(path, body);
  let reply = takeAhead(key);
  if (!reply) {
    reply = request(path, body);
    if (fetchingAhead) {
      const kept: { reply: Promise<unknown>; settled?: number } = { reply };
      AHEAD.set(key, kept);
      const settle = () => {
        kept.settled = Date.now();
      };
      reply.then(settle, () => {
        // A read ahead that failed is never taken: the screen reads for itself, and says what went wrong.
        if (AHEAD.get(key) === kept) AHEAD.delete(key);
      });
    }
  }
  ears?.push({ key, reply });
  return reply as Promise<any>;
}

/** How often a call is made again when a change to the model was published while it ran. */
const MOST_AGAIN = 3;

export async function request(path: string, body?: unknown, again = 0): Promise<any> {
  const response = await fetch(path, {
    method: body === undefined ? "GET" : "POST",
    // Sepia only takes a change from a browser that says it's its own screen. A read says nothing, so it can take the
    // answer the page already asked for as it opened (`early` in vite.config.ts).
    headers: body === undefined ? undefined : { "Content-Type": "application/json", "X-Sepia": "1" },
    body: body === undefined ? undefined : JSON.stringify(body),
    credentials: "same-origin",
  });
  const value = await response.json().catch(() => ({ error: "bad_reply", message: "Sepia's reply couldn't be read." }));
  if (response.status === 401 && path !== "/api/sign-in" && path !== "/api/first-run") {
    throw new SignedOut();
  }
  // The store has a newer model than the one that would have answered, so nothing was read or done. The next call gets
  // the new one.
  if (value?.error === "model_mismatch" && again < MOST_AGAIN && (body === undefined || path.startsWith("/tools/"))) {
    await new Promise((done) => setTimeout(done, 400));
    return request(path, body, again + 1);
  }
  if (value && typeof value.error === "string") {
    throw new Refused(value);
  }
  return value;
}

export const tool = (name: string, args: Record<string, unknown>) => send(`/tools/${name}`, args);

/** Says a search is coming, so the models it uses are loaded while the question is typed. */
export const searchIsComing = () => void request("/api/search/ready", {}).catch(() => undefined);

/** Where a record's files are: its type and id, each one part of the path. */
function recordFiles(object: string) {
  const at = object.indexOf("/");
  return `/api/records/${encodeURIComponent(object.slice(0, at))}/${encodeURIComponent(object.slice(at + 1))}/attachments`;
}

/** One file on a record, as `attachments` lists it: a document linked to the record that the person may read. */
export type RecordFile = {
  id: string;
  document: string;
  source: string;
  filename: string;
  title: string;
  mime_type: string;
  page_count: number;
  byte_size: number;
  chunk_count: number;
  created_at: string;
  added_by: string;
  /** Whether Sepia keeps its bytes, so it can be previewed and downloaded here. */
  file: boolean;
  filing: null | { state: "waiting" | "sending" | "filed" | "failed"; folder: unknown; path?: unknown; attempts: number; problem?: string | null; next_attempt: string };
};

/** The files on any record: listed, put on it, and each one's bytes, through the guard and on the record. */
export const attachments = {
  list: (object: string): Promise<{ files: RecordFile[]; total: number; most: number }> => send(recordFiles(object)),
  add: (object: string, file: { name: string; mime_type: string; content_base64: string }) => send(recordFiles(object), file),
  /** The file's bytes, to download, or with `inline` to show a picture or PDF in the page. */
  href: (object: string, document: string, inline = false) => `${recordFiles(object)}/${encodeURIComponent(document)}${inline ? "?inline=1" : ""}`,
};

/** Agents the person may see, and making and changing their own. */
export const agents = {
  list: () => send("/api/agents"),
  create: (body: Record<string, unknown>) => send("/api/agents", body),
  /** What one should do, said in words, read into when it starts and what to call it. Nothing is made. */
  fromWords: (words: string, endpoint?: string) => send("/api/agents/new/words", { words, endpoint }),
  read: (id: string) => send(`/api/agents/${encodeURIComponent(id)}`),
  steps: (id: string, session: number) => send(`/api/agents/${encodeURIComponent(id)}/sessions/${session}`),
  update: (id: string, body: Record<string, unknown>) => send(`/api/agents/${encodeURIComponent(id)}`, body),
  /** Tries an agent, saved or a draft, on a few flags. Nothing it would do happens. */
  preview: (id: string | undefined, body: Record<string, unknown>) => send(id ? `/api/agents/${encodeURIComponent(id)}/preview` : "/api/agents/preview", body),
};

export const ai = {
  endpoints: () => send("/api/ai/endpoints"),
};

/** The ontology and pipeline manager. Its data and quarantine are for people cleared for everything in the model, and
 * the steps of a change for whoever has Build, on the parts they may read. */
export const manager = {
  pipeline: () => send("/api/manager/pipeline"),
  /** The model's staged transforms between its sources' tables and its types, for whoever has Build: each part's rows,
   * time, checks and drift, never a row's values, and only what fills a type they may read. */
  quarantine: (type: string) => send(`/api/manager/quarantine/${encodeURIComponent(type)}`),
  sync: () => send("/api/manager/sync", {}),
  /** How often the live model syncs on its own, in minutes, or `null` for only when asked. With `source`, that source's
   * own schedule, or with `follow`, back to the model's. */
  schedule: (every_minutes: number | null, of?: { source: string; follow?: boolean }) => send("/api/manager/schedule", { every_minutes, ...of }),
  /** A draft from the live model: to fix a sync that stopped or a type's rows in quarantine, or to grow it, with any
   * sources it adds. */
  fromLive: (body: { fix: { run: number } | { type: string } } | { grow: string; sources?: SourceSettings[] } | { roll_back: number; reason?: string } | { gap: string; more?: string }) => send("/api/manager/onboardings", body),
  /** A change from a dropped file: a new type, as the person left Sepia's draft of it with who may read it, or new
   * fields for a type the file goes into. It only adds, and is approved and published through its own steps. */
  fromFile: (body: { from_file: Record<string, unknown> } | { add_fields: Record<string, unknown> }): Promise<{ name: string; type: string; columns: Record<string, string> }> => send("/api/manager/onboardings", body),
  /** Whether a source's login is set in Sepia's environment, or sealed in Sepia, and the source answers with it. */
  checkSource: (body: SourceSettings) => send("/api/manager/sources/check", body),
  /** A login typed in Connect: checked, then sealed in Sepia if the source answers. It's never sent back. */
  /** Accepts a source's columns as they are now, so its changes are no longer shown. */
  columnsSeen: (source: string) => send("/api/manager/sources/seen", { source }),
  giveLogin: (body: SourceSettings & { login: Record<string, string> }) => send("/api/manager/sources/login", body),
  /** Starts signing in to a source with its own system, such as Google, and gives the address to send the browser to.
   * `login` holds what the system doesn't settle, such as a folder. With `setup`, it lands on the page that tells setup. */
  signIn: (body: SourceSettings & { login?: Record<string, string>; origin: string; setup?: boolean }): Promise<{ location: string }> => send("/api/manager/sources/sign-in", body),
  step: (name: string, body: Record<string, unknown>) => send(`/api/manager/onboardings/${encodeURIComponent(name)}`, body),
  /** Watch, the fourth move: drafts a rule from a record, a set or a number, as a change for whoever looks after the
   * model. Anyone who may read what they watch may watch it. */
  watch: (body: Record<string, unknown>) => send("/api/manager/watch", body),
  /** Build's Apps: every pack Sepia has, and whether it's installed. Only for whoever may manage and has Build. */
  apps: () => send("/api/manager/apps"),
  /** Starts the change that installs an app, with how each of its types joins the model, or uninstalls one. With
   * `publish: true`, a clean built-in pack install publishes in one step. */
  appChange: (body: { install_app: string; joins?: Record<string, Record<string, string>>; publish?: boolean } | { update_app: string; joins?: Record<string, Record<string, string>>; publish?: boolean } | { uninstall_app: string }): Promise<{ name?: string; published?: { version?: string; error?: string; message?: string } }> => send("/api/manager/onboardings", body),
  /** An installed app's tabs as its settings edit them: its app.yaml as installed, and what each tab's type could show. */
  appViews: (app: string) => send(`/api/manager/apps/views/${encodeURIComponent(app)}`),
  /** Changes an installed app's tabs, as a change in Build's Changes, checked against the live model. With
   * `publish: true`, it's published at once. */
  editViews: (body: { app: string; views?: unknown; app_yaml?: string; publish?: boolean }): Promise<{ name?: string; changes?: string[]; published?: { version?: string; error?: string; message?: string } }> =>
    send("/api/manager/apps/edit-views", body),
  /** Saves an app the workspace writes, checked as installing it would be. It's offered in the store, not installed. */
  saveApp: (body: { id: string; ontology_yaml: string; app_yaml: string; bindings_yaml?: string }): Promise<{ saved: string; name: string; installed: boolean }> => send("/api/manager/apps/save", body),
  /** Approves the writes to other systems a pack brings, as a person on Sepia's screens: an AI never may. */
  reviewWrites: (app: string, operations: string[]) => send("/api/manager/apps/review", { id: app, operations }),
};

/** A source as it's connected: its connector, a ready kind of system it is, what to read for one that reads a profile or
 * which tables to read, and how often it syncs. No login: that's given once, on its own, and only ever kept sealed. */
export type SourceSettings = { name: string; connector: string; preset?: string; entities?: string; tables?: string[]; every_minutes?: number; manual?: boolean };

/** Dashboards: charts pinned from what the copilot read, each run again at whoever looks. */
export type Source = { tool: string; args: Record<string, unknown> };

export const dashboards = {
  /** A board's layout, whose widgets each run on their own with `chart`. */
  layout: (which: string | number, about?: string) => send(`/api/boards/${which}${about ? `/about/${encodeURIComponent(about)}` : ""}`),
  chart: (id: number, about?: string) => send(`/api/charts/${id}${about ? `/about/${encodeURIComponent(about)}` : ""}`),
  pin: (body: { dashboard: string | number; title: string; kind: string; source?: Source; width?: number; about?: string }) => send("/api/dashboards/pin", body),
  arrange: (chart: number, body: Record<string, unknown>) => send(`/api/charts/${chart}`, body),
};

/** A set of records a link is followed from: a type, what picks them, and the link. It can itself come from a link, or
 * start from records named by id, such as the one record a count on a record page is on. */
export type Via = { type: string; filter?: string; flagged?: string; ids?: string[]; text?: string; link: string; via?: Via };

/** What a list asks `query` for, apart from paging. */
export type QueryArgs = { type: string; fields?: string[]; filter?: string; sort?: string; descending?: boolean; via?: Via; flagged?: string; text?: string; ids?: string[] };

type SavedView = { id: number; title: string; type: string; query: QueryArgs & { ui?: import("./listquery").ListUi } };

/** Lists someone saved, each run again at the clearance of whoever opens it. */

/** The copilot. A question can take a minute, because it works through tools the way an analyst would. */
export const copilot = {
  /** `about` is what's on screen, which goes apart from the question: the engine reads it again at what the copilot's
   * model may receive, and sends the model only that. `model` is the one picked, or left out for the copilot's own. */
  ask: (question: string, session?: number, about?: Record<string, unknown>, model?: string) => send("/api/copilot", { question, session, about, model }),
  models: () => send("/api/copilot/models"),
  list: () => send("/api/copilot"),
  read: (session: number) => send(`/api/copilot/${session}`),
};
/** A step of a check, as Sepia ran it, with how to fix it when it failed. */
export type CheckStep = { step: string; label: string; ok: boolean; fix?: string | null };
/** Services Sepia runs on its own server, such as Garage's file storage: for whoever may manage sources. Turning
 * one on, off or removing it is a person's own, on these screens. */
export const managed = {
  read: () => send("/api/manager/managed"),
  turnOn: (kind: string, body: { name: string; capability?: string; settings?: Record<string, unknown> }) => send(`/api/manager/managed/${encodeURIComponent(kind)}`, body),
  change: (kind: string, body: { name: string; do: "suspend" | "remove" }) => send(`/api/manager/managed/${encodeURIComponent(kind)}/change`, body),
  probe: (kind: string, name: string) => send(`/api/manager/managed/${encodeURIComponent(kind)}/probe`, { name }),
};
/** Backups: Sepia's own, for whoever may manage sources. The recovery key's private half never comes here: only
 * its public half, made in the browser, is sent. A destination's login is checked, then sealed, and never shown again. */
export const backupsApi = {
  read: () => send("/api/manager/backups"),
  setKey: (recipient: string) => send("/api/manager/backups/key", { recipient }),
  settings: (body: { start?: boolean; daily?: number; weekly?: number; monthly?: number }) => send("/api/manager/backups/settings", body),
  destinations: (body: Record<string, unknown>) => send("/api/manager/backups/destinations", body),
  run: (what: "backup" | "check") => send("/api/manager/backups/run", { do: what }),
  check: (id: number) => send(`/api/manager/backups/checks/${id}`),
  dismiss: (id: number) => send(`/api/manager/backups/checks/${id}/dismiss`, {}),
};
/** Settings, for people cleared for everything in the model. */
export const settings = {
  read: () => send("/api/settings"),
  change: (body: Record<string, unknown>) => send("/api/settings", body),
};
/** Settings' setups: each chat, model and sign-in, for someone who may manage. Keys go in once and are sealed. */
export const setups = {
  read: () => send("/api/setups"),
  change: (body: Record<string, unknown>) => send("/api/setups", body),
};
/** Access's directory: the SCIM token, made and shown once, and which groups map to which role and clearance. */
export const access = {
  read: () => send("/api/access"),
  change: (body: Record<string, unknown>) => send("/api/access", body),
};
export type EvalSummary = {
  id: number;
  endpoint: string;
  model: string;
  model_version: string;
  actor_id: string;
  total: number;
  passed: number;
  pass_rate: number;
  min_pass_rate: number;
  ok: boolean;
  finished_at: string;
};
type EvalCase = {
  type: string;
  question: string;
  expected_uses: string[];
  session?: number | null;
  passed: boolean;
  grounded: boolean;
  used_expected: boolean;
  problem?: string | null;
};
export type EvalResult = EvalSummary & { cases: EvalCase[] };
/** Model evaluations against the live ontology's declared test questions. */
export const evals = {
  list: (endpoint?: string): Promise<{ evals: EvalSummary[]; total: number }> =>
    send(endpoint ? `/api/evals?endpoint=${encodeURIComponent(endpoint)}` : "/api/evals"),
  check: (body: { endpoint: string; type?: string; limit?: number; min_pass_rate?: number }): Promise<EvalResult> =>
    send("/api/evals", body),
};
type StudioRunner = {
  name: string;
  url: string;
  runs: string;
  highest_level: string;
  compartments: string[];
  key_state: string;
  created_by: string;
  created_at: string;
};
type StudioDataset = {
  id: number;
  name: string;
  job: string;
  format: string;
  model_version: string;
  exported_by: string;
  examples: number;
  excluded_by_clearance: number;
  redacted_values: number;
  trained_level?: string | null;
  trained_compartments: string[];
  sha256: string;
  created_at: string;
};
type StudioJob = {
  id: number;
  dataset_id: number;
  dataset_name: string;
  runner_name: string;
  remote_job_id?: string | null;
  base_model: string;
  method: string;
  state: string;
  progress: number;
  artifact?: string | null;
  error?: string | null;
  started_by: string;
  created_at: string;
  finished_at?: string | null;
};
export type StudioModel = {
  id: number;
  name: string;
  base_model: string;
  job_id?: number | null;
  dataset_hash: string;
  runner_name: string;
  artifact: string;
  endpoint_name?: string | null;
  trained_level?: string | null;
  trained_compartments: string[];
  eval_pass_rate?: number | null;
  eval?: { id: number; total: number; passed: number; pass_rate: number; ok: boolean; finished_at: string } | null;
  state: string;
  promoted_job?: string | null;
  created_by: string;
  created_at: string;
  promoted_at?: string | null;
};
export type StudioOverview = {
  can_manage: boolean;
  sealing: boolean;
  levels: string[];
  compartments: string[];
  runners: StudioRunner[];
  datasets: StudioDataset[];
  jobs: StudioJob[];
  models: StudioModel[];
  tiers: { job: string; endpoint: string; trained_level?: string | null; trained_compartments: string[]; added_at: string }[];
};
/** Fine-Tune Studio: frozen datasets, training servers/jobs, model registry, and clearance-tiered routing. */
export const studio = {
  overview: (): Promise<StudioOverview> => send("/api/studio"),
  manageRunner: (body: Record<string, unknown>) => send("/api/studio/runners", body),
  freezeDataset: (body: Record<string, unknown>) => send("/api/studio/datasets", body),
  startJob: (body: Record<string, unknown>) => send("/api/studio/jobs", body),
  syncJob: (id: number) => send(`/api/studio/jobs/${id}/sync`, {}),
  promoteModel: (id: number, body: Record<string, unknown>) => send(`/api/studio/models/${id}/promote`, body),
  rollbackModel: (id: number, body: Record<string, unknown> = {}) => send(`/api/studio/models/${id}/rollback`, body),
};
export const me = async (): Promise<Me> => {
  const found: Me = await send("/api/me");
  learnNames(found.catalog?.types ?? []);
  return found;
};
export const signIn = (name: string, password: string) => send("/api/sign-in", { name, password });
/** Whether a new install's first admin can still be made, because nobody may manage Sepia yet. */
export const firstRun = (): Promise<{ first_admin: boolean; setup?: boolean }> => send("/api/first-run");
/** Makes the first admin with the one-time code from Sepia's log, and signs them in. */
/** The first admin: the setup code, their sign-in name, their name as people read it, and their password. */
export const makeFirstAdmin = (code: string, name: string, password: string, fullName = "") => send("/api/first-run", { code, name, password, full_name: fullName });
export const signOut = () => send("/api/sign-out", {});
/** The guided first-run setup: only for the install's first admin, until they finish it. */
export const setup = {
  read: (): Promise<SetupRead> => send("/api/setup"),
  change: (body: Record<string, unknown>) => send("/api/setup", body),
};

/** An invite's link: whom it's for while it works, and choosing a password with it, which signs them in. */
export const invite = {
  open: (secret: string): Promise<{ name: string; full_name?: string | null; workspace?: string | null }> => send(`/api/invite/${encodeURIComponent(secret)}`),
  accept: (secret: string, password: string, fullName = ""): Promise<{ signed_in: string }> => send(`/api/invite/${encodeURIComponent(secret)}`, { password, full_name: fullName }),
};

/** A list someone kept, as the reader may see it. One whose question asks about what they can't read is `withheld`:
 * they see it's there and whose it is, and nothing of what it asks. */
export type KeptList = {
  id: number;
  kind: "list";
  owner: string;
  mine: boolean;
  pinned: boolean;
  withheld?: boolean;
  title?: string;
  type?: string;
  query?: SavedView["query"];
  /** How many records it holds for the reader now, when counts were asked for. */
  total?: number;
  problem?: string;
  columns_you_cant_read?: number;
  /** Who it's shared with, for its owner. */
  shares?: { id: number; person?: string | null; team?: string | null; at?: string }[];
};

/** Whose view an export is: who ran it, at what clearance, and when. */
export type ExportView = { by: string; level: string; compartments: string[]; at: string };

/** Saved work, through the same tools and guard as everything else: lists kept, shared, pinned and exported. A board
 * is shared and its charts exported through the same `share` and `export`. */
/** A dossier someone shared with the reader, read again at their clearance. One about a record they can't read isn't
 * sent, or counted. */
export type SharedDossier = { object: string; type: string; title: unknown; shared_by: string; at: string };

/** Who gets a board's weekly digest. Its owner sees everyone; anyone else only whether they get it. */
type BoardDigest = { id: number; person: string; set_by: string; set_at: string; has_address?: boolean };

/** An embed of a board that still works. Its secret is shown once, when it's made, and never kept. */
type BoardEmbed = { id: number; level: string; made_by: string; made_at: string };

/** A widget as a board sends it. One made by someone cleared for more than the viewer comes `withheld`, with only its
 * place and size: it isn't run for them, and nothing of its definition is sent. */
export type ChartData = { id: number; title: string; kind: string; width: number; wide: boolean; source?: Source; result?: ChartResult; withheld?: boolean; title_made?: boolean };
export type Board = {
  id: number;
  title: string;
  home: boolean;
  mine: boolean;
  can_edit: boolean;
  owner: string;
  about_type?: string | null;
  about?: { object: string; title: unknown } | null;
  charts: ChartData[];
  /** Who it's shared with, for its owner. */
  shares?: BoardShare[] | null;
  /** Its embeds that still work, for its owner. */
  embeds?: BoardEmbed[] | null;
  /** Who gets its weekly digest: everyone, for its owner, or only the viewer. */
  digests?: BoardDigest[] | null;
};
type BoardShare = { id: number; person?: string | null; team?: string | null; can_edit: boolean };

export const saved = {
  lists: (args: { counts?: boolean; pinned?: boolean } = {}): Promise<{ lists: KeptList[]; dossiers?: SharedDossier[] }> => tool("lists", args),
  /** Shares a dossier as its record's address, or stops sharing it with `remove`. With nobody named, it says who the
   * person has shared it with. */
  shareDossier: (object: string, body: { person?: string; team?: string; remove?: number } = {}): Promise<{ shares: { id: number; person?: string | null; team?: string | null }[] }> =>
    tool("share", { object, ...body }),
  open: (list: number): Promise<KeptList> => tool("list", { list }),
  keep: (title: string, query: Record<string, unknown>, pin?: boolean): Promise<{ id: number }> => tool("keep", { title, query, pin }),
  share: (body: { list: number; person?: string; team?: string; pin?: boolean; remove?: number }) => tool("share", body),
  pin: (list: number, pinned: boolean) => tool("pin", { list, pinned }),
  forget: (list: number) => tool("forget", { list }),
  export: (what: { list: number } | { query: Record<string, unknown> }): Promise<{ title?: string; type: string; columns: string[]; view: ExportView; total: number; records: { object: string; title: unknown; fields: Record<string, unknown> }[]; more?: boolean }> =>
    tool("export", what),
};

/** A sealing link as its page shows it: what it's for, who asked, where the login goes, and the fields to type. */
export type SealLink = {
  system: string;
  name: string;
  logo?: string | null;
  source: string;
  connector: string;
  app?: string | null;
  asked_by: string;
  asked_through?: string | null;
  asked_client?: string | null;
  made_at: string;
  ends_at: string;
  hosts: string[];
  login?: {
    fields: { name: string; label: string; optional?: boolean }[];
    choice?: { name: string; label: string; options: { value: string; label: string }[] } | null;
    secret?: { name: string; label: string } | null;
  } | null;
};

/** Sealing links: read on their page, sealed with the login typed there, or cancelled. Only on Sepia's own screens. */
export const sealing = {
  read: (token: string): Promise<SealLink> => send(`/api/seal/${encodeURIComponent(token)}`),
  seal: (token: string, login: Record<string, string>): Promise<{ sealed?: boolean; name?: string; address?: string; message?: string }> =>
    send(`/api/seal/${encodeURIComponent(token)}`, { login }),
  cancel: (token: string) => send(`/api/seal/${encodeURIComponent(token)}/cancel`, {}),
};

/** One of the person's tokens for their own AI, over MCP. The token itself is only ever shown as it's made. */
/** An AI connected to Sepia: `signed_in` if its person signed in from it, rather than giving it a token. */
export type AiToken = { id: number; name: string; made_at: string; used_at?: string | null; last_four: string; signed_in?: boolean };

/** Where a BI tool connects to Sepia's SQL server, if it's running. */
export type SqlAddress = { host: string; port: number | null; database: string; tls: boolean; listening: boolean };
/** A BI connection: a service account a data manager made in Build's External tools. */
export type BiAccount = { id: string; name: string; level: string; compartments: string[]; made_at: string; made_by?: string | null; used_at?: string | null; reads_today: number; tool?: string | null; person?: string | null };
/** An AI client a person connected with their own token, as a data manager sees it: `client` is what the program calls itself. */
export type AiClient = AiToken & { client?: string | null; person: string; level: string; compartments: string[] };
/** What a BI connection made at a clearance will see, before it's made: each type, its columns, and what's withheld. */
export type GovernedPreview = { types: { type: string; view: string; columns: number; of: number; withheld: string[] }[]; hidden: number };

/** Build's External tools: BI connections, for data managers only. A new one's password is given back once. */
export const external = {
  read: (): Promise<{ accounts: BiAccount[]; tokens: AiClient[]; people: string[]; sql: SqlAddress; levels: string[]; compartments: string[] }> => send("/api/external"),
  make: (body: { name: string; tool: string; person: string; level: string; compartments: string[] }): Promise<{ id: string; name: string; level: string; compartments: string[]; username: string; password: string; sql: SqlAddress }> =>
    send("/api/external/accounts", body),
  revoke: (id: string) => send(`/api/external/accounts/${encodeURIComponent(id)}/revoke`, {}),
  change: (id: string, body: { tool?: string; person?: string }) => send(`/api/external/accounts/${encodeURIComponent(id)}`, body),
  revokeToken: (id: number) => send(`/api/external/tokens/${id}/revoke`, {}),
  preview: (level: string, compartments: string[]): Promise<GovernedPreview> => tool("governed_preview", { level, compartments }) as Promise<GovernedPreview>,
};

/** The person's tokens for their own AI: it acts as them, and every call is audited as theirs. */
/** The mail server Sepia runs, as Build's Systems and setup show it. Never a key or a password. */
type MailRelay = { id: string; name: string; key: "token" | "USER:PASSWORD" };
type MailMailbox = { address: string; kind: "personal" | "shared"; owner?: string | null; level: string; readers: string[]; state: string; problem?: string | null; bytes?: number | null };
export type MailStatus = {
  on: boolean;
  state?: string;
  domain?: string;
  host?: string;
  from?: string;
  sending?: "direct" | "relay";
  relay?: { id: string; name: string; key: "sealed" | "missing" } | null;
  reachable?: boolean;
  problem?: { message: string; fix?: string } | null;
  mailboxes?: MailMailbox[];
  relays: MailRelay[];
  levels: string[];
  roles: { id: string; name: string }[];
};
export type MailRecord = { type: string; name: string; value: string; why?: string | null; state: "found" | "notyet" | "wrong" | "unknown"; fix?: string | null };
export type MailDns = { records: MailRecord[]; found: number; of: number; port25: "open" | "blocked"; reverse_dns: boolean; blocklisted?: boolean | null; suggest: "direct" | "relay"; ip_known: boolean };
export type MailTest = { ok: boolean; steps: { step: "answers" | "dns" | "sending" | "mailboxes"; ok: boolean; found?: number; of?: number }[] };
export type MyMail = {
  on: boolean;
  mailbox?: { address: string; state: string; bytes?: number | null } | null;
  shared?: { address: string; level: string }[];
  app_passwords?: { id: string; name: string; made_at: string }[];
  settings?: { host: string; imap: number; smtp: number; jmap: string; caldav: string };
};

export const mailServer = {
  status: (): Promise<MailStatus> => send("/api/manager/mail"),
  dns: (): Promise<MailDns> => send("/api/manager/mail/dns", {}),
  test: (): Promise<MailTest> => send("/api/manager/mail/test", {}),
  turnOn: (domain: string): Promise<{ ok: boolean; domain: string }> => send("/api/manager/mail/turn-on", { domain }),
  sending: (relay: string | null, key?: string): Promise<{ ok: boolean }> => send("/api/manager/mail/sending", key ? { relay, key } : { relay }),
  shared: (address: string, level: string, roles: string[]): Promise<{ ok: boolean }> => send("/api/manager/mail/shared", { address, level, roles }),
  mine: (): Promise<MyMail> => send("/api/me/mail"),
  makePassword: (name: string): Promise<{ id: string; name: string; user: string; password: string }> => send("/api/me/mail/app-passwords", { name }),
  revokePassword: (id: string) => send(`/api/me/mail/app-passwords/${encodeURIComponent(id)}/revoke`, {}),
};

/** An AI that sent its person to sign in: who it says it is, and their yes or no, which gives where to go back to. */
export const aiSignIn = {
  read: (asked: Record<string, string>): Promise<{ name: string; back_to: string; on_this_computer: boolean }> => send("/api/me/ai-sign-in", { ...asked, allow: undefined }),
  answer: (asked: Record<string, string>, allow: boolean): Promise<{ to: string }> => send("/api/me/ai-sign-in", { ...asked, allow }),
};

export const aiTokens = {
  list: (): Promise<{ tokens: AiToken[]; address?: string | null; path: string }> => send("/api/me/ai-tokens"),
  make: (name: string): Promise<{ id: number; name: string; token: string; address?: string | null; path: string }> => send("/api/me/ai-tokens", { name }),
  revoke: (id: number) => send(`/api/me/ai-tokens/${id}/revoke`, {}),
};
