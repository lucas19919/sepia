//! The proof: an AI sets a business up end to end over MCP alone, through `/api/mcp` with a token Rosa
//! made in Me, acting as her. It lists packs and connectors, installs apps as changes, asks for sealing links, checks
//! sources, adds a shared mailbox and backup destinations, writes a pack of its own, and works in it. Rosa, signed in
//! on Sepia's screens, only types each login on its sealing link and approves. Her approves are:
//! - publishing a change, after approving its parts;
//! - pinning a private host;
//! - turning on storage on this server, and turning on the mail server and choosing how its mail goes out;
//! - making the recovery key, starting backups and backing up now, which Backups keeps a person's own too.
//!
//! Each scenario runs on crm, with CRM's joins as the other suites give them, and on maritime:
//! 1. Email on Gmail, against tests/fakes/gmail.py: CRM then Email, the mailbox's login sealed through a link, the inbox
//!    read by the worker, and the threads read over MCP.
//! 2. Email on Stalwart, against managed_mail's fakes of its admin API and DNS and tests/fakes/jmap.py: the server's
//!    status and DNS checked and a shared mailbox added over MCP, the server turned on by Rosa, and the threads read.
//! 3. Drive and Backups on a Synology: Drive's file store over WebDAV (tests/fakes/webdav.py), and a backup destination
//!    over SFTP on its Tailscale address, pinned by Rosa. The backup programs are `backups::tools::Fake`, as in backups.rs.
//! 4. Drive and Backups on Garage, against backups.rs's fake of its admin API: Rosa turns storage on, and the AI adds it
//!    as a backup destination.
//! 5. A second business: the AI writes a construction pack, with sites, crews and materials, installs it, and makes and
//!    reads records through its actions.
//!
//! Throughout, every call the AI makes is on the audit log as Rosa, through `mcp`; no login, password, token, key or
//! master secret is in any answer the AI was given, any error, or any audit row; and an MCP call from someone without
//! Build, or with a revoked token, is refused. Needs the containers from `docker compose up` in `deploy/`.

use crate::apps::{CRM_CUSTOMERS, World, made};
use crate::connect::TEST_KEY;
use crate::email::{Stalwart as Jmap, mailbox_read, round};
use crate::mail::{http, python, repo, run_worker};
use sepia_engine::backups::{self, dest::Dest};
use sepia_engine::{Engine, ai_tokens, build, managed, manager};
use sepia_http::mcp;
use sepia_gateway::sealed;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};

/// What Rosa named the token she gave her AI.
const CLIENT: &str = "Claude Code on Rosa's PC";

/// The Gmail fake's access token, the WebDAV fake's password, and what one of the Synology's files says.
const GMAIL_TOKEN: &str = "gmail-test-token";
const DAV_PASSWORD: &str = "dav-password";
const OFFER: &str = "Harbour Row offer: two storeys, timber frame, OFFER-SAYS-31.";

/// The NAS's address on Tailscale, a private one.
const NAS_HOST: &str = "100.101.7.12";

// ---------- The samples ----------

struct Sample {
    model: &'static str,
    data: &'static str,
    crm_joins: Value,
}

fn crm() -> Sample {
    Sample { model: "samples/crm", data: CRM_CUSTOMERS, crm_joins: json!({ "Client": { "take_over": "Customer" }, "Opportunity": { "as": "Deal" } }) }
}

fn maritime() -> Sample {
    Sample { model: "samples/maritime/model", data: "", crm_joins: json!({}) }
}

/// What every scenario's process needs: logins sealed with the test key, fakes on this machine, and the worker finding
/// its connectors from the repository.
fn setup() {
    // SAFETY: every suite that sets these sets them to the same values.
    unsafe {
        std::env::set_var(sealed::KEY_ENV, TEST_KEY);
        std::env::set_var("SEPIA_ALLOW_LOCAL_SERVICES", "1");
    }
    std::env::set_current_dir(repo()).unwrap();
}

fn engine<'c>(w: &World, live: &'c sepia_ontology::Compiled) -> Engine<'c> {
    let mut e = Engine::open(live, &w.store).unwrap();
    e.worker = Some(w.worker());
    e
}

/// A fake of the test's own, from tests/fakes, on the port it says it took. Stopped when dropped.
struct Fake {
    child: Child,
    port: u64,
}

impl Fake {
    fn start(script: &str) -> Self {
        let python = python();
        let parts: Vec<&str> = python.split_whitespace().collect();
        let (program, prefix) = parts.split_first().unwrap();
        let mut child = Command::new(program).args(prefix).arg(repo().join(script)).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().expect("python runs");
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).unwrap();
        let port = serde_json::from_str::<Value>(&line).unwrap_or_else(|_| panic!("{script} didn't start: {line}"))["http"].as_u64().unwrap();
        Self { child, port }
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

// ---------- The AI, over Streamable HTTP MCP ----------

/// One MCP message, answered as `/api/mcp` answers it.
fn post(e: &mut Engine<'_>, token: &str, session: Option<&str>, method: &str, params: Value) -> (u16, Option<String>, Value) {
    let answer = mcp::http::post(e, token, session, false, &json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params }).to_string());
    (answer.status, answer.session, serde_json::from_str(&answer.body).unwrap_or(Value::Null))
}

/// An AI with a token, in its MCP session, keeping everything it was told and every tool it called.
struct Ai {
    token: String,
    session: String,
    said: String,
    called: Vec<String>,
}

