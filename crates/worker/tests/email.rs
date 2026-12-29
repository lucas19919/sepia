//! Email: the app in `samples/apps/email`, installed after CRM, keeps the firm's own mailbox as
//! threads. The outbox worker reads the mailbox over IMAP and files each message into its thread by the ids it answers,
//! links the thread to CRM's contact, client or lead by the sender's address, and puts a thread whose sender only shares
//! a domain with a client in Decisions as a possible match. A reply is drafted, approved by a person, and sent over
//! SMTP through the outbox, in the thread. This runs the real engine, worker and mail connector against the fake mail
//! server in `tests/fakes/mail.py`, so no mail leaves or reaches this machine.
//!
//! On unseen CRM's Client links to the firm's Customer, and on crm it takes Customer over, so the thread's `client`
//! link is `customer` there: nothing here knows either business beyond those names.
//!
//! The guard: a thread linked to a record above someone's clearance is never listed, counted or read by them, and its
//! text reaches only a model cleared for it, marked as an outsider's words. An unapproved reply never reaches the
//! outbox, and the mailbox's login never shows in an error. Needs the containers from `docker compose up` in `deploy/`.

use crate::apps::{CRM_CUSTOMERS, World, done, made, run};
use crate::fake_model::FakeModel;
use crate::mail::{http, python, repo, run_worker};
use sepia_engine::{Actor, Engine, actors, agents, setups, waits};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};

const PASSWORD: &str = "mail-test-password";

/// The fake mail server: SMTP to send through, IMAP to read, and its control port.
struct Mailbox {
    fake: Child,
    smtp: u64,
    imap: u64,
    control: u64,
}

impl Mailbox {
    fn start() -> Self {
        let python = python();
        let parts: Vec<&str> = python.split_whitespace().collect();
        let (program, prefix) = parts.split_first().unwrap();
        let mut fake = Command::new(program).args(prefix).arg(repo().join("tests/fakes/mail.py")).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().expect("python runs");
        let mut line = String::new();
        BufReader::new(fake.stdout.take().unwrap()).read_line(&mut line).unwrap();
        let ports: Value = serde_json::from_str(&line).unwrap_or_else(|_| panic!("the fake mail server didn't start: {line}"));
        Self { fake, smtp: ports["smtp"].as_u64().unwrap(), imap: ports["imap"].as_u64().unwrap(), control: ports["http"].as_u64().unwrap() }
    }

    /// The firm's mailbox's login, with `password`.
    fn login(&self, password: &str) -> String {
        format!("smtp://sepia:{password}@127.0.0.1:{}?security=none&from=hello%40agency.example&imap={}&imap_security=none", self.smtp, self.imap)
    }

    /// Puts a message in the inbox, as if someone outside had sent it.
    fn receive(&self, message: Value) {
        http(self.control, "POST", "/_receive", &message.to_string());
    }

    fn sent(&self) -> Vec<Value> {
        serde_json::from_str::<Value>(&http(self.control, "GET", "/_sent", "")).unwrap().as_array().unwrap().clone()
    }
}

impl Drop for Mailbox {
    fn drop(&mut self) {
        let _ = self.fake.kill();
        let _ = self.fake.wait();
    }
}

/// The fake JMAP server, shaped like Stalwart's, and its one port.
pub(crate) struct Stalwart {
    fake: Child,
    pub(crate) port: u64,
}

impl Stalwart {
    pub(crate) fn start() -> Self {
        let python = python();
        let parts: Vec<&str> = python.split_whitespace().collect();
        let (program, prefix) = parts.split_first().unwrap();
        let mut fake = Command::new(program).args(prefix).arg(repo().join("tests/fakes/jmap.py")).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().expect("python runs");
        let mut line = String::new();
        BufReader::new(fake.stdout.take().unwrap()).read_line(&mut line).unwrap();
        let port = serde_json::from_str::<Value>(&line).unwrap_or_else(|_| panic!("the fake JMAP server didn't start: {line}"))["http"].as_u64().unwrap();
        Self { fake, port }
    }

    fn login(&self, password: &str) -> String {
        format!("jmap://sepia:{password}@127.0.0.1:{}?from=hello%40agency.example", self.port)
    }

    pub(crate) fn receive(&self, message: Value) -> Value {
        serde_json::from_str(&http(self.port, "POST", "/_receive", &message.to_string())).unwrap()
    }

    pub(crate) fn get(&self, path: &str) -> Vec<Value> {
        serde_json::from_str::<Value>(&http(self.port, "GET", path, "")).unwrap().as_array().unwrap().clone()
    }

    /// Every JMAP method it was asked for.
    fn calls(&self) -> Vec<String> {
        self.get("/_requests").iter().flat_map(|r| r["calls"].as_array().cloned().unwrap_or_default()).filter_map(|c| c.as_str().map(str::to_string)).collect()
    }
}

impl Drop for Stalwart {
    fn drop(&mut self) {
        let _ = self.fake.kill();
        let _ = self.fake.wait();
    }
}

/// One round of the outbox worker on the live model, which also reads the mailbox, with `env` where Sepia runs.
pub(crate) fn round(w: &World, env: &[(&str, &str)]) -> Value {
    run_worker("outbox", &w.live, &w.store, &["--once"], env)["outbox"].clone()
}

/// What a round read from the firm's mailbox.
pub(crate) fn mailbox_read(round: &Value) -> Value {
    round["replies"].as_array().into_iter().flatten().find(|r| r["system"] == "mailbox").cloned().unwrap_or_else(|| panic!("the mailbox wasn't read: {round}"))
}

fn thread_of(w: &World, correspondent: &str) -> String {
    let id: String = w.client().query_one("SELECT _id FROM objects.\"Email\" WHERE correspondent = $1", &[&correspondent]).unwrap_or_else(|e| panic!("no thread with {correspondent}: {e}")).get(0);
    format!("Email/{id}")
}

fn one(w: &World, sql: &str) -> Option<String> {
    w.client().query_opt(sql, &[]).unwrap().and_then(|r| r.get(0))
}

fn add(w: &World, e: &mut Engine<'_>, id: &str, kind: &str, level: &str, compartments: &[&str]) -> Actor {
    let live = w.live_model();
    let compartments: Vec<String> = compartments.iter().map(|c| c.to_string()).collect();
    let token = actors::add(&mut w.client(), &live.ontology, id, kind, level, &compartments, None).unwrap();
    e.authenticate(&token).unwrap()
}

/// Ends a reply's two minutes to stop it in, and lets it go ahead, as the engine's minute loop would.
fn time_up(w: &World, e: &mut Engine<'_>, ran: &Value) {
    w.client().execute("UPDATE sepia.runs SET goes_at = now() - interval '1 second' WHERE id = $1", &[&ran["run"].as_i64().unwrap()]).unwrap();
    waits::go_ahead_due(e);
}

