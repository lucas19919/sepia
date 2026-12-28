// Every page but Home, each loaded when it's first opened, so the first load stays small. Once a page shows, the others
// load behind it (`loadPages`), and a page opened from a link starts loading with the app itself.

import { later } from "./later";

export const Explorer = later(() => import("./pages/Explorer").then((m) => m.Explorer));
export const RecordList = later(() => import("./pages/RecordList").then((m) => m.RecordList));
export const LinkedPage = later(() => import("./pages/Record").then((m) => m.LinkedPage));
export const Dossier = later(() => import("./pages/Dossier").then((m) => m.Dossier));
export const Decisions = later(() => import("./pages/Decisions").then((m) => m.Decisions));
export const DecisionGroup = later(() => import("./pages/DecisionGroup").then((m) => m.DecisionGroup));
export const FlagList = later(() => import("./pages/Flags").then((m) => m.FlagList));
export const Inbox = later(() => import("./pages/Inbox").then((m) => m.Inbox));
export const DecidedPage = later(() => import("./pages/Decided").then((m) => m.DecidedPage));
export const DossierReport = later(() => import("./pages/Exports").then((m) => m.DossierReport));
export const Settings = later(() => import("./pages/Settings").then((m) => m.Settings));
export const Guide = later(() => import("./pages/Guide").then((m) => m.Guide));
export const AgentList = later(() => import("./pages/AgentList").then((m) => m.AgentList));
export const AgentPage = later(() => import("./pages/Agents").then((m) => m.AgentPage));
export const NewAgent = later(() => import("./pages/AgentList").then((m) => m.NewAgent));
export const SourcesPage = later(() => import("./pages/Connect").then((m) => m.SourcesPage));
export const UploadsPage = later(() => import("./pages/Uploads").then((m) => m.UploadsPage));
export const QuarantinePage = later(() => import("./pages/Manager").then((m) => m.QuarantinePage));
export const ChangePage = later(() => import("./pages/Change").then((m) => m.ChangePage));
export const OntologyPage = later(() => import("./pages/Build").then((m) => m.OntologyPage));
export const TypePage = later(() => import("./pages/Model").then((m) => m.TypePage));
export const ExternalToolsPage = later(() => import("./pages/ExternalTools").then((m) => m.ExternalToolsPage));
export const SystemsPage = later(() => import("./pages/Systems").then((m) => m.SystemsPage));
export const MailServerPage = later(() => import("./pages/MailServer").then((m) => m.MailServerPage));
export const SealPage = later(() => import("./pages/Seal").then((m) => m.SealPage));
export const AgentModels = later(() => import("./pages/AgentModels").then((m) => m.AgentModels));
export const AppsPage = later(() => import("./pages/Apps").then((m) => m.AppsPage));
export const AppPlace = later(() => import("./pages/AppPlace").then((m) => m.AppPlace));

/** The page an address opens, for whoever loads its code ahead. */
export function screenAt(path: string): { load: () => Promise<unknown> } | undefined {
  const [space, second, third] = path.split("/").filter(Boolean);
  switch (space) {
    case "decisions":
      if (second === "signals") return FlagList;
      if (second === "work") return Inbox;
      if (second === "decided") return DecidedPage;
      return third ? DecisionGroup : Decisions;
    case "explore":
      if (path.split("/").filter(Boolean)[3]) return LinkedPage;
      return third ? Dossier : second ? RecordList : Explorer;
    case "settings":
      return Settings;
    case "guide":
      return Guide;
    case "apps":
      return second ? AppPlace : undefined;
    case "build":
      if (second === "agents") return third === "new" ? NewAgent : third ? AgentPage : AgentList;
      if (second === "apps") return AppsPage;
      if (second === "systems") return third === "mail" ? MailServerPage : SystemsPage;
      if (second === "tools") return ExternalToolsPage;
      if (second === "changes") return third === "new" ? SourcesPage : third ? ChangePage : OntologyPage;
      if (second === "model" || second === "ontology") return third ? TypePage : OntologyPage;
      if (second === "grow") return OntologyPage;
      if (second === "data" && third) return third === "seal" ? SealPage : QuarantinePage;
      return SourcesPage;
    default:
      return undefined;
  }
}