impl Ai {
    fn connect(e: &mut Engine<'_>, token: &str) -> Self {
        let (status, session, started) = post(e, token, None, "initialize", json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "proof", "version": "1" } }));
        assert_eq!(status, 200, "{started}");
        Self { token: token.to_string(), session: session.expect("initialize starts a session"), said: started.to_string(), called: Vec::new() }
    }

    /// The names of the tools it's listed now.
    fn tools(&mut self, e: &mut Engine<'_>) -> Vec<String> {
        let (_, _, listed) = post(e, &self.token, Some(&self.session), "tools/list", json!({}));
        listed["result"]["tools"].as_array().unwrap_or_else(|| panic!("{listed}")).iter().filter_map(|t| t["name"].as_str().map(str::to_string)).collect()
    }

    /// Calls a tool, and gives back what the tool answered.
    fn call(&mut self, e: &mut Engine<'_>, tool: &str, args: Value) -> Value {
        let (status, _, reply) = post(e, &self.token, Some(&self.session), "tools/call", json!({ "name": tool, "arguments": args }));
        assert_eq!(status, 200, "{tool}: {reply}");
        self.said.push_str(&reply.to_string());
        self.said.push('\n');
        self.called.push(tool.to_string());
        serde_json::from_str(reply["result"]["content"][0]["text"].as_str().unwrap_or_else(|| panic!("{tool}: {reply}"))).unwrap_or(Value::Null)
    }

    /// Calls a tool that's to go through.
    fn ok(&mut self, e: &mut Engine<'_>, tool: &str, args: Value) -> Value {
        let answer = self.call(e, tool, args);
        assert!(answer.get("error").is_none(), "{tool}: {answer}");
        answer
    }

    /// Drafts installing a pack, which waits in Changes: the AI can't publish it.
    fn installs(&mut self, e: &mut Engine<'_>, app: &str, joins: Value) -> String {
        let drafted = self.ok(e, "install_pack", json!({ "app": app, "joins": joins }));
        let change = drafted["name"].as_str().unwrap_or_else(|| panic!("{drafted}")).to_string();
        assert!(drafted.get("published").is_none_or(Value::is_null), "nothing an AI does publishes: {drafted}");
        assert_eq!(self.call(e, "publish_change", json!({ "change": change }))["error"], "signed_in_person_only");
        let waiting = self.ok(e, "list_changes", json!({}));
        let listed = waiting["waiting"].as_array().unwrap().iter().find(|c| c["name"] == change.as_str()).unwrap_or_else(|| panic!("{waiting}")).clone();
        assert_eq!((listed["drafted_with"].as_str(), listed["installs_pack"].as_str()), (Some(CLIENT), Some(app)), "{listed}");
        change
    }
}

/// Rosa makes a token for her AI in Settings' Me, and gives it to Claude Code, which starts a session with it.
fn rosas_ai(w: &World, e: &mut Engine<'_>) -> Ai {
    let rosa = w.person(e, "rosa");
    let (status, made) = ai_tokens::make(e, &rosa, &json!({ "name": CLIENT }));
    assert_eq!(status, 200, "{made}");
    Ai::connect(e, made["token"].as_str().unwrap())
}

// ---------- What Rosa does, signed in on Sepia's screens ----------

/// An approve: Rosa reads the change in Changes, sees her AI drafted it, approves its parts and publishes it.
fn rosa_publishes(w: &World, e: &mut Engine<'_>, change: &str) {
    let rosa = w.person(e, "rosa");
    let read = e.call(&rosa, "change", &json!({ "name": change }));
    assert_eq!((read["started"]["with"].as_str(), read["started"]["by"].as_str()), (Some(CLIENT), Some("rosa")), "{read}");
    let approved = manager::onboarding_step(e, &rosa, &w.worker(), change, &json!({ "do": "approve" }));
    assert!(approved.get("error").is_none(), "{approved}");
    let published = e.call(&rosa, "publish_change", &json!({ "change": change }));
    assert!(published.get("error").is_none(), "{published}");
}

/// Rosa opens the sealing link her AI gave her and types the login there. The AI itself can't open it.
fn rosa_seals(w: &World, e: &mut Engine<'_>, link: &str, login: Value, seen: &mut String) {
    let token = link.rsplit('/').next().unwrap();
    assert!(link.contains(build::SEAL_PATH) && token.starts_with("seal_"), "{link}");
    let rosa = w.person(e, "rosa");
    e.set_through(Some(mcp::THROUGH));
    assert_eq!(build::seal_view(e, &rosa, token).0, 404, "an AI opened a sealing link");
    e.set_through(None);
    let (status, shown) = build::seal_view(e, &rosa, token);
    assert_eq!(status, 200, "{shown}");
    assert_eq!((shown["asked_by"].as_str(), shown["asked_client"].as_str(), shown["asked_through"].as_str()), (Some("rosa"), Some(CLIENT), Some("mcp")), "{shown}");
    let (status, sealed_now) = build::seal(e, &rosa, token, &json!({ "login": login }));
    assert_eq!((status, sealed_now["sealed"].as_bool()), (200, Some(true)), "{sealed_now}");
    seen.push_str(&format!("{shown}\n{sealed_now}\n"));
}

// ---------- What holds throughout ----------

/// Someone without Build gets no Build tool over MCP, and is refused one; a revoked token is refused anything.
fn without_build_or_revoked_mcp_is_refused(w: &World, e: &mut Engine<'_>, seen: &mut String) {
    let clara = w.person(e, "clara");
    let (_, made) = ai_tokens::make(e, &clara, &json!({ "name": "Clara's laptop" }));
    let mut hers = Ai::connect(e, made["token"].as_str().unwrap());
    let listed = hers.tools(e);
    assert!(build::TOOLS.iter().all(|t| !listed.iter().any(|l| l == t)), "{listed:?}");
    for tool in ["build_status", "start_connect", "install_pack"] {
        assert_eq!(hers.call(e, tool, json!({ "system": "gmail", "app": "crm" }))["error"], "not_a_model_manager", "{tool}");
    }
    seen.push_str(&hers.said);

    let rosa = w.person(e, "rosa");
    let (_, old) = ai_tokens::make(e, &rosa, &json!({ "name": "Rosa's old laptop" }));
    let old_token = old["token"].as_str().unwrap().to_string();
    assert_eq!(ai_tokens::revoke(e, &rosa, old["id"].as_i64().unwrap()).0, 200);
    for tool in ["build_status", "list_packs", "query"] {
        let (status, _, reply) = post(e, &old_token, None, "tools/call", json!({ "name": tool, "arguments": { "type": "Customer" } }));
        let said: Value = serde_json::from_str(reply["result"]["content"][0]["text"].as_str().unwrap_or("{}")).unwrap();
        assert_eq!((status, said["error"].as_str(), reply["result"]["isError"].as_bool()), (200, Some("not_authorised"), Some(true)), "{tool}: {reply}");
        seen.push_str(&reply.to_string());
    }
}

