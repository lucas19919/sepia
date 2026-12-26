// Setup's data: every place the firm's data lives, picked at
// once from the connector registry's live systems with search, spreadsheets and PDFs dropped anywhere, then each
// system signed in to in turn. Signing in is Build's Connect's: the login is checked, then sealed. A system that signs
// people in itself, such as Google, does it in a tab of its own, since what was dropped here is only on this page. Each spreadsheet is
// planned as Build's drop plans it, a line saying where it goes, and one that needs a look opens the drop's own view.
// Nothing is drafted or imported here unless that view does it: Building imports the rest and drafts the model from every
// system signed in to, as one change.

import { useEffect, useRef, useState, type Dispatch, type FormEvent, type SetStateAction } from "react";
import { IconCloud, IconDatabase, IconFile, IconFileSpreadsheet, IconPlus, IconMail, IconSearch, IconServer, IconShield, IconUpload, IconWebhook } from "@tabler/icons-react";
import { manager, tool, SignedOut, type SourceSettings } from "../api";
import { describe, useLoad } from "../load";
import { t } from "../i18n";
import { plural } from "../format";
import { Button, Field, Segmented, TextInput } from "../ui";
import type { Sources, System } from "../components/Sources";
import { QueueRow, SHEETS, SheetDrop, itemFor, planned, readiness, type Item as SheetItem } from "../components/SheetDrop";
import { PDFS, sorted } from "../components/PdfDrop";
import { type Plan, type Signin, Foot, Head, Line, Problem, Tile } from "./SetupFrame";
import { SIGNED_IN, type SignedInSaid } from "./SignedIn";

/** The systems shown first, in this order; the rest follow as the registry lists them, behind "All". */
const FIRST = ["postgres", "mysql", "sqlserver", "stripe", "salesforce", "hubspot", "files", "sheets", "excel", "s3", "google_drive", "onedrive", "webdav", "sftp"];
/** How many show before "All". */
const SHOWN = 12;
/** The most a file may be, as Sepia takes it. */
const LARGEST = 25 * 1024 * 1024;
const SHEET = /\.(csv|tsv|txt|xlsx)$/i;

const GLYPHS: Record<string, typeof IconFile> = { file: IconFile, shield: IconShield, cloud: IconCloud, server: IconServer, mail: IconMail, webhook: IconWebhook };

/** A system's icon, where it has no logo. */
export function SystemGlyph({ system, size = 20 }: { system?: System; size?: number }) {
  const Glyph = GLYPHS[system?.glyph ?? ""] ?? (system?.kind === "db" ? IconDatabase : IconFile);
  return <Glyph size={size} aria-hidden="true" />;
}

type Checked = { ok: boolean; message?: string; fix?: string; names?: string[] };

/** The live systems the data step offers: each one Sepia reads, with a login, but not a place backups go. */
function offered(sources?: Sources): System[] {
  const live = (sources?.systems ?? []).filter((s) => s.live && s.login && s.connector && s.kind !== "backups");
  const rank = (s: System) => (FIRST.includes(s.id) ? FIRST.indexOf(s.id) : FIRST.length + live.indexOf(s));
  return [...live].sort((a, b) => rank(a) - rank(b));
}

