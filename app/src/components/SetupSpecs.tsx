// Every setup Settings offers, channels, AI providers, sign-in and the audit feed, as specs: what each asks and where it lives.

import { IconInbox, IconKey, IconMail, IconPlugConnected, IconServer, IconShieldCheck } from "@tabler/icons-react";
import { Logo } from "./Logo";
import { k, t } from "../i18n";

export type Given = "env" | "sealed" | null;

type Pairs = [string, string][];

type ChatState = { id: ChatId; on: boolean; summary?: string | null; pairs?: Pairs | null; given: Record<string, Given>; waiting?: number; system?: string | null; level?: string | null };

export type ModelRow = { name: string; model: string; provider?: string | null; sees: string; level: string; compartments: string[]; key: Given; keyless: boolean; jobs: string[]; runs: string; chat: boolean; search: boolean; rerank: boolean };

/** A model Sepia runs itself, for `embeddings` or `reranking`, and whether its files are there. */
export type LocalModel = { name: string; job: string; there: boolean };

/** What Sepia runs itself: its models, the one in use for each job a provider's model hasn't got, whether somebody chose
 * it, and how many passages reranking reads for a search. */
type LocalModels = { models: LocalModel[]; embeddings: LocalUse; reranking: LocalUse; scans: LocalUse; reads: number };

type LocalUse = { model?: string | null; chosen: boolean };

/** A provider that's connected: its models share its address and its key. `id` is one of its models' names. */
export type Connection = { id: string; provider: string; name: string; host: string; key: Given; keyless: boolean; models: string[] };

type SignInState = { provider: string; name: string; pairs: Pairs; secret: Given };

/** The firm's mailbox an app keeps as threads: its system, and where its login comes from, never what it is. */
type MailboxState = { system: string; level: string; login: { set: boolean; sealed?: boolean; from?: Given }; pairs: Pairs };

/** The SIEM the audit log is sent to: where, how far it's got, and where its token comes from, never the token. */
type SiemState = { on: boolean; host?: string; auth?: string; summary?: string; pairs?: Pairs; problem?: boolean; given: Record<string, Given> };

export type SetupsRead = {
  mailbox?: MailboxState | null;
  sealing: boolean;
  how_to_seal: string;
  levels: string[];
  compartments: string[];
  chats: ChatState[];
  models: ModelRow[];
  connections: Connection[];
  /** The model each job uses, by the job: `agents` is every agent without its own. */
  defaults: Record<string, string>;
  local: LocalModels;
  providers: { id: string; name: string; runs: string }[];
  sign_in?: SignInState | null;
  siem?: SiemState | null;
};

type ChatId = "slack" | "teams" | "discord" | "email";

type ProviderId = "anthropic" | "openai" | "azure" | "gemini" | "mistral" | "fireworks" | "together" | "groq" | "cerebras" | "openrouter" | "deepinfra" | "nebius" | "huggingface" | "ollama" | "other";

type SignInId = "entra" | "okta" | "google" | "oidc";

type SetupId = ChatId | "mailbox" | ProviderId | SignInId | "siem";

export type Where = "channels" | "ai" | "access";

/** A field a step asks for: secret ones are typed hidden and sealed. `keep` names the key that, once given, lets it be
 * left empty. */
type Ask = { name: string; label: string; hint?: string; secret?: boolean; value?: string; optional?: boolean; keep?: string; options?: [string, string][] };

export type Step =
  | { t: "open"; title: string; button: string; done: string; href: (origin: string) => string; copy?: boolean }
  | { t: "paste"; title: string; fields: Ask[]; copy?: boolean }
  | { t: "address"; title: string }
  | { t: "server"; title: string }
  | { t: "download"; title: string };

export type Choice = "ceiling" | "places" | "approve" | "people" | "digest" | "model" | "runs" | "who";

export type Spec = { id: SetupId; name: string; short: string; logo?: string; glyph?: "mail" | "inbox" | "api" | "key" | "audit" | "machine"; where: Where; may?: string; steps: Step[]; choices: Choice[]; ask: [string, string][] };