/// Every call the AI made is on the audit log as Rosa, through MCP, and no secret is in anything it was told, anything
/// Rosa's screens said, or any audit row. `logged_only` are kept off the log but are the AI's to see, such as a
/// sealing link it asked for.
fn on_the_log_and_nothing_secret(w: &World, ai: &Ai, seen: &str, secrets: &[&str], logged_only: &[&str]) {
    for tool in ai.called.iter().collect::<BTreeSet<_>>() {
        let theirs = w.count(&format!("SELECT count(*) FROM sepia.audit WHERE tool = '{tool}' AND actor_id = 'rosa' AND through = 'mcp'"));
        assert!(theirs >= 1, "{tool} isn't on the audit log as Rosa through mcp");
    }
    let all = w.count("SELECT count(*) FROM sepia.audit WHERE actor_id = 'rosa' AND through = 'mcp'");
    assert!(all as usize >= ai.called.len(), "{all} lines for {} calls", ai.called.len());
    let audit: String = w.client().query_one("SELECT coalesce(string_agg(row_to_json(a)::text, ' '), '') FROM sepia.audit a", &[]).unwrap().get(0);
    let told = format!("{}\n{seen}", ai.said);
    for secret in secrets.iter().chain([&TEST_KEY, &ai.token.as_str()]) {
        assert!(secret.len() >= 12, "a secret to look for: {secret}");
        assert!(!told.contains(secret), "a secret was in an answer or an error: {secret}");
        assert!(!audit.contains(secret), "a secret was on the audit log: {secret}");
    }
    for kept_off in logged_only {
        assert!(!audit.contains(kept_off), "{kept_off} was on the audit log");
    }
}

fn link_token(answer: &Value) -> String {
    answer["link"].as_str().unwrap_or_else(|| panic!("{answer}")).rsplit('/').next().unwrap().to_string()
}

// ---------- 1. Email on Gmail ----------

fn email_on_gmail(s: Sample) {
    setup();
    let gmail = Fake::start("tests/fakes/gmail.py");
    let w = World::new(s.model, s.data);
    let live = w.live_model();
    let mut e = engine(&w, &live);
    let mut ai = rosas_ai(&w, &mut e);
    let mut seen = String::new();

    // It's shown Build's tools, but none that are only a person's.
    let tools = ai.tools(&mut e);
    for tool in ["build_status", "list_packs", "list_connectors", "install_pack", "start_connect", "probe_source", "list_changes"] {
        assert!(tools.iter().any(|t| t == tool), "{tool} in {tools:?}");
    }
    assert!(build::PEOPLE_ONLY.iter().all(|p| !tools.iter().any(|t| t == p)), "{tools:?}");

    // It looks at what there is: the packs, and the systems that meet a mailbox, each with the only host its login goes to.
    let packs = ai.ok(&mut e, "list_packs", json!({}));
    for app in ["crm", "email"] {
        assert!(packs["apps"].as_array().unwrap().iter().any(|a| a["app"] == app), "{app}: {packs}");
    }
    let systems = ai.ok(&mut e, "list_connectors", json!({ "capability": "mailbox" }));
    let gmail_system = systems["systems"].as_array().unwrap().iter().find(|s| s["system"] == "gmail").unwrap_or_else(|| panic!("{systems}")).clone();
    assert_eq!((gmail_system["hosts"].clone(), gmail_system["login_fields"].clone()), (json!(["gmail.googleapis.com"]), json!(["address", "token"])), "{gmail_system}");

    // CRM first, then Email, each a change Rosa publishes.
    let change = ai.installs(&mut e, "crm", s.crm_joins.clone());
    rosa_publishes(&w, &mut e, &change);
    let live = w.live_model();
    let mut e = engine(&w, &live);
    let change = ai.installs(&mut e, "email", json!({}));

    // The mailbox's login goes only through a sealing link, never a tool.
    assert_eq!(ai.call(&mut e, "start_connect", json!({ "system": "gmail", "token": "typed-into-a-tool-5521" }))["error"], "no_logins_here");
    let asked = ai.ok(&mut e, "start_connect", json!({ "system": "gmail" }));
    assert_eq!((asked["for"]["source"].as_str(), asked["hosts"].clone()), (Some("mailbox"), json!(["gmail.googleapis.com"])), "{asked}");
    let link = asked["link"].as_str().unwrap().to_string();
    let api = format!("http://127.0.0.1:{}", gmail.port);
    rosa_seals(&w, &mut e, &link, json!({ "address": "hello@agency.example", "token": GMAIL_TOKEN, "api_url": api }), &mut seen);
    let status = ai.ok(&mut e, "build_status", json!({}));
    assert!(status["links"].as_array().unwrap().iter().any(|l| l["system"] == "gmail" && l["state"] == "sealed"), "{status}");
    assert_eq!(ai.ok(&mut e, "probe_source", json!({ "source": "mailbox" }))["ok"], true);
    rosa_publishes(&w, &mut e, &change);
    let live = w.live_model();
    let mut e = engine(&w, &live);

    // Mail arrives, and the worker reads it with the sealed login.
    for (from, subject, text, thread) in [("ap@acme.example", "Remittance", "We paid. ACME-SAYS-17", "g1"), ("crew@kestrel.example", "Berth", "Which berth? CREW-SAYS-4", "g2")] {
        http(gmail.port, "POST", "/_receive", &json!({ "from": from, "subject": subject, "text": text, "thread": thread }).to_string());
    }
    let read = mailbox_read(&round(&w, &[(sealed::KEY_ENV, TEST_KEY), ("SEPIA_ALLOW_LOCAL_SERVICES", "1")]));
    assert_eq!(read["filed"].as_i64(), Some(2), "{read}");

    // The AI reads the threads over MCP: finding them gives it `thread`.
    let found = ai.ok(&mut e, "query", json!({ "type": "Email", "fields": ["subject", "correspondent"] }));
    assert_eq!(found["total"], 2, "{found}");
    let tools = ai.tools(&mut e);
    assert!(tools.iter().any(|t| t == "thread"), "{tools:?}");
    let acme = found["records"].as_array().unwrap().iter().find(|r| r.to_string().contains("ap@acme.example")).unwrap_or_else(|| panic!("{found}"))["object"].as_str().unwrap().to_string();
    let thread = ai.ok(&mut e, "thread", json!({ "object": acme }));
    assert!(thread["messages"][0]["text"]["untrusted_text"].as_str().is_some_and(|t| t.contains("ACME-SAYS-17")), "{thread}");

    without_build_or_revoked_mcp_is_refused(&w, &mut e, &mut seen);
    on_the_log_and_nothing_secret(&w, &ai, &seen, &[GMAIL_TOKEN, "typed-into-a-tool-5521"], &[&link_token(&asked)]);
}