/// CRM, then Email, installed as changes.
pub(crate) fn with_email(w: &World, crm_joins: Value) {
    w.change(json!({ "install_app": "crm", "joins": crm_joins }));
    let (read, published) = w.change(json!({ "install_app": "email" }));
    let parts = read["parts"].to_string();
    for part in ["\"Email\"", "\"Email.send_reply\""] {
        assert!(parts.contains(part), "{part} isn't a part: {parts}");
    }
    assert!(read.to_string().contains("adds the system `mailbox`"), "the change says it brings a mail system: {read}");
    assert!(published["applied"]["owned_types"].to_string().contains("Email"), "{published}");
    assert!(w.live.join("connectors/mailbox.yaml").exists(), "the mailbox's profile is in the live model");
}

#[test]
fn on_unseen_mail_is_kept_as_threads_linked_to_crms_records_and_a_reply_goes_only_once_a_person_approves_it() {
    let w = World::new("samples/unseen/model", "");
    with_email(&w, json!({ "Client": { "link": "Customer" } }));
    let mailbox = Mailbox::start();
    let login = mailbox.login(PASSWORD);
    let env = [("SEPIA_SOURCE_MAILBOX_DSN", login.as_str())];
    let live = w.live_model();
    let mut e = Engine::open(&live, &w.store).unwrap();
    let (fiona, paul) = (w.person(&mut e, "fiona"), w.person(&mut e, "paul"));

    let client = made(&done(run(&mut e, &fiona, json!({ "type": "Client" }), "new", json!({ "name": "Praxis Vogt", "email": "praxis@vogt.example" }), "client-1")));
    let contact = made(&done(run(&mut e, &fiona, json!({ "type": "Contact" }), "new", json!({ "name": "Ann Vogt", "email": "ann@vogt.example", "client": client }), "contact-1")));

    // Ann writes, and again in the same thread; Bob writes from her firm's domain; a stranger writes from free mail.
    mailbox.receive(json!({ "from": "Ann Vogt <Ann@Vogt.example>", "subject": "Opening hours", "text": "When do you open? ANN-SAYS-1", "message_id": "<m1@vogt.example>" }));
    mailbox.receive(json!({ "from": "Ann Vogt <ann@vogt.example>", "subject": "Re: Opening hours", "text": "And on Saturdays? ANN-SAYS-2", "message_id": "<m2@vogt.example>", "in_reply_to": "<m1@vogt.example>", "references": ["<m1@vogt.example>"] }));
    mailbox.receive(json!({ "from": "bob@vogt.example", "subject": "Our invoice", "text": "Could you send it again?", "message_id": "<b1@vogt.example>" }));
    mailbox.receive(json!({ "from": "someone@gmail.com", "subject": "Hello", "text": "Are you hiring?", "message_id": "<g1@mail.gmail.com>" }));
    let read = mailbox_read(&round(&w, &env));
    assert_eq!((read["filed"].as_i64(), read["threads"].as_i64(), read["held"].as_i64()), (Some(4), Some(3), Some(0)), "{read}");
    assert_eq!(w.count("SELECT count(*) FROM sepia.mail_replies WHERE system = 'mailbox'"), 0, "a thread's mail isn't held as an unanswered reply");

    // Ann's thread is hers and her client's, found by her address, with both her messages.
    let ann = thread_of(&w, "ann@vogt.example");
    let opened = e.call(&fiona, "open", &json!({ "object": ann }));
    assert_eq!((opened["properties"]["subject"].as_str(), opened["properties"]["state"].as_str(), opened["properties"]["message_count"].as_i64()), (Some("Opening hours"), Some("waiting_on_us"), Some(2)), "{opened}");
    let linked = e.call(&fiona, "query", &json!({ "type": "Email", "filter": "contact != null && client != null", "fields": ["subject", "contact.name", "client.name"] }));
    assert_eq!(linked["total"], 1, "{linked}");
    assert!(linked.to_string().contains("Ann Vogt") && linked.to_string().contains("Praxis Vogt"), "{linked}");
    let linked_to = one(&w, &format!("SELECT 'Contact/' || to_id FROM sepia.links WHERE from_type = 'Email' AND link = 'contact' AND from_id = '{}'", &ann["Email/".len()..]));
    assert_eq!(linked_to, Some(contact));
    let theirs = e.call(&fiona, "query", &json!({ "type": "Client", "filter": "count(emails) > 0", "fields": ["name"] }));
    assert_eq!(theirs["total"], 1, "the client shows its threads: {theirs}");
    // Each one waits on us, as a task.
    assert_eq!(w.count("SELECT count(*) FROM sepia.flags WHERE object_type = 'Email' AND rule = 'waiting_on_us' AND closed_at IS NULL"), 3);

    // The thread reads oldest first, every message's words marked as an outsider's.
    let thread = e.call(&fiona, "thread", &json!({ "object": ann }));
    assert!(thread.get("error").is_none(), "{thread}");
    let messages = thread["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 2, "{thread}");
    assert!(messages[0]["text"]["untrusted_text"].as_str().unwrap().contains("ANN-SAYS-1"), "{thread}");
    assert!(messages[0]["subject"]["untrusted_text"].is_string(), "{thread}");
    assert_eq!(messages[0]["from"], "ann@vogt.example");
    // Paul, at public, reads no thread, nor learns one is there.
    let refused = e.call(&paul, "thread", &json!({ "object": ann }));
    assert_eq!(refused["error"], "not_found", "{refused}");
    assert!(!refused.to_string().contains("ANN-SAYS") && !refused.to_string().contains("Opening"), "{refused}");
    let listed = e.call(&paul, "query", &json!({ "type": "Email" }));
    assert!(listed.get("error").is_some() || listed["total"] == 0, "{listed}");
    assert!(w.count("SELECT count(*) FROM sepia.audit WHERE tool = 'thread'") >= 2, "every read is on the audit log");

    // Bob only shares the client's domain, so that's a possible match for a person to confirm, never a link.
    let bob = thread_of(&w, "bob@vogt.example");
    assert_eq!(e.call(&fiona, "query", &json!({ "type": "Email", "filter": "client != null" }))["total"], 1);
    let queue = e.call(&fiona, "decisions", &json!({ "kind": "match" }));
    let choice = queue["choices"].as_array().into_iter().flatten().find(|c| c.to_string().contains("domain of its address")).cloned().unwrap_or_else(|| panic!("{queue}"));
    let id = choice["opens"]["match"].as_i64().unwrap_or_else(|| panic!("{choice}"));
    let confirmed = e.call(&fiona, "decide_match", &json!({ "id": id, "decision": "confirm", "note": "Bob works at the practice." }));
    assert!(confirmed.get("error").is_none(), "{confirmed}");
    let bobs = e.call(&fiona, "query", &json!({ "type": "Email", "filter": "client != null && contact == null", "fields": ["correspondent"] }));
    assert!(bobs.to_string().contains("bob@vogt.example"), "{bobs}");
    // Free mail says nothing about who someone works for.
    let stranger = thread_of(&w, "someone@gmail.com");
    assert_eq!(w.count(&format!("SELECT count(*) FROM sepia.matches WHERE from_id = '{0}' OR to_id = '{0}'", &stranger["Email/".len()..])), 0);
    assert!(bob != stranger);

    // An agent drafts a reply. It waits for a person, and nothing reaches the outbox until one says yes.
    let replier = add(&w, &mut e, "replier", "agent", "internal", &[]);
    agents::set(&mut w.client(), "replier", "You answer the firm's mail.", &[], None).unwrap();
    let draft = |e: &mut Engine<'_>, text: &str, key: &str| run(e, &replier, json!({ "object": ann }), "send_reply", json!({ "text": text }), key);
    let first = draft(&mut e, "Hello Ann, we open at nine. DRAFT-REJECTED", "reply-1");
    assert_eq!(first["state"], "waiting", "{first}");
    assert_eq!(w.count("SELECT count(*) FROM sepia.outbox"), 0, "an unapproved reply reached the outbox");
    round(&w, &env);
    assert!(mailbox.sent().is_empty(), "an unapproved reply was sent");
    assert_eq!(e.call(&replier, "decide", &json!({ "id": first["run"], "decision": "approve" }))["error"], "people_only");
    let rejected = e.call(&fiona, "decide", &json!({ "id": first["run"], "decision": "decline", "note": "We open at eight." }));
    assert!(rejected.get("error").is_none(), "{rejected}");
    round(&w, &env);
    assert!(mailbox.sent().is_empty(), "a rejected reply was sent");
    assert_eq!(w.count("SELECT count(*) FROM sepia.outbox"), 0);

    let second = draft(&mut e, "Hello Ann, we open at eight, and on Saturdays at ten. Fiona", "reply-2");
    assert_eq!(second["state"], "waiting", "{second}");
    let approved = e.call(&fiona, "decide", &json!({ "id": second["run"], "decision": "approve" }));
    assert_eq!(approved["state"], "scheduled", "two minutes to stop it first: {approved}");
    time_up(&w, &mut e, &second);
    let sent_round = round(&w, &env);
    assert_eq!(sent_round["sent"][0]["state"], "done", "{sent_round}");
    let sent = mailbox.sent();
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0]["to"], json!(["ann@vogt.example"]));
    assert_eq!(sent[0]["from"], "hello@agency.example");
    assert_eq!(sent[0]["subject"], "Re: Opening hours");
    assert!(sent[0]["in_reply_to"].as_str().unwrap_or_default().contains("m2@vogt.example"), "it answers her latest: {:?}", sent[0]);
    assert!(sent[0]["references"].as_str().unwrap_or_default().contains("m2@vogt.example"), "{:?}", sent[0]);
    assert!(!sent[0]["text"].as_str().unwrap().contains("DRAFT-REJECTED"));
    // The thread has it, and waits on them now, so its task is done.
    let opened = e.call(&fiona, "open", &json!({ "object": ann }));
    assert_eq!((opened["properties"]["state"].as_str(), opened["properties"]["message_count"].as_i64()), (Some("waiting_on_them"), Some(3)), "{opened}");
    let thread = e.call(&fiona, "thread", &json!({ "object": ann }));
    let ours = thread["messages"].as_array().unwrap().last().unwrap().clone();
    assert_eq!((ours["direction"].as_str(), ours["sent_by_run"].as_i64()), (Some("out"), second["run"].as_i64()), "{thread}");
    assert_eq!(w.count(&format!("SELECT count(*) FROM sepia.flags WHERE object_type = 'Email' AND object_id = '{}' AND rule = 'waiting_on_us' AND closed_at IS NULL", &ann["Email/".len()..])), 0);

    // Ann answers our reply: it joins her thread, and is on the reply's decision too.
    let ours_id = sent[0]["message_id"].as_str().unwrap().to_string();
    mailbox.receive(json!({ "from": "ann@vogt.example", "subject": "Re: Opening hours", "text": "Thanks! ANN-SAYS-3", "message_id": "<m3@vogt.example>", "in_reply_to": ours_id, "references": [ours_id] }));
    let read = mailbox_read(&round(&w, &env));
    assert_eq!((read["filed"].as_i64(), read["threads"].as_i64(), read["answered"].as_i64()), (Some(1), Some(0), Some(1)), "no new thread: {read}");
    assert_eq!(w.count("SELECT count(*) FROM objects.\"Email\""), 3);
    let opened = e.call(&fiona, "open", &json!({ "object": ann }));
    assert_eq!((opened["properties"]["state"].as_str(), opened["properties"]["message_count"].as_i64()), (Some("waiting_on_us"), Some(4)), "{opened}");
    // Reading the mailbox again files nothing twice.
    let again = mailbox_read(&round(&w, &env));
    assert_eq!(again["filed"].as_i64(), Some(0), "{again}");
}