const SLACK_MANIFEST = {
  display_information: { name: "Sepia", description: "Decisions and questions from Sepia." },
  features: {
    bot_user: { display_name: "Sepia", always_online: true },
    app_home: { messages_tab_enabled: true, messages_tab_read_only_enabled: false },
    slash_commands: [{ command: "/sepia", description: "Ask Sepia, or link your account", should_escape: false }],
  },
  oauth_config: { scopes: { bot: ["app_mentions:read", "channels:read", "chat:write", "commands", "im:history", "im:read", "im:write", "users:read", "users:read.email"] } },
  settings: { event_subscriptions: { bot_events: ["app_mention", "message.im"] }, interactivity: { is_enabled: true }, socket_mode_enabled: true, org_deploy_enabled: false, token_rotation_enabled: false },
};

const keyFields = (hint?: string): Ask[] => [{ name: "key", label: k("API key"), hint, secret: true }];

/** A provider that runs other makers' models, which only needs its key. */
const hosted = (id: ProviderId, name: string, short = name): Spec => ({
  id, name, short, logo: id, where: "ai", may: k("It may see"), steps: [{ t: "paste", title: k("Your key"), fields: keyFields() }], choices: ["model", "ceiling", "runs"],
  ask: [[k("Where's my key?"), k("In its console, under API keys. A key for Sepia alone makes it easy to stop later.")]],
});