#[test]
fn on_crm_an_ai_sets_up_email_on_gmail_over_mcp_alone() {
    email_on_gmail(crm());
}

#[test]
fn on_maritime_an_ai_sets_up_email_on_gmail_over_mcp_alone() {
    email_on_gmail(maritime());
}

// ---------- 2. Email on Stalwart ----------

fn email_on_stalwart(s: Sample, domain: &str, ip: &str) {
    setup();
    crate::managed_mail::fakes();
    let w = World::new(s.model, s.data);
    let live = w.live_model();
    let mut e = engine(&w, &live);
    let rosa = w.person(&mut e, "rosa");
    let mut ai = rosas_ai(&w, &mut e);
    let mut seen = String::new();
    let (host, info) = (format!("mail.{domain}"), format!("info@{domain}"));

    // The AI checks where the server stands. Turning it on is Rosa's.
    let status = ai.ok(&mut e, "mail_server_status", json!({}));
    assert_eq!(status["on"], false, "{status}");
    assert_eq!(ai.call(&mut e, "turn_on_mail_server", json!({ "domain": domain }))["error"], "signed_in_person_only");
    assert_eq!(ai.call(&mut e, "check_mail_dns", json!({}))["error"], "mail_server_off");
    // An approve: Rosa turns the mail server on.
    let on = e.call(&rosa, "turn_on_mail_server", &json!({ "domain": domain, "ip": ip }));
    assert_eq!(on["ok"], true, "{on}");
    seen.push_str(&on.to_string());
    assert!(crate::managed_mail::principal(domain).is_some(), "the domain is on the server");

    // The AI checks DNS, and adds a shared mailbox everyone at internal reads.
    crate::managed_mail::set_dns(&host, 1, &[ip]);
    crate::managed_mail::set_dns(domain, 15, &[&format!("10 {host}")]);
    let dns = ai.ok(&mut e, "check_mail_dns", json!({}));
    let records = dns["records"].as_array().unwrap_or_else(|| panic!("{dns}"));
    for kind in ["A", "MX"] {
        assert!(records.iter().any(|r| r["type"] == kind && r["state"] == "found"), "{kind}: {dns}");
    }
    assert!(records.iter().any(|r| r["state"] != "found" && r["fix"].as_str().is_some_and(|f| f.contains(&format!("sepia2026._domainkey.{domain}")))), "the DKIM record is named to add: {dns}");
    let added = ai.ok(&mut e, "set_shared_mailbox", json!({ "address": info, "level": "internal" }));
    assert_eq!(added["ok"], true, "{added}");
    assert!(crate::managed_mail::principal(&info).is_some(), "the shared mailbox is on the server");
    let tested = ai.ok(&mut e, "test_mail_server", json!({}));
    assert!(tested["steps"].as_array().is_some_and(|s| !s.is_empty()), "{tested}");
    // An approve: how mail goes out is Rosa's to choose. Directly, here.
    assert_eq!(ai.call(&mut e, "set_mail_sending", json!({ "relay": null }))["error"], "signed_in_person_only");
    let sending = e.call(&rosa, "set_mail_sending", &json!({ "relay": null }));
    assert!(sending.get("error").is_none(), "{sending}");
    let status = ai.ok(&mut e, "mail_server_status", json!({}));
    assert_eq!((status["on"].as_bool(), status["sending"].as_str()), (Some(true), Some("direct")), "{status}");
    assert!(status["mailboxes"].to_string().contains(&info), "{status}");

    // CRM, then Email. Turning the server on sealed Email's login, so no link is needed.
    let change = ai.installs(&mut e, "crm", s.crm_joins.clone());
    rosa_publishes(&w, &mut e, &change);
    let live = w.live_model();
    let mut e = engine(&w, &live);
    let change = ai.installs(&mut e, "email", json!({}));
    rosa_publishes(&w, &mut e, &change);
    let live = w.live_model();
    let mut e = engine(&w, &live);
    let built = ai.ok(&mut e, "build_status", json!({}));
    assert!(built["sources"].as_array().unwrap().iter().any(|s| s["source"] == "mailbox" && !s["login"].is_null()), "{built}");

    // Mail to info@ is read as the master user. The server here is the JMAP fake, so its login is given where the worker
    // runs, as managed_mail does.
    let jmap = Jmap::start();
    jmap.receive(json!({ "account": info, "from": "visitor@outside.example", "subject": "Opening hours", "text": "When do you open? INFO-SAYS-1", "message_id": "<i1@outside.example>" }));
    let login = format!("jmap://sepia-master:master-test-secret@127.0.0.1:{}?master=1&from=info%40{domain}", jmap.port);
    let read = mailbox_read(&round(&w, &[("SEPIA_SOURCE_MAILBOX_DSN", login.as_str()), ("SEPIA_ALLOW_LOCAL_SERVICES", "1"), (sealed::KEY_ENV, TEST_KEY)]));
    assert_eq!(read["filed"].as_i64(), Some(1), "{read}");

    // The AI reads the shared mailbox's threads over MCP.
    let found = ai.ok(&mut e, "query", json!({ "type": "Email", "fields": ["subject", "correspondent"] }));
    assert_eq!(found["total"], 1, "{found}");
    let object = found["records"][0]["object"].as_str().unwrap().to_string();
    let theirs = ai.ok(&mut e, "mailboxes", json!({ "address": info }));
    assert_eq!(theirs["threads"][0]["object"], object.as_str(), "{theirs}");
    let thread = ai.ok(&mut e, "thread", json!({ "object": object }));
    assert!(thread.to_string().contains("INFO-SAYS-1"), "{thread}");

    without_build_or_revoked_mcp_is_refused(&w, &mut e, &mut seen);
    let (_, admin) = managed::admin(&mut e, "stalwart").unwrap();
    let (admin_token, master) = (admin.secret("admin_token").unwrap().expose().to_string(), admin.secret("master_secret").unwrap().expose().to_string());
    on_the_log_and_nothing_secret(&w, &ai, &seen, &[&admin_token, &master], &[]);
}