/** Where the firm's data lives: files, dropped anywhere on the page, and as many systems as it has. */
export function DataStep({ firm, plan, onPlan, onBack, onNext, onSignedOut }: {
  firm: string;
  plan: Plan;
  onPlan: Dispatch<SetStateAction<Plan>>;
  onBack: () => void;
  onNext: (plan: Plan) => void;
  onSignedOut: () => void;
}) {
  const found = useLoad<Sources>(() => tool("sources", {}) as Promise<Sources>, [], onSignedOut);
  const [search, setSearch] = useState("");
  const [all, setAll] = useState(false);
  const [over, setOver] = useState(false);
  const [problem, setProblem] = useState<string>();
  const [looking, setLooking] = useState<SheetItem>();
  const chooser = useRef<HTMLInputElement>(null);
  const list = useRef<HTMLUListElement>(null);
  // The last file comes into view as files join the list.
  const count = plan.sheets.length + plan.papers.length;
  const before = useRef(count);
  useEffect(() => {
    if (count > before.current) list.current?.lastElementChild?.scrollIntoView({ behavior: "smooth", block: "nearest" });
    before.current = count;
  }, [count]);
  const systems = offered(found.data);

  const flip = (id: string) => onPlan((now) => ({ ...now, picked: now.picked.includes(id) ? now.picked.filter((p) => p !== id) : [...now.picked, id] }));
  const sheet = (key: string, patch: Partial<SheetItem>) => onPlan((now) => ({ ...now, sheets: now.sheets.map((s) => (s.key === key ? { ...s, ...patch } : s)) }));
  const add = (files: FileList | File[] | null | undefined) => {
    const given = [...(files ?? [])];
    if (!given.length) return;
    const { pdfs, sheets: rest } = sorted(given);
    const sheets = rest.filter((f) => SHEET.test(f.name));
    const large = [...sheets, ...pdfs].filter((f) => f.size > LARGEST);
    const isNew = (known: File[]) => (f: File) => f.size <= LARGEST && !known.some((k) => k.name === f.name && k.size === f.size);
    const fresh = sheets.filter(isNew(plan.sheets.map((s) => s.file)));
    const papers = pdfs.filter(isNew(plan.papers));
    setProblem(
      large.length
        ? t("{name} is larger than 25 MB, the most Sepia takes. Split it into smaller files.", { name: large[0].name })
        : sheets.length < rest.length
          ? t("Only spreadsheets and PDFs can be dropped here.")
          : undefined,
    );
    if (papers.length) onPlan((now) => ({ ...now, papers: [...now.papers, ...papers] }));
    if (!fresh.length) return;
    // Each is planned as Build's drop plans it, a few at a time, so fifty files don't all ask at once.
    const at = Date.now();
    const items = fresh.map((f, n) => itemFor(f, at + n));
    onPlan((now) => ({ ...now, sheets: [...now.sheets, ...items] }));
    const waiting = [...items];
    const next = async () => {
      for (let item = waiting.shift(); item; item = waiting.shift()) sheet(item.key, await planned(item));
    };
    void Promise.all([next(), next(), next()]);
  };
  // Files drop anywhere on the page while this question is asked.
  const latest = useRef(add);
  latest.current = add;
  useEffect(() => {
    const isFiles = (e: DragEvent) => [...(e.dataTransfer?.types ?? [])].includes("Files");
    const dragover = (e: DragEvent) => {
      if (!isFiles(e)) return;
      e.preventDefault();
      setOver(true);
    };
    const leave = (e: DragEvent) => {
      if (!e.relatedTarget) setOver(false);
    };
    const drop = (e: DragEvent) => {
      if (!isFiles(e)) return;
      e.preventDefault();
      setOver(false);
      latest.current(e.dataTransfer?.files);
    };
    window.addEventListener("dragover", dragover);
    window.addEventListener("dragleave", leave);
    window.addEventListener("drop", drop);
    return () => {
      window.removeEventListener("dragover", dragover);
      window.removeEventListener("dragleave", leave);
      window.removeEventListener("drop", drop);
    };
  }, []);

  const query = search.trim().toLowerCase();
  const shown = query ? systems.filter((s) => s.name.toLowerCase().includes(query) || s.id.includes(query)) : all ? systems : systems.filter((s, i) => i < SHOWN || plan.picked.includes(s.id));

  // On: one sign-in for each system picked, keeping those already signed in to, and another database added on one.
  const proceed = () => {
    const kept = plan.queue.filter((q) => plan.picked.includes(q.system));
    const queue: Signin[] = [...kept, ...plan.picked.filter((id) => !kept.some((q) => q.system === id)).map((id) => ({ key: id, system: id, state: "waiting" as const }))];
    const connected = plan.connected.filter((c) => queue.some((q) => q.state === "done" && q.source === c.name));
    onPlan((now) => ({ ...now, queue, connected }));
    onNext({ ...plan, queue, connected });
  };
  const later = () => {
    const next = { ...plan, picked: [], queue: [], connected: [], sheets: [], papers: [] };
    onPlan((now) => ({ ...now, picked: [], queue: [], connected: [], sheets: [], papers: [] }));
    onNext(next);
  };

  const sheets = plan.sheets;
  return (
    <>
      <Head title={t("Where does {firm}'s data live?", { firm })} />
      {/* Before a file: one quiet place to drop them. After: the files themselves, in one card. */}
      <input ref={chooser} type="file" hidden multiple accept={`${SHEETS},${PDFS}`} onChange={(e) => { add(e.target.files); e.target.value = ""; }} aria-label={t("Choose files")} />
      {count ? (
        <div className="card wz-sheets">
          <ul ref={list} className="rows sd-queue" aria-label={t("Files")}>
            {sheets.map((i) => (
              <li key={i.key} data-file={i.file.name} data-state={readiness(i)}>
                <QueueRow item={i} onOpen={() => setLooking(i)} />
              </li>
            ))}
            {plan.papers.map((f) => (
              <li key={`${f.name} ${f.size}`} data-file={f.name}>
                <div className="row">
                  <span className="grow row-title truncate" title={f.name}>{f.name}</span>
                  <span className="meta">{t("Read at the end")}</span>
                </div>
              </li>
            ))}
          </ul>
          <div className="wz-sheets-foot">
            <Button variant="ghost" icon={<IconPlus size={14} aria-hidden="true" />} onClick={() => chooser.current?.click()}>{t("Add more")}</Button>
            <Button variant="ghost" onClick={() => onPlan((now) => ({ ...now, sheets: [], papers: [] }))}>{t("Remove all")}</Button>
          </div>
        </div>
      ) : (
        <div className="wz-files">
          <span className="ic"><IconUpload size={20} aria-hidden="true" /></span>
          <b className="grow">{t("Drop spreadsheets or PDFs")}</b>
          <Button onClick={() => chooser.current?.click()}>{t("Choose files")}</Button>
        </div>
      )}
      <Problem text={problem} />
      <label className="wz-search">
        <IconSearch size={18} aria-hidden="true" />
        <TextInput autoFocus type="search" aria-label={t("Search systems")} placeholder={t("Search {n} systems", { n: systems.length })} value={search} onChange={(e) => setSearch(e.target.value)} />
      </label>
      {found.problem ? <Problem text={found.problem} /> : null}
      <div className="wz-logos" role="group" aria-label={t("Systems")}>
        {shown.map((s, i) => (
          <Tile key={s.id} index={i} data={s.id} on={plan.picked.includes(s.id)} name={s.name} logo={s.logo} icon={<SystemGlyph system={s} size={24} />} onClick={() => flip(s.id)} />
        ))}
      </div>
      {!query && !all && systems.length > SHOWN ? (
        <Button variant="ghost" className="wz-more" onClick={() => setAll(true)}>{t("All {n}", { n: systems.length })}</Button>
      ) : null}
      {query && !shown.length ? <p className="meta wz-center">{t("No system called that. Add it later in Build.")}</p> : null}
      {over ? (
        <div className="wz-drop" aria-hidden="true">
          <span className="ic"><IconUpload size={28} /></span>
          <b>{t("Drop to add")}</b>
        </div>
      ) : null}
      {looking ? <SheetDrop files={[looking.file]} onClose={() => setLooking(undefined)} onImported={(_, outcome) => sheet(looking.key, { state: "done", outcome })} /> : null}
      <Foot onBack={onBack} onSkip={later}>
        <Button variant="primary" onClick={plan.picked.length || count ? proceed : later} data-go="">{t("Continue")}</Button>
      </Foot>
    </>
  );
}