/** Every setup, in the order they show. */
export const SPECS: Record<SetupId, Spec> = {
  slack: {
    id: "slack", name: "Slack", short: "Slack", logo: "slack", where: "channels", may: k("Slack may show"),
    steps: [
      { t: "open", title: k("Sepia's app"), button: k("Create it in Slack"), done: k("Created in Slack"), href: () => `https://api.slack.com/apps?new_app=1&manifest_json=${encodeURIComponent(JSON.stringify(SLACK_MANIFEST))}` },
      { t: "paste", title: k("Paste from Slack"), fields: [{ name: "bot_token", label: k("Bot token"), hint: "xoxb-…", secret: true, keep: "bot_token" }, { name: "app_token", label: k("App token"), hint: "xapp-…", secret: true, keep: "app_token" }] },
    ],
    choices: ["ceiling", "places", "approve", "people"],
    ask: [[k("Where's the bot token?"), k("On your app's page in Slack, under OAuth & Permissions. It starts xoxb-.")], [k("And the app token?"), k("Basic Information, then App-Level Tokens, with connections:write. It starts xapp-.")], [k("Does Sepia need a public address?"), k("No. Slack talks to Sepia over a connection Sepia opens, so it works on this machine too.")]],
  },
  teams: {
    id: "teams", name: "Microsoft Teams", short: "Teams", logo: "teams", where: "channels", may: k("Teams may show"),
    steps: [
      { t: "address", title: k("Sepia's address") },
      { t: "open", title: k("Sepia's bot"), button: k("Create it in Azure"), done: k("Created in Azure"), href: () => "https://portal.azure.com/#create/Microsoft.AzureBot" },
      { t: "paste", title: k("Paste from Azure"), fields: [{ name: "domain", label: k("Microsoft domain"), hint: "acme.example", keep: "app_id" }, { name: "app_id", label: k("App ID"), hint: "00000000-0000-…", keep: "app_id" }, { name: "client_secret", label: k("Client secret"), secret: true, keep: "client_secret" }] },
      { t: "download", title: k("In Teams") },
    ],
    choices: ["ceiling", "approve", "people"],
    ask: [[k("Why does Teams need an address?"), k("Teams sends each message to Sepia, so Sepia must answer at an https address on the internet.")], [k("Where's the client secret?"), k("In Azure, on your bot's app registration: Certificates & secrets.")], [k("What's the messaging endpoint?"), k("Sepia's address, then /api/teams/messages. Put it on the bot in Azure, under Configuration.")]],
  },
  discord: {
    id: "discord", name: "Discord", short: "Discord", logo: "discord", where: "channels", may: k("Discord may show"),
    steps: [
      { t: "open", title: k("Sepia's bot"), button: k("Create it in Discord"), done: k("Created in Discord"), href: () => "https://discord.com/developers/applications" },
      { t: "paste", title: k("Paste from Discord"), fields: [{ name: "bot_token", label: k("Bot token"), secret: true, keep: "bot_token" }] },
      { t: "server", title: k("Your server") },
    ],
    choices: ["ceiling", "places", "approve", "people"],
    ask: [[k("Where's the bot token?"), k("In the Discord Developer Portal: your app, then Bot, then Reset Token.")], [k("Does Sepia need a public address?"), k("No. Discord talks to Sepia over its gateway, a connection Sepia opens.")]],
  },
  email: {
    id: "email", name: k("Email"), short: k("Email"), glyph: "mail", where: "channels", may: k("Mail may carry"),
    steps: [{ t: "paste", title: k("Sepia's mailbox"), fields: [{ name: "address", label: k("Address"), hint: "finance@acme.example" }, { name: "password", label: k("Password"), secret: true }, { name: "server", label: k("Mail server, if Sepia can't find it"), hint: "mail.acme.example", optional: true }] }],
    choices: ["ceiling", "digest"],
    ask: [[k("Which mailbox?"), k("One that's only Sepia's, such as sepia@ or finance@. Replies to its mail come back here.")], [k("Which server does it use?"), k("Sepia finds it from the address. Give it only if Sepia can't.")]],
  },
  mailbox: {
    id: "mailbox", name: k("Mailbox"), short: k("Mailbox"), glyph: "inbox", where: "channels",
    steps: [{ t: "paste", title: k("The firm's mailbox"), fields: [{ name: "address", label: k("Address"), hint: "hello@acme.example" }, { name: "password", label: k("Password or API key"), secret: true }, { name: "server", label: k("Mail server, if Sepia can't find it"), hint: "mail.acme.example", optional: true }, { name: "user", label: k("Account, if not the address"), optional: true }] }],
    choices: [],
    ask: [[k("Which mail servers work?"), k("Stalwart and any other that speaks JMAP, which Sepia tries first. Any other is read over IMAP and sent through over SMTP.")], [k("Which mailbox?"), k("The one the firm writes to its clients from. Sepia files its mail into threads, and sends only replies a person approved.")]],
  },
  anthropic: { id: "anthropic", name: "Anthropic", short: "Anthropic", logo: "anthropic", where: "ai", may: k("It may see"), steps: [{ t: "paste", title: k("Your key"), fields: keyFields("sk-ant-…") }], choices: ["model", "ceiling", "runs"], ask: [[k("Where's my key?"), k("console.anthropic.com, then API keys. A key for Sepia alone makes it easy to stop later.")]] },
  openai: { id: "openai", name: "OpenAI", short: "OpenAI", logo: "openai", where: "ai", may: k("It may see"), steps: [{ t: "paste", title: k("Your key"), fields: keyFields("sk-…") }], choices: ["model", "ceiling", "runs"], ask: [[k("Where's my key?"), k("platform.openai.com, then API keys.")]] },
  azure: {
    id: "azure", name: "Azure OpenAI", short: "Azure OpenAI", logo: "azure", where: "ai", may: k("It may see"),
    steps: [{ t: "paste", title: k("Your deployment"), fields: [{ name: "endpoint", label: k("Endpoint"), hint: "https://acme.openai.azure.com" }, { name: "key", label: k("Key"), secret: true }] }],
    choices: ["model", "ceiling", "runs"],
    ask: [[k("Where's the endpoint?"), k("In the Azure portal: your OpenAI resource, Keys and Endpoint.")]],
  },
  gemini: { id: "gemini", name: "Google Gemini", short: "Gemini", logo: "gemini", where: "ai", may: k("It may see"), steps: [{ t: "paste", title: k("Your key"), fields: keyFields() }], choices: ["model", "ceiling", "runs"], ask: [[k("Where's my key?"), k("aistudio.google.com, then Get API key.")]] },
  mistral: { id: "mistral", name: "Mistral", short: "Mistral", logo: "mistral", where: "ai", may: k("It may see"), steps: [{ t: "paste", title: k("Your key"), fields: keyFields() }], choices: ["model", "ceiling", "runs"], ask: [[k("Where's my key?"), k("console.mistral.ai, then API keys.")]] },
  fireworks: hosted("fireworks", "Fireworks AI", "Fireworks"),
  together: hosted("together", "Together AI", "Together"),
  groq: hosted("groq", "Groq"),
  cerebras: hosted("cerebras", "Cerebras"),
  openrouter: hosted("openrouter", "OpenRouter"),
  deepinfra: hosted("deepinfra", "DeepInfra"),
  nebius: hosted("nebius", "Nebius"),
  huggingface: hosted("huggingface", "Hugging Face"),
  ollama: {
    id: "ollama", name: "Ollama", short: "Ollama", logo: "ollama", where: "ai", may: k("Clearance ceiling"),
    steps: [{ t: "paste", title: k("Server address"), fields: [{ name: "address", label: k("Address"), value: "http://localhost:11434" }] }],
    choices: ["model", "ceiling", "runs"],
    ask: [[k("Is anything sent outside?"), k("No. A model on this machine sees only what you allow below, and it never leaves the machine.")]],
  },
  other: {
    id: "other", name: k("Any other API"), short: k("Other API"), glyph: "api", where: "ai", may: k("It may see"),
    steps: [{ t: "paste", title: k("Its address"), fields: [{ name: "address", label: k("Address"), hint: "https://…/v1" }, { name: "key", label: k("Key, if it needs one"), secret: true, optional: true }] }],
    choices: ["model", "ceiling", "runs"],
    ask: [
      [k("Which APIs work?"), k("Any that speaks OpenAI's format, which most model servers do.")],
      [k("And for reranking?"), k("Cohere, Voyage and Jina, and your own server with vLLM or llama.cpp. Give the address up to /v1.")],
    ],
  },
  entra: {
    id: "entra", name: "Microsoft Entra ID", short: "Entra ID", logo: "microsoft", where: "access",
    steps: [
      { t: "open", title: k("Register Sepia"), copy: true, button: k("Open Entra"), done: k("Registered in Entra"), href: () => "https://entra.microsoft.com/#view/Microsoft_AAD_RegisteredApps/ApplicationsListBlade" },
      { t: "paste", title: k("Paste from Entra"), fields: [{ name: "domain", label: k("Microsoft domain"), hint: "acme.example" }, { name: "client_id", label: k("Application ID"), hint: "00000000-0000-…" }, { name: "client_secret", label: k("Client secret"), secret: true, keep: "secret" }] },
    ],
    choices: ["who"],
    ask: [[k("Where's the application ID?"), k("Entra admin center: App registrations, then Sepia. It's on the overview.")], [k("Who can sign in?"), k("Anyone whose account in Sepia has the same email as their Microsoft account. Passwords keep working beside it.")]],
  },
  okta: {
    id: "okta", name: "Okta", short: "Okta", logo: "okta", where: "access",
    steps: [
      { t: "open", title: k("Register Sepia"), copy: true, button: k("Open Okta"), done: k("Registered in Okta"), href: () => "https://login.okta.com/" },
      { t: "paste", title: k("Paste from Okta"), fields: [{ name: "domain", label: k("Okta domain"), hint: "acme.okta.com" }, { name: "client_id", label: k("Client ID") }, { name: "client_secret", label: k("Client secret"), secret: true, keep: "secret" }] },
    ],
    choices: ["who"],
    ask: [[k("Which kind of app?"), k("In Okta, create an OIDC web app. Paste Sepia's sign-in address as its redirect.")]],
  },
  google: {
    id: "google", name: "Google Workspace", short: "Google", logo: "google", where: "access",
    steps: [
      { t: "open", title: k("Register Sepia"), copy: true, button: k("Open Google Cloud"), done: k("Registered in Google"), href: () => "https://console.cloud.google.com/apis/credentials" },
      { t: "paste", title: k("Paste from Google"), fields: [{ name: "client_id", label: k("Client ID") }, { name: "client_secret", label: k("Client secret"), secret: true, keep: "secret" }] },
    ],
    choices: ["who"],
    ask: [[k("Where do I register it?"), k("Google Cloud console: APIs & Services, then Credentials, then an OAuth client for a web app.")]],
  },
  oidc: {
    id: "oidc", name: k("Other sign-in"), short: k("sign-in"), glyph: "key", where: "access",
    steps: [{ t: "paste", title: k("Your provider"), copy: true, fields: [{ name: "issuer", label: k("Issuer address"), hint: "https://…" }, { name: "client_id", label: k("Client ID") }, { name: "client_secret", label: k("Client secret"), secret: true, keep: "secret" }] }],
    choices: ["who"],
    ask: [[k("Which providers work?"), k("Any that speaks OpenID Connect, which most do.")]],
  },
  siem: {
    id: "siem", name: k("SIEM"), short: k("SIEM"), glyph: "audit", where: "access",
    steps: [{ t: "paste", title: k("Your SIEM"), fields: [
      { name: "url", label: k("Address"), hint: "https://siem.acme.example/collect" },
      { name: "auth", label: k("Batches prove they're from Sepia with"), value: "bearer", options: [["bearer", k("A bearer token")], ["hmac", k("An HMAC signature")]] },
      { name: "token", label: k("Token or key"), secret: true, keep: "token" },
    ] }],
    choices: [],
    ask: [
      [k("What does Sepia send?"), k("Every entry on the audit log, in batches as JSON, from the first one on, each with its hash so the SIEM can check the chain too. Never a token or a password.")],
      [k("Bearer or HMAC?"), k("A bearer token goes with every batch. With HMAC, each batch is signed with the key in X-Sepia-Signature, and the key itself never leaves Sepia.")],
      [k("Can the SIEM be inside the firm?"), k("Only where SEPIA_ALLOW_LOCAL_SERVICES=1 is set. A cloud's metadata service, never.")],
    ],
  },
};