#[test]
fn on_crm_an_ai_sets_up_email_on_stalwart_over_mcp_alone() {
    email_on_stalwart(crm(), "proof-crm.example", "203.0.113.30");
}

#[test]
fn on_maritime_an_ai_sets_up_email_on_stalwart_over_mcp_alone() {
    email_on_stalwart(maritime(), "proof-maritime.example", "203.0.113.40");
}

// ---------- 3. Drive and Backups on a Synology ----------

/// Backups, once there's somewhere to go: Rosa's approves are making the recovery key, starting the nightly backups and
/// backing up now. The AI then sees where the backup went.
fn rosa_backs_up(w: &World, e: &mut Engine<'_>, ai: &mut Ai, seen: &mut String) -> Value {
    let rosa = w.person(e, "rosa");
    assert_eq!(ai.call(e, "back_up_now", json!({}))["error"], "signed_in_person_only");
    assert_eq!(backups::set_key(e, &rosa, &json!({ "recipient": crate::backups::RECIPIENT }))["ok"], true);
    let started = e.call(&rosa, "set_backup_retention", &json!({ "start": true }));
    assert_eq!(started["started"], true, "{started}");
    let made = backups::run_now(e, &rosa, &json!({ "do": "backup", "wait": true }));
    assert_eq!(made["ok"], true, "{made}");
    seen.push_str(&format!("{started}\n{made}\n"));
    let status = ai.ok(e, "backup_status", json!({}));
    let last = &status["backups"][0];
    assert_eq!((last["state"].as_str(), last["sent_to"].as_i64(), last["sent_of"].as_i64()), (Some("done"), Some(1), Some(1)), "{status}");
    status
}