/// The guard on crm, where CRM's Client takes the firm's Customer over and a government customer is confidential.
/// Sam is in sales at internal, Clara at internal outside sales, Fiona at confidential in every compartment. The
/// replier agent is in sales at internal, and so is its model.
#[test]
fn on_crm_a_thread_linked_to_a_record_above_someones_clearance_is_never_listed_counted_or_read_by_them_nor_their_model() {
    let government = "INSERT INTO objects.\"Customer\" (_id, _source, _first_sync, _last_change, name, email, country, sales_id, industry, _level) VALUES
      ('crm:001G', 'crm', 1, 1, 'State Office', 'desk@state.example', 'US', '001G', 'Government', 2);";
    let w = World::new("samples/crm", &format!("{CRM_CUSTOMERS}{government}"));
    with_email(&w, json!({ "Client": { "take_over": "Customer" }, "Opportunity": { "as": "Deal" } }));
    let live = w.live_model();
    assert_eq!(live.ontology.object_types["Email"].links["customer"].to, "Customer", "the thread's client link follows Customer");
    let mailbox = Mailbox::start();
    let login = mailbox.login(PASSWORD);
    let env = [("SEPIA_SOURCE_MAILBOX_DSN", login.as_str())];
    mailbox.receive(json!({ "from": "ap@acme.example", "subject": "Remittance", "text": "We paid. ACME-SAYS-17", "message_id": "<a1@acme.example>" }));
    mailbox.receive(json!({ "from": "desk@state.example", "subject": "Tender 4471", "text": "Our budget is 2 million. STATE-SAYS-99", "message_id": "<s1@state.example>" }));
    let read = mailbox_read(&round(&w, &env));
    assert_eq!(read["threads"].as_i64(), Some(2), "{read}");
    let (acme, state) = (thread_of(&w, "ap@acme.example"), thread_of(&w, "desk@state.example"));
    // Each is linked to its customer, and the state's is as secret as its customer.
    assert_eq!(one(&w, &format!("SELECT to_id FROM sepia.links WHERE from_type = 'Email' AND link = 'customer' AND from_id = '{}'", &state["Email/".len()..])).as_deref(), Some("crm:001G"));
    assert_eq!(w.count(&format!("SELECT _level::bigint FROM objects.\"Email\" WHERE _id = '{}'", &state["Email/".len()..])), 2);

    let mut e = Engine::open(&live, &w.store).unwrap();
    let (fiona, clara) = (w.person(&mut e, "fiona"), w.person(&mut e, "clara"));
    let sam = add(&w, &mut e, "sam", "person", "internal", &["sales"]);

    // Fiona reads both.
    assert_eq!(e.call(&fiona, "query", &json!({ "type": "Email" }))["total"], 2);
    assert!(e.call(&fiona, "thread", &json!({ "object": state })).to_string().contains("STATE-SAYS-99"));
    // Sam reads Acme's, and the state's isn't there for him: not listed, counted, read, or on its customer.
    let listed = e.call(&sam, "query", &json!({ "type": "Email", "fields": ["subject", "correspondent"] }));
    assert_eq!(listed["total"], 1, "{listed}");
    assert!(!listed.to_string().contains("Tender") && !listed.to_string().contains("state.example"), "{listed}");
    let counted = e.call(&sam, "query", &json!({ "type": "Customer", "filter": "count(emails) > 0", "fields": ["name"] }));
    assert_eq!(counted["total"], 1, "{counted}");
    for tool in ["thread", "open", "read"] {
        let refused = e.call(&sam, tool, &json!({ "object": state }));
        assert_eq!(refused["error"], "not_found", "{tool}: {refused}");
        assert!(!refused.to_string().contains("STATE-SAYS") && !refused.to_string().contains("Tender"), "{tool}: {refused}");
    }
    let flags = e.call(&sam, "flags", &json!({}));
    assert!(!flags.to_string().contains("Tender") && !flags.to_string().contains(&state), "{flags}");
    assert!(e.call(&sam, "thread", &json!({ "object": acme })).to_string().contains("ACME-SAYS-17"));
    // Clara isn't in sales, so no thread is anything to her.
    let hers = e.call(&clara, "query", &json!({ "type": "Email" }));
    assert!(hers.get("error").is_some() || hers["total"] == 0, "{hers}");
    assert_eq!(e.call(&clara, "thread", &json!({ "object": acme }))["error"], "not_found");

    // The replier's model is cleared for internal: it reads Acme's words, marked, and never the state's.
    let replier = add(&w, &mut e, "replier", "agent", "internal", &["sales"]);
    agents::set(&mut w.client(), "replier", "You answer the firm's mail.", &[], None).unwrap();
    let _ = replier;
    w.client()
        .execute("INSERT INTO sepia.agent_work (agent, object, reason, why) VALUES ('replier', $1, 'changed', 'Someone wrote.')", &[&acme])
        .unwrap();
    let model = FakeModel::start();
    // It reads the thread's record first, as an agent does, which gives it `thread`.
    let script = json!([
        { "calls": [{ "name": "read", "args": { "object": acme } }] },
        { "calls": [{ "name": "thread", "args": { "object": acme } }] },
        { "calls": [{ "name": "thread", "args": { "object": state } }] },
        { "calls": [{ "name": "give_answer", "args": { "text": "I read the thread.", "facts": [] } }] },
    ]);
    http(model.port as u64, "POST", "/_script", &script.to_string());
    let url = model.url();
    let endpoint = sepia_gateway::NewEndpoint { name: "main", url: &url, model: "fake-model", runs: "inside", highest_level: "internal", compartments: &live.ontology.compartments, key_env: None, dimensions: None, closest_distance: None };
    sepia_gateway::add(&mut w.client(), &live.ontology.levels, &endpoint).unwrap();
    sepia_gateway::assign(&mut w.client(), "agent:replier", "main").unwrap();
    agents::run_once(&mut e);
    let heard = http(model.port as u64, "GET", "/_requests", "");
    assert!(heard.contains("ACME-SAYS-17"), "the model read the thread it's cleared for: {heard}");
    let marked = heard.replace("\\\"", "\"");
    assert!(marked.contains("\"untrusted_text\":\"We paid.") || marked.contains("\"untrusted_text\": \"We paid."), "{heard}");
    assert!(!heard.contains("STATE-SAYS-99") && !heard.contains("Tender 4471"), "a thread above the model reached it");
}