/** This machine, among the providers: the models Sepia runs itself. */
export const HERE: Spec = {
  id: "other", name: k("This machine"), short: k("This machine"), glyph: "machine", where: "ai", steps: [], choices: [],
  ask: [
    [k("Is anything sent outside?"), k("No. These models run inside Sepia, and never leave the machine.")],
    [k("How do I get another one?"), k("Run its command in Sepia's folder. With Docker, copy it in after: docker compose cp data/models sepia:/sepia/data/")],
    [k("Can I use my own?"), k("Yes. Put its folder with the others, and it shows here. The operations guide says how.")],
  ],
};

export const CHAT_TILES: ChatId[] = ["slack", "teams", "discord", "email"];

export const PROVIDER_TILES: ProviderId[] = ["anthropic", "openai", "gemini", "mistral", "azure", "fireworks", "together", "groq", "cerebras", "openrouter", "huggingface", "nebius", "deepinfra", "ollama", "other"];

export const SIGN_IN_TILES: SignInId[] = ["entra", "okta", "google", "oidc"];

/** The jobs a model can do, `documents` going to the one for drafting until it has its own. */
export const JOBS: [string, string][] = [["copilot", k("Answers")], ["modelling", k("Drafting changes")], ["documents", k("Reading PDFs")], ["agents", k("Agents")], ["embeddings", k("Search")], ["reranking", k("Reranking")], ["scans", k("Scans")]];

