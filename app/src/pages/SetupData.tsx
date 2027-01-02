// Setup's data: files dropped anywhere on the page, and the systems signed in to, one at a time. A system that signs
// people in itself does it in a tab of its own, since what was dropped is only on this page.

import { useEffect, useRef, useState, type Dispatch, type SetStateAction } from "react";
import { IconCloud, IconDatabase, IconDots, IconFile, IconPlus, IconMail, IconSearch, IconServer, IconShield, IconUpload, IconWebhook } from "@tabler/icons-react";
import { Logo } from "../components/Logo";
import { manager, tool, SignedOut, type SourceSettings } from "../api";
import { describe, useLoad } from "../load";
import { t } from "../i18n";
import { plural } from "../format";
import { Button, Field, None, Problem, Segmented, TextInput } from "../ui";
import type { Sources, System } from "../components/Sources";
import { QueueRow, SHEETS, SheetDrop, itemFor, planned, readiness, type Item as SheetItem } from "../components/SheetDrop";
import { PDFS, sorted } from "../components/PdfDrop";
import { type Plan, NO_PLAN, Panel, Tile } from "./SetupFrame";
import { SIGNED_IN, type SignedInSaid } from "./SignedIn";

/** The systems shown first, in this order; the rest follow as the registry lists them, behind "All". */
const FIRST = ["postgres", "salesforce", "hubspot", "stripe", "google_drive", "onedrive", "sheets", "excel", "mysql", "sqlserver", "files", "s3", "webdav", "sftp"];
/** How many show before "All". */
const SHOWN = 5;
/** The most a file may be, as Sepia takes it. */
const LARGEST = 25 * 1024 * 1024;
const SHEET = /\.(csv|tsv|txt|xlsx)$/i;

const GLYPHS: Record<string, typeof IconFile> = { file: IconFile, shield: IconShield, cloud: IconCloud, server: IconServer, mail: IconMail, webhook: IconWebhook };