#[test]
fn the_mailboxs_login_never_shows_in_an_error_and_can_be_given_once_and_sealed() {
    let w = World::new("samples/maritime/model", "");
    with_email(&w, json!({}));
    let mailbox = Mailbox::start();
    mailbox.receive(json!({ "from": "crew@kestrel.example", "subject": "Berth", "text": "Which berth?", "message_id": "<k1@kestrel.example>" }));

    // A wrong password: the mailbox isn't read, and nothing says what was tried.
    let wrong = mailbox.login("not-the-password-4471");
    let read = mailbox_read(&round(&w, &[("SEPIA_SOURCE_MAILBOX_DSN", &wrong)]));
    let problem = read["problem"].as_str().unwrap_or_else(|| panic!("{read}")).to_string();
    assert!(!problem.contains("not-the-password-4471") && !problem.contains("sepia:"), "{problem}");
    let kept = one(&w, "SELECT problem FROM sepia.mail_inbox WHERE system = 'mailbox'").unwrap_or_default();
    assert!(!kept.contains("not-the-password-4471"), "{kept}");
    // Without a login it says where to set one.
    let read = mailbox_read(&round(&w, &[]));
    assert!(read["problem"].as_str().unwrap_or_default().contains("SEPIA_SOURCE_MAILBOX_DSN"), "{read}");
    assert_eq!(w.count("SELECT count(*) FROM objects.\"Email\""), 0);

    // Given once in Settings, it's checked, sealed, and opened by the worker; a wrong one isn't quoted back.
    let key = crate::connect::TEST_KEY;
    // SAFETY: every suite that sets these sets them to the same values.
    unsafe {
        std::env::set_var(sepia_gateway::sealed::KEY_ENV, key);
        std::env::set_var("SEPIA_ALLOW_LOCAL_SERVICES", "1");
    }
    let live = w.live_model();
    let mut e = Engine::open(&live, &w.store).unwrap();
    let rosa = w.person(&mut e, "rosa");
    let fields = |password: &str| {
        json!({ "address": "hello@agency.example", "user": "sepia", "password": password, "server": format!("127.0.0.1:{}", mailbox.smtp), "imap_server": format!("127.0.0.1:{}", mailbox.imap) })
    };
    let refused = setups::change(&mut e, &rosa, &json!({ "do": "turn_on", "setup": "mailbox", "fields": fields("typed-wrong-5520") }));
    assert!(refused.get("error").is_some(), "{refused}");
    assert!(!refused.to_string().contains("typed-wrong-5520"), "{refused}");
    let on = setups::change(&mut e, &rosa, &json!({ "do": "turn_on", "setup": "mailbox", "fields": fields(PASSWORD) }));
    assert_eq!((on["on"].as_str(), on["system"].as_str()), (Some("mailbox"), Some("mailbox")), "{on}");
    let settings = setups::read(&mut e, &rosa);
    assert_eq!(settings["mailbox"]["system"], "mailbox", "{settings}");
    assert!(!settings.to_string().contains(PASSWORD), "a sealed login is never shown again: {settings}");
    // Its sheet shows the mailbox and where it was found, from what the check found.
    assert_eq!(settings["mailbox"]["login"]["from"], "sealed", "{settings}");
    assert_eq!(settings["mailbox"]["pairs"][0], json!(["Mailbox", "hello@agency.example"]), "{settings}");
    // Someone who may not manage neither sees the mailbox's setup nor gives it.
    let clara = w.person(&mut e, "clara");
    let hers = setups::read(&mut e, &clara);
    assert_eq!(hers["error"], "not_a_manager", "{hers}");
    let theirs = setups::change(&mut e, &clara, &json!({ "do": "turn_on", "setup": "mailbox", "fields": fields("clara-typed-6631") }));
    assert_eq!(theirs["error"], "not_a_manager", "{theirs}");
    assert!(!format!("{hers}{theirs}").contains("clara-typed-6631") && !format!("{hers}{theirs}").contains("hello@agency"), "{hers} {theirs}");
    assert_eq!(w.count("SELECT count(*) FROM sepia.source_logins WHERE source = 'mailbox' AND given_by = 'clara'"), 0);
    let read = mailbox_read(&round(&w, &[(sepia_gateway::sealed::KEY_ENV, key), ("SEPIA_ALLOW_LOCAL_SERVICES", "1")]));
    assert_eq!(read["filed"].as_i64(), Some(1), "{read}");
    let logged = one(&w, "SELECT string_agg(args::text, ' ') FROM sepia.audit").unwrap_or_default();
    assert!(!logged.contains(PASSWORD) && !logged.contains("typed-wrong-5520") && !logged.contains("not-the-password-4471"), "the audit log holds no login");
    // Turned off, the sealed login is gone.
    let off = setups::change(&mut e, &rosa, &json!({ "do": "turn_off", "setup": "mailbox" }));
    assert!(off.get("error").is_none(), "{off}");
    assert_eq!(w.count("SELECT count(*) FROM sepia.source_logins WHERE source = 'mailbox'"), 0);
    assert_eq!(setups::read(&mut e, &rosa)["mailbox"]["pairs"], json!([]), "what was found goes with it");
    let logged = one(&w, "SELECT string_agg(args::text, ' ') FROM sepia.audit").unwrap_or_default();
    assert!(!logged.contains("clara-typed-6631"), "the audit log holds no login");
}