fn drive_and_backups_on_a_synology(s: Sample) {
    setup();
    crate::backups::setup();
    // The lake's login is the process's own in lake.rs, so its worlds take turns with this one.
    let _lake = crate::lake::ONE_LAKE.lock().unwrap_or_else(|p| p.into_inner());
    // SAFETY: lake.rs sets it only while it holds the same lock.
    unsafe {
        std::env::remove_var("SEPIA_SOURCE_LAKE_DSN");
    }
    let nas = Fake::start("tests/fakes/webdav.py");
    for (path, text) in [("shared/offer.txt", OFFER), ("shared/plans/levels.md", "# Levels\nGround floor, first floor.")] {
        http(nas.port, "POST", "/_put", &json!({ "path": path, "text": text }).to_string());
    }
    let w = World::new(s.model, s.data);
    let live = w.live_model();
    let mut e = engine(&w, &live);
    let mut ai = rosas_ai(&w, &mut e);
    let mut seen = String::new();

    // Drive needs a file store, and WebDAV is one: the AI installs Drive and asks for a link for the NAS's login.
    let stores = ai.ok(&mut e, "list_connectors", json!({ "capability": "blob_store" }));
    assert!(stores["systems"].as_array().unwrap().iter().any(|s| s["system"] == "webdav"), "{stores}");
    let change = ai.installs(&mut e, "drive", json!({}));
    let asked = ai.ok(&mut e, "start_connect", json!({ "system": "webdav" }));
    assert_eq!(asked["for"]["source"], "lake", "{asked}");
    let dav_link = asked["link"].as_str().unwrap().to_string();
    rosa_seals(&w, &mut e, &dav_link, json!({ "address": format!("http://127.0.0.1:{}/dav", nas.port), "user": "alice", "password": DAV_PASSWORD }), &mut seen);
    let probed = ai.ok(&mut e, "probe_source", json!({ "source": "lake" }));
    assert!(probed["ok"] == true && probed.get("names").is_none(), "{probed}");
    rosa_publishes(&w, &mut e, &change);
    let live = w.live_model();
    let mut e = engine(&w, &live);

    // The worker lists the share with the sealed login, and the AI finds and opens a file.
    let raw = std::env::temp_dir().join(format!("{}-raw", w.name));
    run_worker("sync", &w.live, &w.store, &["--raw", &raw.to_string_lossy(), "--only", "lake"], &[]);
    let _ = std::fs::remove_dir_all(&raw);
    let files = ai.ok(&mut e, "query", json!({ "type": "File", "fields": ["name", "top"] }));
    assert_eq!(files["total"], 2, "{files}");
    let opened = ai.ok(&mut e, "open_file", json!({ "object": "File/lake:shared/offer.txt" }));
    assert!(opened.to_string().contains("OFFER-SAYS-31"), "{opened}");

    // Backups: the AI installs the app and asks for a link for the NAS over SFTP, on its Tailscale address.
    let change = ai.installs(&mut e, "backups", json!({}));
    rosa_publishes(&w, &mut e, &change);
    let live = w.live_model();
    let mut e = engine(&w, &live);
    assert!(ai.ok(&mut e, "backup_status", json!({})).get("destinations").is_some());
    let asked_nas = ai.ok(&mut e, "add_backup_destination", json!({ "kind": "sftp" }));
    let source = asked_nas["for"]["source"].as_str().unwrap_or_else(|| panic!("{asked_nas}")).to_string();
    let nas_link = asked_nas["link"].as_str().unwrap().to_string();
    let login = crate::backups::nas(NAS_HOST, &w.name);
    rosa_seals(&w, &mut e, &nas_link, login.clone(), &mut seen);
    // Pinning its private host is Rosa's: in production it's refused until she does.
    assert_eq!(ai.call(&mut e, "pin_private_host", json!({ "source": source, "host": NAS_HOST, "port": 22 }))["error"], "signed_in_person_only");
    let dest = Dest::compose("sftp", &login).ok().unwrap();
    assert!(backups::refused_in(&mut w.client(), &source, &dest, true).is_some(), "an unpinned private host was let through");
    let rosa = w.person(&mut e, "rosa");
    let pinned = e.call(&rosa, "pin_private_host", &json!({ "source": source, "host": NAS_HOST, "port": 22 }));
    assert_eq!(pinned["ok"], true, "{pinned}");
    assert!(backups::refused_in(&mut w.client(), &source, &dest, true).is_none());
    let status = rosa_backs_up(&w, &mut e, &mut ai, &mut seen);
    assert!(status["destinations"].to_string().contains(&source), "{status}");
    assert_eq!(crate::backups::FAKE.snapshots(&dest), 1);
    assert!(!String::from_utf8_lossy(&crate::backups::FAKE.everything()).contains(crate::backups::NAS_PASSWORD), "the NAS's password went to its files");

    without_build_or_revoked_mcp_is_refused(&w, &mut e, &mut seen);
    on_the_log_and_nothing_secret(&w, &ai, &seen, &[DAV_PASSWORD, crate::backups::NAS_PASSWORD], &[&link_token(&asked), &link_token(&asked_nas)]);
}

#[test]
fn on_crm_an_ai_sets_up_drive_and_backups_on_a_synology_over_mcp_alone() {
    drive_and_backups_on_a_synology(crm());
}

#[test]
fn on_maritime_an_ai_sets_up_drive_and_backups_on_a_synology_over_mcp_alone() {
    drive_and_backups_on_a_synology(maritime());
}

// ---------- 4. Drive and Backups on Garage ----------

fn drive_and_backups_on_garage(s: Sample) {
    setup();
    crate::backups::setup();
    // Garage's address and key folder, and the lake's login, are the process's own: take turns with backups and lake.
    let _garage = crate::backups::ONE_AT_A_TIME.lock().unwrap_or_else(|p| p.into_inner());
    let _lake = crate::lake::ONE_LAKE.lock().unwrap_or_else(|p| p.into_inner());
    let url = crate::backups::fake_garage();
    let w = World::new(s.model, s.data);
    let dir = std::env::temp_dir().join(format!("{}-managed", w.name));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("garage")).unwrap();
    // SAFETY: the suites that set these hold the same locks.
    unsafe {
        std::env::set_var("SEPIA_MANAGED_GARAGE_URL", &url);
        std::env::set_var(managed::DIR_ENV, &dir);
        std::env::remove_var("SEPIA_SOURCE_LAKE_DSN");
    }
    let live = w.live_model();
    let mut e = engine(&w, &live);
    let (_, admin) = managed::admin(&mut e, "garage").unwrap();
    let admin_token = admin.secret("admin_token").unwrap().expose().to_string();
    crate::backups::GARAGES.lock().unwrap().insert(admin_token.clone(), crate::backups::Garage::default());
    // What was asked of Garage that changes it: an AI may only have its health read.
    let changes = || crate::backups::GARAGES.lock().unwrap().get(&admin_token).unwrap().calls.iter().filter(|c| !c.starts_with("GET ")).cloned().collect::<Vec<_>>();
    let mut ai = rosas_ai(&w, &mut e);
    let mut seen = String::new();

    // Storage on this server is off. The AI can't turn it on, nor add it as a destination before a person has.
    let services = ai.ok(&mut e, "managed_services", json!({}));
    assert!(services.to_string().contains("garage"), "{services}");
    assert_eq!(ai.call(&mut e, "turn_on_storage", json!({ "gigabytes": 200 }))["error"], "signed_in_person_only");
    assert_eq!(ai.call(&mut e, "add_backup_destination", json!({ "kind": "here" }))["error"], "storage_off");
    assert_eq!(changes(), Vec::<String>::new(), "an AI changed Garage");
    // An approve: Rosa turns storage on, which seals Drive's file store's login and pins Garage's host for it.
    let rosa = w.person(&mut e, "rosa");
    let on = e.call(&rosa, "turn_on_storage", &json!({ "gigabytes": 200 }));
    assert_eq!(on["ok"], true, "{on}");
    seen.push_str(&on.to_string());

    // The AI installs Drive, which reads that store, and sees the login given and the host pinned, never the key.
    let change = ai.installs(&mut e, "drive", json!({}));
    rosa_publishes(&w, &mut e, &change);
    let live = w.live_model();
    let mut e = engine(&w, &live);
    let built = ai.ok(&mut e, "build_status", json!({}));
    let lake = built["sources"].as_array().unwrap().iter().find(|s| s["source"] == "lake").unwrap_or_else(|| panic!("{built}")).clone();
    assert!(!lake["login"].is_null() && lake["pinned"] == "garage:3900", "{lake}");
    let services = ai.ok(&mut e, "managed_services", json!({}));
    assert!(services.to_string().contains("running"), "{services}");

    // The AI adds the storage as Backups' destination: a bucket of its own, with no login and no link.
    let added = ai.ok(&mut e, "add_backup_destination", json!({ "kind": "here" }));
    assert_eq!((added["ok"].as_bool(), added["source"].as_str()), (Some(true), Some("backup_here")), "{added}");
    assert!(changes().iter().filter(|c| c.starts_with("POST /v1/bucket?") || *c == "POST /v1/bucket").count() >= 2, "the bucket was made: {:?}", changes());
    let status = rosa_backs_up(&w, &mut e, &mut ai, &mut seen);
    assert!(status["destinations"].to_string().contains("backup_here"), "{status}");

    without_build_or_revoked_mcp_is_refused(&w, &mut e, &mut seen);
    on_the_log_and_nothing_secret(&w, &ai, &seen, &[&admin_token, "garage-secret-1-do-not-show", "garage-secret-2-do-not-show"], &[]);
}

