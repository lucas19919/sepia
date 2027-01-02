import { lazy, Suspense, useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { me as whoAmI, signOut, SignedOut, type Me } from "./api";
import { clearLoadCache, describe, useLoad } from "./load";
import { useBeside, navigate, onLinkHover, replace, usePath, useSearch } from "./router";
import { announceSession, fetchAhead, onSessionChange, readAhead, standingOf } from "./ahead";
import { loadPages } from "./later";
import {
  AgentList, AgentModels, AgentPage, AppPlace, AppsPage, ChangePage, DecidedPage, DecisionGroup,
  Decisions, Dossier, DossierReport, Explorer, ExternalToolsPage, FlagList, Inbox,
  LinkedPage, MailServerPage, NewAgent, OntologyPage, QuarantinePage, RecordList, SealPage, Settings,
  SourcesPage, SystemsPage, TypePage, UploadsPage,
} from "./screens";
import { frameOf, movedTo } from "./spaces";
import { language, setLanguage, t, useLanguage } from "./i18n";
import { openCopilot } from "./copilot";
import { Shell } from "./components/Shell";
import { Button, NoPage } from "./ui";
import { forgetTitles } from "./components/Value";
import { forgetNames } from "./people";
import { appsChanged, forgetApps } from "./apps";
import { onNotices, startEvents, stopEvents } from "./events";
import { SignIn } from "./pages/SignIn";
import { Home } from "./pages/Home";
import { CONNECT_AI, takePending } from "./pending";
import { BuildFrame, viewOf, type BuildTab } from "./components/BuildTabs";
import type { AgentModelsView } from "./pages/AgentModels";
import { DecisionsFrame } from "./components/DecisionsFrame";
import { ExploreFrame } from "./components/ExploreFrame";
import { LoadingPage } from "./components/Loading";
import { SettingsFrame } from "./components/SettingsFrame";

const Setup = lazy(() => import("./pages/Setup").then((m) => ({ default: m.Setup })));
const ConnectBeside = lazy(() => import("./pages/Connect").then((m) => ({ default: m.ConnectBeside })));
const MailServerBeside = lazy(() => import("./pages/MailServer").then((m) => ({ default: m.MailServerBeside })));
const AllowAI = lazy(() => import("./pages/AllowAI").then((m) => ({ default: m.AllowAI })));
const SignedIn = lazy(() => import("./pages/SignedIn").then((m) => ({ default: m.SignedIn })));

/** Forgets what was read for the last person: record titles and the apps they may see. */
function forgetPerson() {
  forgetTitles();
  forgetNames();
  forgetApps();
}

function NotBuilt({ area }: { area: string }) {
  return <NoPage title={area}>{t("No page at this address.")}</NoPage>;
}

/** A dossier, or its export as a PDF with `?report`. The query changes without the path changing, so this follows it. */
function DossierOrReport(props: { me: Me; onSignedOut: () => void; typeName: string; id: string }) {
  const search = useSearch();
  return search.has("report") ? <DossierReport {...props} /> : <Dossier {...props} />;
}

/** A page of Build with its views, each in the address: Data's sources, uploads and external tools, Apps' apps and
 * systems, and Agents' agents and models. `tile` is what's open beside it, so opening one leaves the page as it is. */
function BuildPage({ at, view: given, tile, id, ...props }: { at: "data" | "apps" | "agents"; view?: string; tile?: string; id?: string; me: Me; onSignedOut: () => void; onMeChanged: () => void }) {
  const search = useSearch();
  const view = given ?? viewOf(at, search.get("view"));
  if (view === "uploads") return <UploadsPage {...props} />;
  if (view === "tools") return <ExternalToolsPage {...props} sheet={tile} id={id} />;
  if (view === "systems") return <SystemsPage {...props} sheet={tile} />;
  if (at === "data") return <SourcesPage {...props} tile={tile} />;
  if (at === "apps") return <AppsPage {...props} tile={tile} />;
  return view === "agents" ? <AgentList {...props} /> : <AgentModels {...props} view={view as AgentModelsView} />;
}

// Each screen lives in one of the four spaces, and its address starts with the space's name.
function Screen({ path, me, onSignedOut, onSignOut, onMeChanged }: { path: string; me: Me; onSignedOut: () => void; onSignOut: () => void; onMeChanged: () => void }) {
  const parts = path.split("/").filter(Boolean).map(decodeURIComponent);
  const props = { me, onSignedOut };
  switch (parts[0]) {
    case undefined:
      return <Home {...props} />;
    case "decisions": {
      // What waits, one group of it, the work given to the person, a type's signals, or what's decided. All of them sit
      // in Decisions' frame, whose column lists the groups. `/decisions/waiting` is the front too.
      let at = "overview";
      let content: ReactNode = <Decisions {...props} />;
      if (parts[1] === "work") [at, content] = ["work", <Inbox {...props} />];
      else if (parts[1] === "decided") [at, content] = ["decided", <DecidedPage onSignedOut={onSignedOut} />];
      else if (parts[1] === "signals") [at, content] = ["signals", <FlagList {...props} typeName={parts[2] ?? ""} rule={parts[3]} />];
      else if (parts[2]) {
        at = `${parts[1]}/${parts[2]}`;
        content = <DecisionGroup key={at} {...props} groupKey={at} />;
      }
      return (
        <DecisionsFrame me={me} at={at} routeKey={parts.join("/")} onSignedOut={onSignedOut}>
          <Suspense fallback={<LoadingPage path={path} />}>{content}</Suspense>
        </DecisionsFrame>
      );
    }
    case "explore": {
      // A type's records, one record's dossier, or the records one record links to. The dossier is where Open leads
      // from everywhere. All of them sit in Explore's frame, whose column lists the types.
      let content: ReactNode;
      if (parts[3]) content = <LinkedPage {...props} typeName={parts[1]} id={parts[2]} link={parts[3]} />;
      else if (parts[2]) content = <DossierOrReport {...props} typeName={parts[1]} id={parts[2]} />;
      else content = parts[1] ? <RecordList {...props} typeName={parts[1]} /> : <Explorer {...props} />;
      return (
        <ExploreFrame me={me} at={parts[1]} routeKey={parts.join("/")} onSignedOut={onSignedOut}>
          <Suspense fallback={<LoadingPage path={path} />}>{content}</Suspense>
        </ExploreFrame>
      );
    }
    case "build": {
      // A sealing link is its own page, outside Build's frame: whoever opens it without Build is told there's
      // nothing here, as for a link that isn't there.
      if (parts[1] === "data" && parts[2] === "seal") return <SealPage token={parts[3] ?? ""} />;
      let at: BuildTab = "data";
      let content: ReactNode;
      if (parts[1] === "agents") {
        at = "agents";
        if (parts[2] === "new") content = <NewAgent {...props} />;
        else content = parts[2] ? <AgentPage {...props} id={parts[2]} /> : <BuildPage at="agents" {...props} onMeChanged={onMeChanged} />;
      } else if (parts[1] === "apps") {
        at = "apps";
        content = <BuildPage at="apps" view={parts[2] ? "all" : undefined} tile={parts[2]} {...props} onMeChanged={onMeChanged} />;
      } else if (parts[1] === "systems" && parts[2] === "mail") {
        // The mail server Sepia runs, its setup and its health.
        at = "apps";
        content = (
          <div className="page">
            <MailServerPage {...props} />
          </div>
        );
      } else if (parts[1] === "systems") {
        // Storage's or backups' sheet, over Apps' systems.
        at = "apps";
        content = <BuildPage at="apps" view="systems" tile={parts[2]} {...props} onMeChanged={onMeChanged} />;
      } else if (parts[1] === "data" && parts[2] === "quarantine" && parts[3]) {
        at = "data";
        content = <QuarantinePage typeName={parts[3]} onSignedOut={onSignedOut} />;
      } else if (parts[1] === "connect") {
        // Connect is Sources' own board, and a system's sheet opens beside it.
        at = "data";
        content = <BuildPage at="data" view="sources" tile={parts[2] ? decodeURIComponent(parts[2]) : undefined} {...props} onMeChanged={onMeChanged} />;
      } else if (parts[1] === "tools") {
        // An external tool's sheet, over Data's list of them.
        at = "data";
        content = <BuildPage at="data" view="tools" tile={parts[2]} id={parts[3] ? decodeURIComponent(parts[3]) : undefined} {...props} onMeChanged={onMeChanged} />;
      } else if (parts[1] === "changes" && parts[2] === "new") {
        at = "data";
        content = <BuildPage at="data" view="sources" {...props} onMeChanged={onMeChanged} />;
      } else if (parts[1] === "changes" && parts[2]) {
        at = "ontology";
        content = <ChangePage {...props} name={decodeURIComponent(parts[2])} />;
      } else if (parts[1] === "changes") {
        // Changes were a tab of their own, and are Ontology's now.
        at = "ontology";
        content = <OntologyPage {...props} view="changes" />;
      } else if (parts[1] === "model" || parts[1] === "ontology") {
        at = "ontology";
        // A type is a page of its own under Ontology, at /build/model/<type>.
        content = parts[2] ? <TypePage {...props} key={parts[2]} name={parts[2]} /> : <OntologyPage {...props} />;
      } else if (parts[1] === "grow") {
        at = "ontology";
        // `/build/grow` opens Ontology's Changes with the dialog that describes one open.
        content = <OntologyPage {...props} view="changes" describing />;
      } else {
        // Sources, at /build/data, and Build itself, with its older address /build/sources.
        at = "data";
        content = <BuildPage at="data" {...props} onMeChanged={onMeChanged} />;
      }
      // A page's views and the sheets over them are one page, so going between them doesn't draw the frame again.
      const sources = !parts[1] || parts[1] === "sources" || parts[1] === "connect" || (parts[1] === "data" && parts[2] !== "quarantine") || (parts[1] === "changes" && parts[2] === "new") || parts[1] === "tools";
      const ontology = parts[1] === "changes" && !parts[2];
      const routeKey = sources ? "data" : ontology ? "model" : parts[1] === "apps" || (parts[1] === "systems" && parts[2] !== "mail") ? "apps" : parts.slice(1).join("/");
      return (
        <BuildFrame at={at} routeKey={routeKey}>
          <Suspense fallback={<LoadingPage path={path} />}>{content}</Suspense>
        </BuildFrame>
      );
    }
    case "apps":
      // An installed app's own place, on one of its tabs.
      return parts[1] ? <AppPlace {...props} onMeChanged={onMeChanged} app={parts[1]} entry={parts[2]} /> : <NotBuilt area={t("Page not found")} />;
    case "copilot":
      // The copilot is a panel, which this address opens (see `App`).
      return null;
    case "settings":
      return (
        <SettingsFrame me={me}>
          <Suspense fallback={<LoadingPage path={path} />}><Settings {...props} onSignOut={onSignOut} onMeChanged={onMeChanged} /></Suspense>
        </SettingsFrame>
      );
    case "setup":
      // The first-run setup is its own frame (see `App`), so anyone else who comes here lands on Home.
      return <Home {...props} />;
    default:
      return <NotBuilt area={t("Page not found")} />;
  }
}

/** What's shown when Sepia can't say who's signed in, for a reason other than the sign-in ending. */
function Unreachable({ problem, onRetry }: { problem: string; onRetry: () => void }) {
  return (
    <NoPage title={t("Sepia can't be reached")} action={<Button variant="primary" onClick={onRetry}>{t("Try again")}</Button>}>
      <span role="alert">{problem}</span>
    </NoPage>
  );
}

/** What a page asked to have set up, beside it: a system to connect, or the mail server Sepia runs. Only whoever may set
 * things up is offered it. */
function SetUpBeside({ me, onSignedOut }: { me: Me; onSignedOut: () => void }) {
  const at = useBeside();
  if (!at || !me.may_manage) return null;
  return at === "mail-server" ? <MailServerBeside onSignedOut={onSignedOut} /> : <ConnectBeside key={at} me={me} at={at} onSignedOut={onSignedOut} />;
}

export function App() {
  const path = usePath();
  // Each sign-in is a round of its own, and what's known about who's signed in belongs to the round it was read in, so
  // one person's answer is never shown after another signs in.
  const [round, setRound] = useState(0);
  const [signedOut, setSignedOut] = useState(false);
  // Set once the first admin leaves setup, by skipping or finishing, until who they are is read again.
  const [leftSetup, setLeftSetup] = useState(false);
  // The setup on screen, by who it's for and where. Its last step marks it finished while it still has what came in to
  // show, so it stays until the person goes on, whatever is read about them meanwhile.
  const inSetup = useRef<string | undefined>(undefined);
  // A problem reading who's signed in is an answer of its own, tagged with its round like a person is, so a problem
  // from the last sign-in never shows after the next. Only an ended sign-in is thrown, and goes to the sign-in form.
  const who = useLoad<{ round: number; me?: Me; problem?: string }>(
    () =>
      whoAmI().then(
        (me) => ({ round, me }),
        (error) => {
          if (error instanceof SignedOut) throw error;
          return { round, problem: describe(error) };
        },
      ),
    [round],
    () => {
      forgetPerson();
      clearLoadCache();
      setSignedOut(true);
    },
    // Who's signed in is never shown from the cache: it's what says whose the cache is.
    { fresh: true },
  );
  const answer = who.data?.round === round ? who.data : undefined;
  // Who's signed in is read again after a change in Settings, so a new role's rail shows at once. While it's read
  // again, or if that read fails for a moment, the last answer from this sign-in stays on screen.
  const known = useRef<{ round: number; me: Me } | undefined>(undefined);
  // Read again and found the same, they stay the same object, so nothing on screen is drawn again for it.
  if (answer?.me && answer.me !== known.current?.me && !(known.current?.round === round && JSON.stringify(known.current.me) === JSON.stringify(answer.me))) known.current = { round, me: answer.me };
  const current = signedOut ? undefined : known.current?.round === round ? known.current.me : undefined;
  // Another tab may have signed out or in as someone else, so who's signed in is read again when this tab comes back.
  const reread = who.reload;
  useEffect(() => {
    // A tab that comes back is seen and focused at the same moment, and one read answers both.
    let last = 0;
    const back = () => {
      if (document.visibilityState !== "visible" || Date.now() - last < 200) return;
      last = Date.now();
      reread();
    };
    const modelChanged = () => reread();
    // Another tab of Sepia that signs in or out says so at once, so nothing read here for the last person is kept
    // until this tab is looked at again.
    const signedElsewhere = () => {
      forgetPerson();
      clearLoadCache();
      reread();
    };
    const off = onSessionChange(signedElsewhere);
    window.addEventListener("focus", back);
    window.addEventListener("sepia:model-changed", modelChanged);
    document.addEventListener("visibilitychange", back);
    return () => {
      off();
      window.removeEventListener("focus", back);
      window.removeEventListener("sepia:model-changed", modelChanged);
      document.removeEventListener("visibilitychange", back);
    };
    // The listener only ever reads again, so it's set up once.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  // When it's someone else now, nothing kept for the last person stays. This happens while rendering, before the
  // screens below ask for anything as the new person, so their first requests aren't cleared away with the old ones.
  // The person's language comes with who they are, from any device, and shows before anything is painted.
  const shown = useLanguage();
  const chosen = current?.language;
  useLayoutEffect(() => {
    if (chosen && chosen !== language()) setLanguage(chosen);
  }, [chosen]);
  // The same goes when the person's clearance, role or compartments change: what was read at the old ones goes, and
  // the screens are drawn again from reads at the new ones.
  const currentId = current?.id;
  const standing = current ? standingOf(current) : undefined;
  const lastStanding = useRef<string | undefined>(undefined);
  if (standing !== undefined && lastStanding.current !== undefined && standing !== lastStanding.current) {
    forgetPerson();
    clearLoadCache();
  }
  if (standing !== undefined) lastStanding.current = standing;
  // A link pointed at starts its screen's reads, as this person, and the screen's code if it isn't loaded yet.
  useEffect(() => {
    if (!current) return;
    const me = current;
    return onLinkHover((href) => fetchAhead(href, me));
  }, [current]);
  // Once the first screen shows what it holds, every page's code and what's likely opened next are fetched, so going
  // there shows it at once.
  useEffect(() => {
    if (currentId === undefined) return;
    const timer = window.setInterval(() => {
      if (document.hidden || !document.querySelector(".main .page") || document.querySelector(".main [data-loading]")) return;
      window.clearInterval(timer);
      const me = known.current?.me;
      void loadPages();
      if (me) void readAhead(me);
    }, 1000);
    return () => window.clearInterval(timer);
  }, [currentId]);
  // One stream of live updates for whoever is signed in, started again as someone else and closed on sign-out.
  // An app or a model that went live elsewhere has the apps and who's signed in read again, so its types show.
  useEffect(() => {
    if (currentId === undefined) return;
    startEvents();
    const off = onNotices((notices) => {
      if (!notices.some((n) => n.kind === "apps")) return;
      clearLoadCache();
      appsChanged();
      reread();
    });
    return () => {
      off();
      stopEvents();
    };
    // `reread` only ever reads again.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [currentId]);
  // An address from before the six spaces goes to where its screen lives now.
  const asked = useSearch().toString();
  const moved = movedTo(path, asked && `?${asked}`);
  useEffect(() => {
    if (moved) replace(moved);
  }, [moved]);
  // A link to the copilot, or to one of its conversations, opens its panel over Home. A link's question is only put in
  // the box, never sent, so a link someone else made can't make the copilot ask as the person who opens it.
  const signedIn = current !== undefined;
  useEffect(() => {
    const kept = signedIn && path === "/" ? takePending() : undefined;
    if (kept) replace(kept);
  }, [path, signedIn]);
  useEffect(() => {
    if (!signedIn || (path !== "/copilot" && !path.startsWith("/copilot/"))) return;
    const params = new URLSearchParams(window.location.search);
    const session = Number(path.split("/")[2]);
    replace("/");
    if (Number.isInteger(session) && session > 0) openCopilot({ session });
    else openCopilot({ about: null, fresh: true, draft: params.get("q") ?? params.get("draft") ?? undefined });
  }, [path, signedIn]);

  if (moved) return null;
  if (signedOut) {
    return (
      <SignIn
        onSignedIn={() => {
          forgetPerson();
          clearLoadCache();
          announceSession();
          setSignedOut(false);
          setRound((r) => r + 1);
        }}
      />
    );
  }
  // The store didn't answer, or the network dropped: the person is still signed in, so they're asked to try again,
  // not to sign in.
  if (!current && answer?.problem) return <Unreachable problem={answer.problem} onRetry={who.reload} />;
  if (!current) return null;
  const leave = async () => {
    await signOut().catch(() => undefined);
    forgetPerson();
    clearLoadCache();
    announceSession();
    setSignedOut(true);
    navigate("/");
  };
  // A sign-in that ended while a screen or the sheet was reading goes to the sign-in form.
  const ended = () => {
    forgetPerson();
    clearLoadCache();
    setSignedOut(true);
  };
  // A tab that setup opened to sign in to a system, back from there.
  if (path === "/signed-in") return <Suspense fallback={<LoadingPage path={path} />}><SignedIn /></Suspense>;
  // A person's own AI asks to be let in, which a new install's first admin may do before the rest of setup.
  if (path === CONNECT_AI) return <Suspense fallback={<div className="front" aria-busy="true" />}><AllowAI me={current} onSignedOut={ended} /></Suspense>;
  // A new install's first admin sees only the setup frame, with no rail or search, until they finish or skip.
  // After a skip, Home's popup brings them back to it at /setup. Nobody else is ever told of setup.
  const here = `${round} ${current.id} ${path === "/setup"}`;
  if (current.setup && ((current.setup.open && !leftSetup) || path === "/setup")) inSetup.current = here;
  if (inSetup.current === here) {
    return (
      <Suspense fallback={<LoadingPage path={path} />}>
        <Setup
          me={current}
          onSignedOut={ended}
          onDone={(to?: string) => {
            setLeftSetup(true);
            inSetup.current = undefined;
            clearLoadCache();
            forgetApps();
            who.reload();
            navigate(to ?? "/");
          }}
        />
      </Suspense>
    );
  }
  return (
    // A new language renders every screen again in it, from the frame down.
    <Shell key={`${shown} ${standing}`} path={path} me={current} onSignedOut={ended} onSignOut={leave}>
      <Suspense fallback={<LoadingPage path={path} />}>
        <Screen key={`${standing} ${frameOf(path)}`} path={path} me={current} onSignOut={leave} onMeChanged={who.reload} onSignedOut={ended} />
      </Suspense>
      <Suspense fallback={null}>
        <SetUpBeside me={current} onSignedOut={ended} />
      </Suspense>
    </Shell>
  );
}