/// Stalwart, over JMAP: the firm's mail is read from Inbox and Sent into threads, by the ids each message names or the
/// thread the server put it in, and only what changed is read after that. The firm's own mail joins its thread, and
/// starts one only when someone wrote back. An approved reply goes with EmailSubmission. Given once in Settings, the
/// server is found to speak JMAP and its login sealed, and no error says the password.
#[test]
fn over_jmap_stalwarts_mail_is_kept_as_threads_and_an_approved_reply_is_submitted_in_its_thread() {
    let w = World::new("samples/maritime/model", "");
    with_email(&w, json!({}));
    let stalwart = Stalwart::start();
    let login = stalwart.login(PASSWORD);
    let env = [("SEPIA_SOURCE_MAILBOX_DSN", login.as_str())];

    // The firm wrote first, from its own mail program; the crew answered, and again in a message the server threaded
    // by itself. The firm's newsletter, which nobody answered, isn't a thread.
    stalwart.receive(json!({ "from": "hello@agency.example", "to": "crew@kestrel.example", "mailbox": "sent", "subject": "Berth for Kestrel", "text": "Berth 4 is free.", "message_id": "<o1@agency.example>" }));
    stalwart.receive(json!({ "from": "Crew <crew@kestrel.example>", "subject": "Re: Berth for Kestrel", "text": "We'll take it. CREW-SAYS-1", "message_id": "<a1@kestrel.example>", "in_reply_to": "<o1@agency.example>" }));
    stalwart.receive(json!({ "from": "crew@kestrel.example", "subject": "Berth for Kestrel", "text": "What time? CREW-SAYS-2", "message_id": "<a2@kestrel.example>", "thread_of": "<a1@kestrel.example>" }));
    stalwart.receive(json!({ "from": "hello@agency.example", "to": "list@agency.example", "mailbox": "sent", "subject": "Our news", "text": "News.", "message_id": "<n1@agency.example>" }));
    let read = mailbox_read(&round(&w, &env));
    assert_eq!((read["filed"].as_i64(), read["threads"].as_i64(), read["held"].as_i64(), read["answered"].as_i64()), (Some(3), Some(1), Some(0), Some(0)), "{read}");
    assert!(read.get("problem").is_none(), "{read}");
    let crew = thread_of(&w, "crew@kestrel.example");
    let live = w.live_model();
    let mut e = Engine::open(&live, &w.store).unwrap();
    let (rosa, fiona, paul) = (w.person(&mut e, "rosa"), w.person(&mut e, "fiona"), w.person(&mut e, "paul"));
    let opened = e.call(&fiona, "open", &json!({ "object": crew }));
    assert_eq!((opened["properties"]["subject"].as_str(), opened["properties"]["state"].as_str(), opened["properties"]["message_count"].as_i64()), (Some("Berth for Kestrel"), Some("waiting_on_us"), Some(3)), "{opened}");
    let thread = e.call(&fiona, "thread", &json!({ "object": crew }));
    let directions: Vec<&str> = thread["messages"].as_array().unwrap().iter().map(|m| m["direction"].as_str().unwrap()).collect();
    assert_eq!(directions, ["out", "in", "in"], "{thread}");
    assert!(thread["messages"][2]["text"]["untrusted_text"].as_str().unwrap().contains("CREW-SAYS-2"), "{thread}");
    assert_eq!(e.call(&paul, "thread", &json!({ "object": crew }))["error"], "not_found");

    // A person's own reply waits its two minutes, and nothing is submitted until then.
    let reply = run(&mut e, &fiona, json!({ "object": crew }), "send_reply", json!({ "text": "Nine o'clock. Fiona" }), "reply-1");
    assert_eq!(reply["state"], "scheduled", "{reply}");
    round(&w, &env);
    assert!(!stalwart.calls().contains(&"EmailSubmission/set".to_string()), "a reply was submitted inside its window");
    time_up(&w, &mut e, &reply);
    let sent_round = round(&w, &env);
    assert_eq!(sent_round["sent"][0]["state"], "done", "{sent_round}");
    let sent = stalwart.get("/_sent");
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!((sent[0]["to"].clone(), sent[0]["subject"].as_str(), sent[0]["from"].as_str()), (json!(["crew@kestrel.example"]), Some("Re: Berth for Kestrel"), Some("hello@agency.example")));
    assert_eq!(sent[0]["in_reply_to"], "<a2@kestrel.example>");
    let opened = e.call(&fiona, "open", &json!({ "object": crew }));
    assert_eq!((opened["properties"]["state"].as_str(), opened["properties"]["message_count"].as_i64()), (Some("waiting_on_them"), Some(4)), "{opened}");
    // Read back from Sent, the reply is already in its thread; reads now ask only what changed.
    let again = mailbox_read(&round(&w, &env));
    assert_eq!(again["filed"].as_i64(), Some(0), "{again}");
    assert!(stalwart.calls().contains(&"Email/changes".to_string()));

    // They answer, and the firm answers from its own mail program: their turn again, and nothing answered a decision.
    stalwart.receive(json!({ "from": "crew@kestrel.example", "subject": "Re: Berth for Kestrel", "text": "Can it be ten?", "message_id": "<a3@kestrel.example>", "in_reply_to": sent[0]["message_id"] }));
    stalwart.receive(json!({ "from": "hello@agency.example", "to": "crew@kestrel.example", "mailbox": "sent", "subject": "Re: Berth for Kestrel", "text": "Ten is fine.", "message_id": "<o2@agency.example>", "in_reply_to": "<a3@kestrel.example>" }));
    let read = mailbox_read(&round(&w, &env));
    assert_eq!((read["filed"].as_i64(), read["threads"].as_i64(), read["answered"].as_i64()), (Some(2), Some(0), Some(1)), "only theirs answers the reply's decision: {read}");
    let opened = e.call(&fiona, "open", &json!({ "object": crew }));
    assert_eq!((opened["properties"]["state"].as_str(), opened["properties"]["message_count"].as_i64()), (Some("waiting_on_them"), Some(6)), "{opened}");
    assert_eq!(w.count("SELECT count(*) FROM objects.\"Email\""), 1);

    // A wrong password is refused without being said.
    let wrong = stalwart.login("not-the-password-4471");
    let read = mailbox_read(&round(&w, &[("SEPIA_SOURCE_MAILBOX_DSN", &wrong)]));
    let problem = read["problem"].as_str().unwrap_or_else(|| panic!("{read}"));
    assert!(problem.contains("refused the login") && !problem.contains("not-the-password-4471"), "{problem}");

    // Given in Settings, the server is found to speak JMAP, and its login is sealed and read with.
    let key = crate::connect::TEST_KEY;
    // SAFETY: every suite that sets these sets them to the same values.
    unsafe {
        std::env::set_var(sepia_gateway::sealed::KEY_ENV, key);
        std::env::set_var("SEPIA_ALLOW_LOCAL_SERVICES", "1");
    }
    let fields = |password: &str| json!({ "address": "hello@agency.example", "user": "sepia", "password": password, "server": format!("127.0.0.1:{}", stalwart.port) });
    let checked = setups::change(&mut e, &rosa, &json!({ "do": "check", "setup": "mailbox", "fields": fields(PASSWORD) }));
    assert_eq!(checked["kind"], "jmap", "{checked}");
    let refused = setups::change(&mut e, &rosa, &json!({ "do": "turn_on", "setup": "mailbox", "fields": fields("typed-wrong-5520") }));
    assert_eq!(refused["error"], "refused", "{refused}");
    assert!(!refused.to_string().contains("typed-wrong-5520"), "{refused}");
    let on = setups::change(&mut e, &rosa, &json!({ "do": "turn_on", "setup": "mailbox", "fields": fields(PASSWORD) }));
    assert_eq!(on["on"], "mailbox", "{on}");
    stalwart.receive(json!({ "from": "crew@kestrel.example", "subject": "Re: Berth for Kestrel", "text": "Thanks.", "message_id": "<a4@kestrel.example>", "in_reply_to": "<o2@agency.example>" }));
    let read = mailbox_read(&round(&w, &[(sepia_gateway::sealed::KEY_ENV, key), ("SEPIA_ALLOW_LOCAL_SERVICES", "1")]));
    assert_eq!(read["filed"].as_i64(), Some(1), "{read}");
    let logged = one(&w, "SELECT string_agg(args::text, ' ') FROM sepia.audit").unwrap_or_default();
    assert!(!logged.contains(PASSWORD) && !logged.contains("typed-wrong-5520") && !logged.contains("not-the-password-4471"), "the audit log holds no login");
    // Only the server's own host was ever called.
    assert!(stalwart.get("/_requests").iter().all(|r| r["host"].as_str().is_some_and(|h| h.starts_with("127.0.0.1"))));
}