#[test]
fn on_crm_an_ai_sets_up_drive_and_backups_on_garage_over_mcp_alone() {
    drive_and_backups_on_garage(crm());
}

#[test]
fn on_maritime_an_ai_sets_up_drive_and_backups_on_garage_over_mcp_alone() {
    drive_and_backups_on_garage(maritime());
}

// ---------- 5. A second business: construction ----------

const CONSTRUCTION_ONTOLOGY: &str = r#"
language: "0.2"
object_types:
  Site:
    meaning: "A place the firm builds on, from the first visit until it's handed over."
    title: name
    properties:
      name: { type: string, required: true, meaning: "What the site is called." }
      address: { type: string, meaning: "Where the site is." }
      starts_on: { type: date, meaning: "When work starts." }
      stage:
        type: enum
        values:
          planned: "Work hasn't started."
          building: "Work is under way."
          handed_over: "The client has it."
        meaning: "How far the work has got."
    actions:
      new:
        meaning: "Start keeping track of a site."
        use_when: "The firm has agreed to build somewhere."
        context: []
        target: none
        params:
          name: { type: string, meaning: "What the site is called." }
          address: { type: string, required: false, meaning: "Where the site is." }
          starts_on: { type: date, required: false, meaning: "When work starts." }
        effects:
          - create: Site
            set: { name: params.name, address: params.address, starts_on: params.starts_on, stage: "'planned'" }
        undo: irreversible
      set_stage:
        meaning: "Say how far the work on the site has got."
        use_when: "Work started, or the site was handed over."
        context: [name, stage]
        params:
          stage: { type: enum, values: [planned, building, handed_over], meaning: "How far the work has got." }
        effects:
          - set: { stage: params.stage }
        undo: irreversible
    security:
      read: { level: internal }
      actions:
        new: { run: { level: internal }, eyes: 0 }
        set_stage: { run: { level: internal }, eyes: 0 }
  Crew:
    meaning: "People who work on a site together."
    title: name
    properties:
      name: { type: string, required: true, meaning: "What the crew is called." }
      foreman: { type: string, meaning: "Who leads the crew." }
      people: { type: integer, meaning: "How many people are in it." }
    links:
      site:
        to: Site
        cardinality: one
        inverse: crews
        meaning: "The site the crew works on."
    actions:
      new:
        meaning: "Put a crew on a site."
        use_when: "A site needs people to work on it."
        context: []
        target: none
        params:
          name: { type: string, meaning: "What the crew is called." }
          site: { type: Site, meaning: "The site the crew works on." }
          foreman: { type: string, required: false, meaning: "Who leads the crew." }
          people: { type: integer, required: false, meaning: "How many people are in it." }
        effects:
          - create: Crew
            set: { name: params.name, foreman: params.foreman, people: params.people }
            link: { site: params.site }
        undo: irreversible
    security:
      read: { level: internal }
      actions:
        new: { run: { level: internal }, eyes: 0 }
  Material:
    meaning: "Something ordered for a site, such as concrete or timber."
    title: name
    properties:
      name: { type: string, required: true, meaning: "What it is." }
      quantity: { type: integer, meaning: "How much was ordered, in its unit." }
      unit: { type: string, meaning: "What it's counted in, such as tonnes." }
      delivered_on: { type: date, meaning: "When it reached the site." }
    links:
      site:
        to: Site
        cardinality: one
        inverse: materials
        meaning: "The site it's for."
    actions:
      new:
        meaning: "Order something for a site."
        use_when: "A site needs something brought to it."
        context: []
        target: none
        params:
          name: { type: string, meaning: "What it is." }
          site: { type: Site, meaning: "The site it's for." }
          quantity: { type: integer, required: false, meaning: "How much, in its unit." }
          unit: { type: string, required: false, meaning: "What it's counted in." }
        effects:
          - create: Material
            set: { name: params.name, quantity: params.quantity, unit: params.unit }
            link: { site: params.site }
        undo: irreversible
      mark_delivered:
        meaning: "Say it reached the site."
        use_when: "It was delivered."
        context: [name, delivered_on]
        params:
          delivered_on: { type: date, meaning: "When it was delivered." }
        effects:
          - set: { delivered_on: params.delivered_on }
        undo: irreversible
    security:
      read: { level: internal }
      actions:
        new: { run: { level: internal }, eyes: 0 }
        mark_delivered: { run: { level: internal }, eyes: 0 }