/** The jobs a model on this machine can do. Scans are read by nothing else. */
export const LOCAL_JOBS = ["embeddings", "reranking", "scans"] as const;

export const isSetup = (id?: string | null): id is SetupId => Boolean(id && id in SPECS);

const GLYPHS = { mail: IconMail, inbox: IconInbox, api: IconPlugConnected, key: IconKey, audit: IconShieldCheck, machine: IconServer };

/** A setup's name, and its short name, in the reader's language: only the app's own names change. */
export const nameOf = (spec: Spec) => t(spec.name);

/** A model's name without the folder some providers list it in. */
export const shortModel = (model: string) => model.replace(/^(accounts\/fireworks\/)?models\//, "");
export const shortOf = (spec: Spec) => t(spec.short);

export function Mark({ spec, logo }: { spec?: Spec; logo?: string }) {
  const src = logo ?? spec?.logo;
  if (src) return <Logo name={src} />;
  // One without a logo here is its first letter.
  if (spec && !spec.glyph) return <span className="glyph letter" aria-hidden="true">{nameOf(spec).slice(0, 1)}</span>;
  const Glyph = GLYPHS[spec?.glyph ?? "key"];
  return <span className="glyph"><Glyph size={16} aria-hidden="true" /></span>;
}

/** Sepia's sign-in address, which a provider sends the browser back to. */
export const callbackOf = (origin: string) => `${origin}/api/sign-in/oidc/callback`;

/** Where a kind of setup is, and one's sheet over it: models are in Build's Agents, and the rest in Settings. */
export const pathFor = (where: Where, setup?: string) => {
  const sheet = setup ? `setup=${encodeURIComponent(setup)}` : "";
  return where === "ai" ? `/build/agents?view=models${sheet && `&${sheet}`}` : `/settings?tab=${where}${sheet && `&${sheet}`}`;
};