/// Outlook, over Microsoft Graph: what came in is kept as threads with what the firm sent from Outlook itself, even weeks
/// before; an approved reply goes, is known again in Sent Items under an id of Exchange's own, and an answer to that id
/// answers it; and the calendar's meetings are kept, never a private one, until they're called off. Nobody below the
/// mailbox's level sees any of it.
#[test]
fn over_microsoft_365_threads_hold_what_the_firm_sent_from_outlook_and_meetings_go_when_theyre_called_off() {
    let w = World::new("samples/maritime/model", "");
    with_email(&w, json!({}));
    let outlook = crate::billing::Fake::start("m365.py", &[]);
    let port = outlook.port("http");
    let post = |path: &str, body: Value| http(port, "POST", path, &body.to_string());
    let login = format!("m365://127.0.0.1:{port}?access_token=m365-test-token&from=hello%40agency.example");
    let env = [("SEPIA_SOURCE_MAILBOX_DSN", login.as_str()), ("SEPIA_ALLOW_LOCAL_SERVICES", "1")];
    let day = |days: i32, hour: i32| one(&w, &format!("SELECT to_char(now() + interval '{days} days', 'YYYY-MM-DD') || 'T{hour:02}:00:00'")).unwrap();

    // The firm wrote first, long before Sepia was here; the crew answers now. Its newsletter isn't a thread.
    post("/_state", json!({ "renames": true }));
    post("/_receive", json!({ "from": "hello@agency.example", "to": "crew@kestrel.example", "subject": "Berth for Kestrel", "text": "Berth 4 is free.", "message_id": "<o1@agency.example>", "thread": "c1", "received": format!("{}Z", day(-80, 9)) }));
    post("/_receive", json!({ "from": "hello@agency.example", "to": "list@agency.example", "subject": "Our news", "text": "News.", "thread": "c2" }));
    post("/_receive", json!({ "from": "crew@kestrel.example", "subject": "Re: Berth for Kestrel", "text": "We'll take it. CREW-SAYS-1", "message_id": "<a1@kestrel.example>", "in_reply_to": "<o1@agency.example>", "thread": "c1" }));
    let event = |id: &str, title: &str, days: i32, more: Value| {
        let mut given = json!({ "id": id, "iCalUId": format!("uid-{id}"), "type": "singleInstance", "subject": title, "start": { "dateTime": day(days, 9) }, "end": { "dateTime": day(days, 10) }, "sensitivity": "normal",
            "organizer": { "emailAddress": { "address": "hello@agency.example" } }, "attendees": [{ "status": { "response": "accepted" }, "emailAddress": { "name": "Crew", "address": "crew@kestrel.example" } }] });
        given.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        given
    };
    post("/_event", event("berth", "Berth visit", 3, json!({})));
    post("/_event", event("dock", "Dock talk", 5, json!({})));
    post("/_event", event("doctor", "DOCTOR-7731", 4, json!({ "sensitivity": "private" })));

    let read = mailbox_read(&round(&w, &env));
    assert_eq!((read["filed"].as_i64(), read["threads"].as_i64(), read["meetings"].as_i64()), (Some(2), Some(1), Some(2)), "{read}");
    assert!(["problem", "sent_problem", "calendar_problem"].iter().all(|p| read.get(*p).is_none()), "{read}");
    let crew = thread_of(&w, "crew@kestrel.example");
    let live = w.live_model();
    let mut e = Engine::open(&live, &w.store).unwrap();
    let (fiona, paul) = (w.person(&mut e, "fiona"), w.person(&mut e, "paul"));
    let directions = |e: &mut Engine<'_>, who: &Actor| {
        let thread = e.call(who, "thread", &json!({ "object": crew }));
        thread["messages"].as_array().unwrap_or_else(|| panic!("{thread}")).iter().map(|m| m["direction"].as_str().unwrap().to_string()).collect::<Vec<_>>()
    };
    assert_eq!(directions(&mut e, &fiona), ["out", "in"]);
    assert_eq!(e.call(&paul, "thread", &json!({ "object": crew }))["error"], "not_found");
    let meetings = |e: &mut Engine<'_>, who: &Actor| e.call(who, "query", &json!({ "type": "Meeting", "fields": ["title"] }));
    let hers = meetings(&mut e, &fiona);
    assert_eq!(hers["total"], 2, "{hers}");
    let his = meetings(&mut e, &paul);
    assert!(his["total"].as_i64().unwrap_or(0) == 0 && !his.to_string().contains("Berth visit"), "{his}");
    assert_eq!(w.count("SELECT count(*) FROM objects.\"Meeting\" WHERE title LIKE '%7731%'"), 0, "a private meeting is never read");

    // A person's reply goes after its two minutes, and is known again in Sent Items, whatever id it was given there.
    let reply = run(&mut e, &fiona, json!({ "object": crew }), "send_reply", json!({ "text": "Nine o'clock. Fiona" }), "reply-1");
    time_up(&w, &mut e, &reply);
    let sent_round = round(&w, &env);
    assert_eq!(sent_round["sent"][0]["state"], "done", "{sent_round}");
    let sent: Value = serde_json::from_str(&http(port, "GET", "/_sent", "")).unwrap();
    assert_eq!((sent[0]["to"].as_str(), sent[0]["in_reply_to"].as_str()), (Some("crew@kestrel.example"), Some("<a1@kestrel.example>")), "{sent}");
    assert!(sent[0]["message_id"].as_str().unwrap().starts_with("<RENAMED"), "{sent}");
    post("/_receive", json!({ "from": "crew@kestrel.example", "subject": "Re: Berth for Kestrel", "text": "Fine.", "message_id": "<a2@kestrel.example>", "in_reply_to": sent[0]["message_id"], "thread": "c1" }));
    let read = mailbox_read(&round(&w, &env));
    assert_eq!((read["filed"].as_i64(), read["threads"].as_i64(), read["answered"].as_i64()), (Some(1), Some(0), Some(1)), "{read}");
    assert_eq!(directions(&mut e, &fiona), ["out", "in", "out", "in"], "the copy in Sent Items is the reply Sepia already keeps");
    // An answer that comes within the second is still after what it answers, though its date has no fractions.
    let same_second = "UPDATE sepia.email_messages SET sent_at = (SELECT date_trunc('second', sent_at) FROM sepia.email_messages ORDER BY id DESC LIMIT 1) + interval '0.5 seconds'
         WHERE id = (SELECT max(id) FROM sepia.email_messages WHERE direction = 'out')";
    assert_eq!(w.client().execute(same_second, &[]).unwrap(), 1);
    assert_eq!(directions(&mut e, &fiona), ["out", "in", "out", "in"]);

    // The firm answers from Outlook: their turn. One meeting is called off and one moves, and ten minutes on the
    // calendar is read again.
    // The firm's answer has the same second as the message before it, and is still the latest.
    let second = one(&w, r#"UPDATE objects."Email" SET last_message_at = date_trunc('second', last_message_at) + interval '0.5 seconds' RETURNING to_char(last_message_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS"Z"')"#).unwrap();
    post("/_receive", json!({ "from": "hello@agency.example", "to": "crew@kestrel.example", "subject": "Re: Berth for Kestrel", "text": "See you.", "in_reply_to": "<a2@kestrel.example>", "thread": "c1", "received": second }));
    post("/_event", json!({ "id": "dock", "gone": true }));
    post("/_event", event("berth", "Berth visit, moved", 6, json!({})));
    let earlier = r#"UPDATE sepia.mail_inbox SET cursor = regexp_replace(cursor, '"calendar":"[^"]*"', '"calendar":"2026-01-01T00:00:00Z"')"#;
    w.client().execute(earlier, &[]).unwrap();
    let read = mailbox_read(&round(&w, &env));
    assert_eq!(read["meetings"].as_i64(), Some(1), "{read}");
    let opened = e.call(&fiona, "open", &json!({ "object": crew }));
    assert_eq!((opened["properties"]["state"].as_str(), opened["properties"]["message_count"].as_i64()), (Some("waiting_on_them"), Some(5)), "{opened}");

    let on = |e: &mut Engine<'_>, off: bool| e.call(&fiona, "query", &json!({ "type": "Meeting", "filter": format!("called_off == {off}"), "fields": ["title"] }));
    let (still, off) = (on(&mut e, false), on(&mut e, true));
    assert!(still["total"] == 1 && still.to_string().contains("Berth visit, moved"), "{still}");
    assert!(off["total"] == 1 && off.to_string().contains("Dock talk"), "{off}");

    // Without the permission for the calendar, mail is still read, and it says so.
    post("/_state", json!({ "no_calendar": true }));
    w.client().execute(earlier, &[]).unwrap();
    let read = mailbox_read(&round(&w, &env));
    assert!(read["calendar_problem"].as_str().is_some_and(|p| p.contains("Calendars.Read")), "{read}");
    assert_eq!(on(&mut e, false)["total"], 1);
}