"#;

const CONSTRUCTION_APP: &str = r#"
name: Construction
icon: briefcase
summary: "Sites, the crews working on them and the materials they need."
entries:
  - { name: sites, label: Sites, view: table, type: Site, columns: [name, address, stage, starts_on], filters: [stage], actions: [new, set_stage] }
  - { name: crews, label: Crews, view: table, type: Crew, columns: [name, foreman, people, site], actions: [new] }
  - { name: materials, label: Materials, view: table, type: Material, columns: [name, quantity, unit, site, delivered_on], actions: [new, mark_delivered] }
"#;

fn a_second_business(s: Sample) {
    setup();
    let w = World::new(s.model, s.data);
    let live = w.live_model();
    let mut e = engine(&w, &live);
    let mut ai = rosas_ai(&w, &mut e);
    let mut seen = String::new();

    // The AI writes the pack, saves it, and installs it as a change.
    let files = json!({ "ontology.yaml": CONSTRUCTION_ONTOLOGY, "app.yaml": CONSTRUCTION_APP });
    let wrong = ai.call(&mut e, "save_pack", json!({ "id": "construction", "files": { "ontology.yaml": CONSTRUCTION_ONTOLOGY, "app.yaml": CONSTRUCTION_APP.replace("people, site]", "headcount, site]") } }));
    assert!(wrong.get("error").is_some() && wrong.to_string().contains("headcount"), "what doesn't fit is said: {wrong}");
    let saved = ai.ok(&mut e, "save_pack", json!({ "id": "construction", "files": files }));
    assert_eq!(saved["saved"], "construction", "{saved}");
    assert_eq!(w.count("SELECT count(*) FROM sepia.packs WHERE id = 'construction' AND origin = 'ai'"), 1, "a pack an AI saves says so");
    let packs = ai.ok(&mut e, "list_packs", json!({}));
    assert!(packs["apps"].as_array().unwrap().iter().any(|a| a["app"] == "construction"), "{packs}");
    let change = ai.installs(&mut e, "construction", json!({}));
    rosa_publishes(&w, &mut e, &change);
    let live = w.live_model();
    for ty in ["Site", "Crew", "Material"] {
        assert!(live.ontology.object_types.contains_key(ty), "{ty}");
    }
    let mut e = engine(&w, &live);

    // It makes a site, a crew and an order through their actions, moves the site on, and reads them back.
    let act = |ai: &mut Ai, e: &mut Engine<'_>, target: Value, action: &str, params: Value, key: &str| {
        let mut args = json!({ "action": action, "params": params, "reason": "Setting up the firm's first site.", "key": key });
        for (k, v) in target.as_object().unwrap() {
            args[k] = v.clone();
        }
        let ran = ai.ok(e, "run_action", args);
        assert_eq!(ran["state"], "done", "{action}: {ran}");
        ran
    };
    let site = made(&act(&mut ai, &mut e, json!({ "type": "Site" }), "new", json!({ "name": "Harbour Row 4", "address": "Harbour Row 4, Kiel" }), "site-1"));
    let crew = made(&act(&mut ai, &mut e, json!({ "type": "Crew" }), "new", json!({ "name": "Concrete crew", "site": site, "foreman": "Ines", "people": 5 }), "crew-1"));
    let material = made(&act(&mut ai, &mut e, json!({ "type": "Material" }), "new", json!({ "name": "Ready-mix concrete", "site": site, "quantity": 12, "unit": "tonnes" }), "material-1"));
    act(&mut ai, &mut e, json!({ "object": site }), "set_stage", json!({ "stage": "building" }), "site-1-building");
    let crews = ai.ok(&mut e, "query", json!({ "type": "Crew", "fields": ["name", "foreman", "people", "site.name"] }));
    assert_eq!(crews["total"], 1, "{crews}");
    assert!(crews.to_string().contains("Harbour Row 4") && crews.to_string().contains("Ines"), "{crews}");
    let on_site = ai.ok(&mut e, "linked", json!({ "object": site, "link": "crews" }));
    assert!(on_site.to_string().contains(&crew), "{on_site}");
    let ordered = ai.ok(&mut e, "linked", json!({ "object": site, "link": "materials" }));
    assert!(ordered.to_string().contains(&material), "{ordered}");
    let sites = ai.ok(&mut e, "query", json!({ "type": "Site", "fields": ["name", "stage"] }));
    assert!(sites.to_string().contains("building"), "{sites}");
    // Its tabs are on the rail, a table for each type.
    let rosa = w.person(&mut e, "rosa");
    let apps = e.call(&rosa, "apps", &json!({}));
    let app = apps["apps"].as_array().unwrap().iter().find(|a| a["app"] == "construction").unwrap_or_else(|| panic!("{apps}")).clone();
    assert_eq!(app["entries"].as_array().unwrap().iter().map(|e| e["view"].as_str().unwrap()).collect::<Vec<_>>(), ["table", "table", "table"], "{app}");

    without_build_or_revoked_mcp_is_refused(&w, &mut e, &mut seen);
    on_the_log_and_nothing_secret(&w, &ai, &seen, &[], &[]);
}

#[test]
fn on_crm_an_ai_sets_up_a_construction_business_over_mcp_alone() {
    a_second_business(crm());
}

#[test]
fn on_maritime_an_ai_sets_up_a_construction_business_over_mcp_alone() {
    a_second_business(maritime());
}