/** A system's icon, where it has no logo. */
function SystemGlyph({ system, size = 20 }: { system?: System; size?: number }) {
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

/** What the firm's data is in: files, and as many systems as it has. `firm` says what its website did of it. */
export function DataStep({ firm, plan, onPlan, onConnect, onBack, onNext, onSignedOut }: {
  firm?: { name: string; line?: string };
  plan: Plan;
  onPlan: Dispatch<SetStateAction<Plan>>;
  onConnect: (system: string) => void;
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
  const count = plan.connected.length + plan.sheets.length + plan.papers.length;
  const before = useRef(count);
  useEffect(() => {
    if (count > before.current) list.current?.lastElementChild?.scrollIntoView({ behavior: "smooth", block: "nearest" });
    before.current = count;
  }, [count]);
  const systems = offered(found.data);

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
  const shown = query ? systems.filter((s) => s.name.toLowerCase().includes(query) || s.id.includes(query)) : systems;
  // Nothing given here, it stays on Home's list of what's left.
  const later = () => {
    onPlan(NO_PLAN);
    onNext(NO_PLAN);
  };

  const sheets = plan.sheets;
  return (
    <Panel
      at="data"
      title={t("Your data")}
      line={firm?.line ? `${firm.name} · ${firm.line}` : t("Drop files, or connect a system.")}
      ready={count > 0 && !all}
      onGo={() => onNext(plan)}
      onBack={all ? () => { setAll(false); setSearch(""); } : onBack}
      onLater={later}
    >
      {/* Before a file: one large place to drop them. After: what was given, in one list. */}
      <input ref={chooser} type="file" hidden multiple accept={`${SHEETS},${PDFS}`} onChange={(e) => { add(e.target.files); e.target.value = ""; }} aria-label={t("Choose files")} />
      {all ? null : count ? (
        <div className="wizard-sheets">
          <ul ref={list} className="rows import-queue" aria-label={t("Your data")}>
            {plan.connected.map((c) => (
              <li key={c.name} data-connected={c.id}>
                <div className="row">
                  {c.logo ? <Logo name={c.logo} /> : <IconDatabase size={18} aria-hidden="true" />}
                  <span className="grow row-title truncate">{c.system}</span>
                  <span className="meta">{c.app ? t("Connected") : plural(c.tables, t("table"), t("tables"))}</span>
                </div>
              </li>
            ))}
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
          <div className="wizard-sheets-foot">
            <Button variant="ghost" icon={<IconPlus size={14} aria-hidden="true" />} onClick={() => chooser.current?.click()}>{t("Add more")}</Button>
            {sheets.length + plan.papers.length ? <Button variant="ghost" onClick={() => onPlan((now) => ({ ...now, sheets: [], papers: [] }))}>{t("Remove files")}</Button> : null}
          </div>
        </div>
      ) : (
        <button type="button" className="wizard-files" onClick={() => chooser.current?.click()}>
          <span className="ic"><IconUpload size={28} aria-hidden="true" /></span>
          <b>{t("Drop your files")}</b>
          <span className="meta">{t("Spreadsheets, PDFs and scans")}</span>
        </button>
      )}
      <Problem>{problem ?? found.problem}</Problem>
      {all ? (
        <>
          <label className="wizard-search">
            <IconSearch size={18} aria-hidden="true" />
            <TextInput autoFocus type="search" aria-label={t("Search systems")} placeholder={t("Search {n} systems", { n: systems.length })} value={search} onChange={(e) => setSearch(e.target.value)} />
          </label>
          <fieldset className="wizard-tiles" aria-label={t("Systems")}>
            {shown.map((s, i) => (
              <Tile key={s.id} index={i} data={s.id} on={false} name={s.name} logo={s.logo} icon={<SystemGlyph system={s} size={24} />} onClick={() => onConnect(s.id)} />
            ))}
          </fieldset>
          {query && !shown.length ? <None className="wizard-center">{t("No system called that. Add it later in Build.")}</None> : null}
        </>
      ) : systems.length ? (
        <fieldset className="wizard-tiles" aria-label={t("Systems")}>
          {systems.filter((s) => s.logo).slice(0, SHOWN).map((s, i) => (
            <Tile key={s.id} index={i} data={s.id} on={false} name={s.name} logo={s.logo} onClick={() => onConnect(s.id)} />
          ))}
          <Tile index={SHOWN} data="all" on={false} name={t("All")} icon={<IconDots size={24} aria-hidden="true" />} onClick={() => setAll(true)} />
        </fieldset>
      ) : null}
      {over ? (
        <div className="wizard-drop" aria-hidden="true">
          <span className="ic"><IconUpload size={28} /></span>
          <b>{t("Drop to add")}</b>
        </div>
      ) : null}
      {looking ? <SheetDrop files={[looking.file]} onClose={() => setLooking(undefined)} onImported={(_, outcome) => sheet(looking.key, { state: "done", outcome })} /> : null}
    </Panel>
  );
}

/** A name for a new source: the database's, where it names one, else the system's, that no source has yet. */
function freeName(base: string, taken: Set<string>): string {
  let name = base.toLowerCase().replace(/[^a-z0-9_]+/g, "_").replace(/^[^a-z]+|_+$/g, "").slice(0, 32);
  if (!name) name = "source";
  if (!taken.has(name)) return name;
  for (let n = 2; ; n++) if (!taken.has(`${name}_${n}`)) return `${name}_${n}`;
}

/** Signing in to one system. Once it's in, it's back to the files and systems it joins. */
export function SigninStep({ id, plan, onPlan, onDone, onSignedOut }: { id: string; plan: Plan; onPlan: Dispatch<SetStateAction<Plan>>; onDone: () => void; onSignedOut: () => void }) {
  const found = useLoad<Sources>(() => tool("sources", {}) as Promise<Sources>, [], onSignedOut);
  const [login, setLogin] = useState<Record<string, string>>({});
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string>();

  const system = found.data?.systems?.find((s) => s.id === id);
  const sealing = found.data?.connect?.sealing ?? false;
  const shape = system?.login;
  // The system signs the person in itself, where Sepia's app there is set. Otherwise the login is typed.
  const signsIn = sealing && system?.sign_in?.set ? system.sign_in : undefined;
  const fields = signsIn ? signsIn.fields : shape?.fields ?? [];

  const baseFor = (s: System): SourceSettings => {
    const taken = new Set([
      ...(found.data?.sources ?? []).map((x) => x.name),
      ...(found.data?.adding ?? []).map((x) => x.name),
      ...(found.data?.sealed_logins ?? []).map((x) => x.source),
      ...plan.connected.map((c) => c.name),
    ]);
    const name = s.app ? s.source! : freeName(login.database?.trim() || s.source || s.id, taken);
    return { name, connector: s.connector!, ...(s.preset ? { preset: s.preset } : {}) };
  };
  const signedIn = (s: System, name: string, tables: number) => {
    const connected = { system: s.name, id: s.id, logo: s.logo ?? undefined, name, connector: s.connector!, preset: s.preset ?? undefined, app: s.app ?? undefined, tables };
    onPlan((now) => ({ ...now, connected: [...now.connected.filter((c) => c.name !== name), connected] }));
    onDone();
  };

  // What was last sent to its own system to sign in to, until that tab says what came of it.
  const [waiting, setWaiting] = useState<SourceSettings>();
  const heard = useRef<(said: SignedInSaid) => void>(() => {});
  heard.current = async (said) => {
    if (!waiting || !system || said.source !== waiting.name) return;
    setWaiting(undefined);
    if (said.problem) {
      setProblem(said.problem);
      return;
    }
    // It was checked on the way. Its tables are counted here, where Sepia reads it itself.
    const checked = system.app ? undefined : ((await manager.checkSource(waiting).catch(() => undefined)) as Checked | undefined);
    signedIn(system, waiting.name, checked?.names?.length ?? 0);
  };
  useEffect(() => {
    const channel = new BroadcastChannel(SIGNED_IN);
    channel.onmessage = (event: MessageEvent<SignedInSaid>) => heard.current(event.data);
    return () => channel.close();
  }, []);
  const signIn = async (s: System) => {
    // The tab is opened first, because a browser only lets a click open one.
    const tab = window.open("", "_blank");
    if (!tab) {
      setProblem(t("Your browser blocked the new tab. Allow it for this page, then try again."));
      return;
    }
    tab.opener = null;
    setBusy(true);
    try {
      const base = baseFor(s);
      const started = await manager.signIn({ ...base, login, origin: window.location.origin, setup: true });
      setWaiting(base);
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
  const connect = async () => {
    if (!system || busy) return;
    setProblem(undefined);
    if (signsIn) return signIn(system);
    setBusy(true);
    try {
      const base = baseFor(system);
      const checked = (sealing ? await manager.giveLogin({ ...base, login }) : await manager.checkSource(base)) as Checked;
      if (!checked.ok) setProblem([checked.message, checked.fix].filter(Boolean).join(" "));
      else signedIn(system, base.name, checked.names?.length ?? 0);
    } catch (error) {
      if (error instanceof SignedOut) onSignedOut();
      setProblem(describe(error));
    } finally {
      setBusy(false);
    }
  };

  const filled = shape ? fields.every(([f]) => shape.optional.includes(f) || login[f]?.trim()) && (signsIn || !shape.secret || login[shape.secret[0]]) : false;
  return (
    <Panel
      at="data"
      title={system?.name ?? t("Your data")}
      line={t("Sepia only reads what this login may see.")}
      busy={busy && t("Connecting…")}
      go={signsIn ? t("Sign in with {provider}", { provider: signsIn.with }) : undefined}
      ready={Boolean(system && shape) && (!sealing || Boolean(filled))}
      onGo={() => void connect()}
      onBack={onDone}
    >
      <Problem>{found.problem}</Problem>
      {system && shape ? (
        <div className="setup-ask" data-system={system.id}>
          {sealing ? (
            <>
              {fields.map(([f, fieldLabel], i) => (
                <Field key={f} label={t(fieldLabel)}>
                  <TextInput autoFocus={!i} spellCheck={false} autoComplete="off" value={login[f] ?? ""} onChange={(e) => setLogin({ ...login, [f]: e.target.value })} />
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
                  <TextInput type="password" autoFocus={!fields.length} autoComplete="new-password" value={login[shape.secret[0]] ?? ""} onChange={(e) => setLogin({ ...login, [shape.secret![0]]: e.target.value })} />
                </Field>
              ) : null}
            </>
          ) : (
            <p className="small connect-env">{t("Set {needs} where Sepia runs to sign in here, or {env}.", { needs: "SEPIA_SECRETS_KEY", env: `SEPIA_SOURCE_${(system.source ?? system.id).toUpperCase()}_DSN` })}</p>
          )}
          {waiting ? <output className="meta">{t("Finish signing in in the other tab.")}</output> : null}
          <Problem>{problem}</Problem>
        </div>
      ) : null}
    </Panel>
  );
}