/// The outbox worker as Sepia runs it: started once, with no `--once`, its error output kept in a file. It's stopped
/// when dropped.
struct Running {
    worker: Child,
    said: std::path::PathBuf,
}

impl Running {
    fn start(w: &World, env: &[(&str, &str)]) -> Self {
        let said = std::env::temp_dir().join(format!("{}-outbox.log", w.live.file_name().unwrap().to_string_lossy()));
        let mut worker = Command::new(env!("CARGO_BIN_EXE_sepia-worker"));
        worker.env_remove("SEPIA_SOURCE_MAIL_DSN");
        for (name, value) in env {
            worker.env(name, value);
        }
        let worker = worker
            .current_dir(repo())
            .arg("outbox")
            .arg(&w.live)
            .args(["--store", &w.store, "--python", &python()])
            .stdout(Stdio::null())
            .stderr(std::fs::File::create(&said).unwrap())
            .spawn()
            .expect("the worker starts");
        Self { worker, said }
    }

    fn said(&self) -> String {
        std::fs::read_to_string(&self.said).unwrap_or_default()
    }

    /// Waits up to a minute for `done`, and says what the worker said if it never comes.
    fn until(&mut self, what: &str, mut done: impl FnMut() -> bool) {
        let started = std::time::Instant::now();
        while !done() {
            assert!(self.worker.try_wait().unwrap().is_none(), "the outbox stopped: {}", self.said());
            assert!(started.elapsed() < std::time::Duration::from_secs(60), "{what} didn't happen: {}", self.said());
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.worker.kill();
        let _ = self.worker.wait();
        let _ = std::fs::remove_file(&self.said);
    }
}

/// Installing an app publishes a new model, and the outbox worker that was already running moves to it: it reads the
/// new mailbox, and a reply approved afterwards is sent, with no restart. Until it's approved, nothing goes.
#[test]
fn a_running_outbox_moves_to_each_published_model_and_sends_an_approved_reply_without_a_restart() {
    let w = World::new("samples/crm", CRM_CUSTOMERS);
    let mailbox = Mailbox::start();
    let login = mailbox.login(PASSWORD);
    mailbox.receive(json!({ "from": "ap@acme.example", "subject": "Remittance", "text": "We paid. When is the next invoice?", "message_id": "<a1@acme.example>" }));
    let mut outbox = Running::start(&w, &[("SEPIA_SOURCE_MAILBOX_DSN", login.as_str())]);
    let before = w.live_model().version;

    // CRM, then Email: two publishes while the worker runs.
    with_email(&w, json!({ "Client": { "take_over": "Customer" }, "Opportunity": { "as": "Deal" } }));
    let live = w.live_model();
    assert_ne!(live.version, before);
    let threads = || w.count("SELECT count(*) FROM objects.\"Email\" WHERE correspondent = 'ap@acme.example'");
    outbox.until("reading the new mailbox", || threads() == 1);
    assert!(outbox.said().contains(&format!("now sends with model {}", live.version)), "{}", outbox.said());
    let acme = thread_of(&w, "ap@acme.example");

    let mut e = Engine::open(&live, &w.store).unwrap();
    let fiona = w.person(&mut e, "fiona");
    let replier = add(&w, &mut e, "replier", "agent", "internal", &["sales"]);
    agents::set(&mut w.client(), "replier", "You answer the firm's mail.", &[], None).unwrap();
    let draft = run(&mut e, &replier, json!({ "object": acme }), "send_reply", json!({ "text": "The next one goes out on the first. Fiona" }), "reply-1");
    assert_eq!(draft["state"], "waiting", "{draft}");
    std::thread::sleep(std::time::Duration::from_secs(3));
    assert!(mailbox.sent().is_empty(), "a reply went before its approval");

    let approved = e.call(&fiona, "decide", &json!({ "id": draft["run"], "decision": "approve" }));
    assert_eq!(approved["state"], "scheduled", "{approved}");
    time_up(&w, &mut e, &draft);
    outbox.until("sending the approved reply", || mailbox.sent().len() == 1);
    let sent = mailbox.sent();
    assert_eq!((sent[0]["to"].clone(), sent[0]["subject"].as_str()), (json!(["ap@acme.example"]), Some("Re: Remittance")), "{sent:?}");
    // The outbox marks the run done just after the mail goes, so a busy machine may still be between the two.
    let state = || -> String { w.client().query_one("SELECT state FROM sepia.runs WHERE id = $1", &[&draft["run"].as_i64().unwrap()]).unwrap().get(0) };
    outbox.until("marking the reply's run done", || state() == "done");
    // The send is on the audit log under the new model, and the worker never said the mailbox's password.
    let logged = one(&w, &format!("SELECT string_agg(model_version, ' ') FROM sepia.audit WHERE tool = 'outbox' AND args->>'run' = '{}'", draft["run"])).unwrap_or_default();
    assert!(logged.contains(&live.version), "{logged}");
    assert!(!outbox.said().contains(PASSWORD), "{}", outbox.said());

    // Drive on top brings the lake, whose profile sorts before the mail systems': the version the publish records is
    // the version of the folder it wrote, so the store and the running outbox both move to it.
    w.change(json!({ "install_app": "drive" }));
    let drive = w.live_model();
    assert_ne!(drive.version, live.version);
    let recorded = one(&w, "SELECT version FROM sepia.syncs ORDER BY id DESC LIMIT 1").unwrap_or_default();
    assert_eq!(recorded, drive.version, "the publish recorded a version the folder doesn't compile to");
    let (said, moved) = (outbox.said.clone(), format!("now sends with model {}", drive.version));
    outbox.until("moving to the model with Drive", || std::fs::read_to_string(&said).unwrap_or_default().contains(&moved));
}