/** A name for a new source: the database's, where it names one, else the system's, that no source has yet. */
function freeName(base: string, taken: Set<string>): string {
  let name = base.toLowerCase().replace(/[^a-z0-9_]+/g, "_").replace(/^[^a-z]+|_+$/g, "").slice(0, 32);
  if (!name) name = "source";
  if (!taken.has(name)) return name;
  for (let n = 2; ; n++) if (!taken.has(`${name}_${n}`)) return `${name}_${n}`;
}

/** Signing in to each system picked, one after another: the queue on the left, the one in hand on the right. */
export function SigninStep({ plan, onPlan, onBack, onNext, onSignedOut }: {
  plan: Plan;
  onPlan: (plan: Plan) => void;
  onBack: () => void;
  onNext: () => void;
  onSignedOut: () => void;
}) {
  const found = useLoad<Sources>(() => tool("sources", {}) as Promise<Sources>, [], onSignedOut);
  const [at, setAt] = useState<string | undefined>(() => plan.queue.find((q) => q.state === "waiting")?.key ?? plan.queue[0]?.key);
  const [login, setLogin] = useState<Record<string, string>>(() => plan.queue.find((q) => q.key === at)?.prefill ?? {});
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string>();

  const systemOf = (q: Signin) => found.data?.systems?.find((s) => s.id === q.system);
  const item = plan.queue.find((q) => q.key === at);
  const system = item ? systemOf(item) : undefined;
  const sealing = found.data?.connect?.sealing ?? false;
  const shape = system?.login;
  // The system signs the person in itself, where Sepia's app there is set. Otherwise the login is typed.
  const signsIn = sealing && system?.sign_in?.set ? system.sign_in : undefined;
  const fields = signsIn ? signsIn.fields : shape?.fields ?? [];

  const open = (q: Signin | undefined) => {
    setAt(q?.key);
    setLogin(q?.prefill ?? {});
    setProblem(undefined);
  };
  // On to the next one waiting after this one, else the first waiting, else the step is done.
  const onward = (queue: Signin[], from: string) => {
    const i = queue.findIndex((q) => q.key === from);
    const next = [...queue.slice(i + 1), ...queue.slice(0, i)].find((q) => q.state === "waiting");
    if (next) open(next);
    else onNext();
  };
  const settle = (q: Signin, change: Partial<Signin>, also: Partial<Plan> = {}) => {
    const queue = plan.queue.map((x) => (x.key === q.key ? { ...x, ...change } : x));
    onPlan({ ...plan, ...also, queue });
    onward(queue, q.key);
  };

  const baseFor = (q: Signin, s: System): SourceSettings => {
    const taken = new Set([
      ...(found.data?.sources ?? []).map((x) => x.name),
      ...(found.data?.adding ?? []).map((x) => x.name),
      ...(found.data?.sealed_logins ?? []).map((x) => x.source),
      ...plan.queue.filter((x) => x.key !== q.key && x.source).map((x) => x.source!),
    ]);
    const name = s.app ? s.source! : q.source ?? freeName(login.database?.trim() || s.source || s.id, taken);
    return { name, connector: s.connector!, ...(s.preset ? { preset: s.preset } : {}) };
  };
  const signedIn = (q: Signin, s: System, name: string, tables: number) => {
    setLogin({});
    const connected = { system: s.name, id: s.id, logo: s.logo ?? undefined, name, connector: s.connector!, preset: s.preset ?? undefined, app: s.app ?? undefined, tables };
    settle(q, { state: "done", source: name, tables }, { connected: [...plan.connected.filter((c) => c.name !== name), connected] });
  };

  // What was last sent to its own system to sign in to, until that tab says what came of it.
  const [waiting, setWaiting] = useState<{ key: string; base: SourceSettings }>();
  const heard = useRef<(said: SignedInSaid) => void>(() => {});
  heard.current = async (said) => {
    const q = plan.queue.find((x) => x.key === waiting?.key);
    const s = q ? systemOf(q) : undefined;
    if (!waiting || !q || !s || said.source !== waiting.base.name) return;
    setWaiting(undefined);
    if (said.problem) {
      setAt(q.key);
      setProblem(said.problem);
      return;
    }
    // It was checked on the way. Its tables are counted here, where Sepia reads it itself.
    const checked = s.app ? undefined : ((await manager.checkSource(waiting.base).catch(() => undefined)) as Checked | undefined);
    signedIn(q, s, waiting.base.name, checked?.names?.length ?? 0);
  };
  useEffect(() => {
    const channel = new BroadcastChannel(SIGNED_IN);
    channel.onmessage = (event: MessageEvent<SignedInSaid>) => heard.current(event.data);
    return () => channel.close();
  }, []);
  const signIn = async (q: Signin, s: System) => {
    // The tab is opened first, because a browser only lets a click open one.
    const tab = window.open("", "_blank");
    if (!tab) {
      setProblem(t("Your browser blocked the new tab. Allow it for this page, then try again."));
      return;
    }
    tab.opener = null;
    setBusy(true);
    try {
      const base = baseFor(q, s);
      const started = await manager.signIn({ ...base, login, origin: window.location.origin, setup: true });
      setWaiting({ key: q.key, base });
      tab.location.assign(started.location);
    } catch (error) {
      tab.close();
      if (error instanceof SignedOut) onSignedOut();
      setProblem(describe(error));
    } finally {
      setBusy(false);
    }
  };

  // Signs in as Connect does: the login is checked, then sealed, and never kept on the page once it is.
  const connect = async (event: FormEvent) => {
    event.preventDefault();
    if (!item || !system || busy) return;
    setProblem(undefined);
    if (signsIn) return signIn(item, system);
    setBusy(true);
    try {
      const base = baseFor(item, system);
      const checked = (sealing ? await manager.giveLogin({ ...base, login }) : await manager.checkSource(base)) as Checked;
      if (!checked.ok) {
        setProblem([checked.message, checked.fix].filter(Boolean).join(" "));
        return;
      }
      signedIn(item, system, base.name, checked.names?.length ?? 0);
    } catch (error) {
      if (error instanceof SignedOut) onSignedOut();
      setProblem(describe(error));
    } finally {
      setBusy(false);
    }
  };
  // Another database on the same server: its host and user carried over, never its password.
  const another = () => {
    if (!item) return;
    const prefill = Object.fromEntries(["host", "user"].filter((f) => login[f]?.trim()).map((f) => [f, login[f].trim()]));
    const fresh: Signin = { key: `${item.system}:${Date.now().toString(36)}`, system: item.system, state: "waiting", prefill };
    const i = plan.queue.findIndex((q) => q.key === item.key);
    onPlan({ ...plan, queue: [...plan.queue.slice(0, i + 1), fresh, ...plan.queue.slice(i + 1)] });
  };
  const later = () => {
    onPlan({ ...plan, queue: plan.queue.map((q) => (q.state === "waiting" ? { ...q, state: "skipped" as const } : q)) });
    onNext();
  };

  const label = (q: Signin) => (q.state === "done" && !systemOf(q)?.app ? q.source! : q.key === at && login.database?.trim() ? login.database.trim() : q.prefill?.database ?? systemOf(q)?.name ?? q.system);
  const filled = shape ? fields.every(([f]) => shape.optional.includes(f) || login[f]?.trim()) && (signsIn || !shape.secret || login[shape.secret[0]]) : false;
  // The cursor starts in the first field not filled in, such as the database when the host was carried over.
  const firstEmpty = fields.find(([f]) => !login[f]?.trim())?.[0];
  const connectedNow = plan.connected.find((c) => c.name === item?.source);

  return (
    <>
      <Head title={t("Sign in to each")} />
      {found.problem ? <Problem text={found.problem} /> : null}
      <div className="wz-signin">
        <ul className="wz-queue" aria-label={t("To sign in to")}>
          {plan.queue.map((q) => {
            const s = systemOf(q);
            return (
              <li key={q.key} className={`${q.key === at ? "now" : ""} ${q.state}`} data-queue={q.system} data-state={q.state}>
                <button type="button" onClick={() => open(q)} aria-current={q.key === at ? "step" : undefined}>
                  {s?.logo ? <img src={`/logos/${s.logo}.svg`} alt="" /> : <SystemGlyph system={s} size={18} />}
                  <span className="grow">{label(q)}</span>
                  <span className="st" aria-hidden="true">{q.state === "done" ? "✓" : q.state === "skipped" ? "–" : ""}</span>
                </button>
              </li>
            );
          })}
          {plan.sheets.length + plan.papers.length ? (
            <li className="done" data-queue="sheets">
              <div>
                <IconFileSpreadsheet size={18} aria-hidden="true" />
                <span className="grow">{plural(plan.sheets.length + plan.papers.length, t("file"), t("files"))}</span>
                <span className="st" aria-hidden="true">✓</span>
              </div>
            </li>
          ) : null}
        </ul>
        {item && system && shape ? (
          <form key={item.key} className="wz-card" onSubmit={connect} autoComplete="off" data-system={system.id}>
            <div className="wz-card-head">
              {system.logo ? <img src={`/logos/${system.logo}.svg`} alt="" /> : <SystemGlyph system={system} size={28} />}
              <b>{system.name}</b>
            </div>
            {item.state === "done" ? (
              <Line data="connected">
                {connectedNow?.app ? t("Signed in. {app} reads it once it's installed.", { app: system.app_name ?? system.app ?? "" }) : item.tables === 1 ? t("Signed in: 1 table.") : t("Signed in: {n} tables.", { n: item.tables ?? 0 })}
              </Line>
            ) : sealing ? (
              <div className="wz-two">
                {fields.map(([f, fieldLabel]) => (
                  <Field key={f} label={t(fieldLabel)}>
                    <TextInput autoFocus={f === firstEmpty} spellCheck={false} autoComplete="off" value={login[f] ?? ""} onChange={(e) => setLogin({ ...login, [f]: e.target.value })} />
                  </Field>
                ))}
                {shape.choice && !signsIn ? (
                  <Field label={t(shape.choice[1])}>
                    <Segmented
                      aria-label={t(shape.choice[1])}
                      value={login[shape.choice[0]] ?? shape.choice[2][0][0]}
                      onChange={(value) => setLogin({ ...login, [shape.choice![0]]: value })}
                      options={shape.choice[2].map(([value, l]) => ({ value, label: t(l) }))}
                    />
                  </Field>
                ) : null}
                {shape.secret && !signsIn ? (
                  <Field label={t(shape.secret[1])}>
                    <TextInput type="password" autoFocus={!firstEmpty} autoComplete="new-password" value={login[shape.secret[0]] ?? ""} onChange={(e) => setLogin({ ...login, [shape.secret![0]]: e.target.value })} />
                  </Field>
                ) : null}
              </div>
            ) : (
              <p className="small connect-env">{t("Set {needs} where Sepia runs to sign in here, or {env}.", { needs: "SEPIA_SECRETS_KEY", env: `SEPIA_SOURCE_${(system.source ?? system.id).toUpperCase()}_DSN` })}</p>
            )}
            {waiting?.key === item.key ? <p className="meta" role="status">{t("Finish signing in in the other tab.")}</p> : null}
            <Problem text={problem} />
            {item.state === "done" ? null : (
              <div className="wz-card-foot">
                <Button variant="ghost" onClick={() => settle(item, { state: "skipped" })} data-skip-one="">{t("Skip this one")}</Button>
                <span className="grow" />
                {system.kind === "db" ? <Button onClick={another} data-another="">{t("+ Another database here")}</Button> : null}
                <Button variant="primary" type="submit" disabled={busy || (sealing && !filled)}>{busy ? t("Connecting…") : signsIn ? t("Sign in with {provider}", { provider: signsIn.with }) : t("Connect")}</Button>
              </div>
            )}
          </form>
        ) : (
          <div className="wz-card" aria-busy={!found.data}>
            <Problem text={problem} />
          </div>
        )}
      </div>
      <Foot onBack={onBack} onSkip={later}>
        {plan.queue.some((q) => q.state === "waiting") ? null : <Button variant="primary" onClick={onNext}>{t("Continue")}</Button>}
      </Foot>
    </>
  );
}
