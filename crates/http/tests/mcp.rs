//! An outside agent over MCP, on the unseen sample's model, with rows written by hand: it reads an invoice as a resource,
//! subscribes to it and is told when it changes, at its clearance, and it lists Sepia's prompts and
//! decides a signal with one, ending in a decision a person sees. The client is written here, so no real one is
//! needed. The guard's own cases, a type above the reader, are in `guard.rs`. Needs `docker compose up` in `deploy/`.
//!
//! Hansa owes three overdue invoices, each with its overdue signal: 12,400 EUR, 800 EUR and 3,000 CHF.

use crate::store;
use postgres::{Client, NoTls};
use sepia_engine::{Actor, Engine, actors};
use sepia_http::mcp;
use sepia_ontology::{Compiled, Inputs, compile_full};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

const DATA: &str = r#"
INSERT INTO sepia.model_versions (version, language, model) VALUES ('{version}', '0.1', '{}');
INSERT INTO sepia.syncs (version) VALUES ('{version}');
INSERT INTO objects."Customer" (_id, _source, _level, _first_sync, _last_change, customer_number, name, city, country, payment_terms_days, blocked, contact_email) VALUES
    ('erp:10095', 'erp', 1, 1, 1, '10095', 'Hansa Antrieb AG', 'Hamburg', 'DE', 30, false, 'ap@hansa.example');
INSERT INTO objects."Order" (_id, _source, _level, _first_sync, _last_change, order_number, status, ordered_on) VALUES
    ('erp:1', 'erp', 1, 1, 1, '1', 'delivered', '2026-08-20');
INSERT INTO objects."Invoice" (_id, _source, _level, _first_sync, _last_change, invoice_number, invoiced_on, due_date, amount__amount, amount__currency, paid__amount, paid__currency, currency, dunning_level, cancelled) VALUES
    ('erp:500925', 'erp', 1, 1, 1, '500925', '2026-09-01', '2026-10-01', 12400.00, 'EUR', 0.00, 'EUR', 'EUR', 1, false),
    ('erp:500926', 'erp', 1, 1, 1, '500926', '2026-09-02', '2026-10-02', 800.00, 'EUR', 0.00, 'EUR', 'EUR', 0, false),
    ('erp:500927', 'erp', 1, 1, 1, '500927', '2026-09-03', '2026-10-03', 3000.00, 'CHF', 0.00, 'CHF', 'CHF', 0, false);
INSERT INTO sepia.links (from_type, link, from_id, to_type, to_id) VALUES
    ('Order', 'customer', 'erp:1', 'Customer', 'erp:10095'),
    ('Invoice', 'customer', 'erp:500925', 'Customer', 'erp:10095'),
    ('Invoice', 'customer', 'erp:500926', 'Customer', 'erp:10095'),
    ('Invoice', 'customer', 'erp:500927', 'Customer', 'erp:10095'),
    ('Invoice', 'order', 'erp:500925', 'Order', 'erp:1'),
    ('Invoice', 'order', 'erp:500926', 'Order', 'erp:1'),
    ('Invoice', 'order', 'erp:500927', 'Order', 'erp:1');
INSERT INTO sepia.flags (object_type, object_id, kind, rule, severity, level, compartments) VALUES
    ('Invoice', 'erp:500925', 'rule', 'overdue', 'medium', 1, '{finance}'),
    ('Invoice', 'erp:500926', 'rule', 'overdue', 'medium', 1, '{finance}'),
    ('Invoice', 'erp:500927', 'rule', 'overdue', 'medium', 1, '{finance}');
"#;

const INVOICE: &str = "Invoice/erp:500925";

fn model_text() -> (String, String) {
    let model = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../samples/unseen/model/ontology.yaml")).unwrap();
    let mail = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../samples/unseen/model/connectors/mail.yaml")).unwrap();
    (model, mail)
}

struct Fixture {
    compiled: Compiled,
    name: String,
    dsn: String,
}

impl Fixture {
    fn new() -> Self {
        let (model, mail) = model_text();
        let compiled = compile_full(&Inputs { ontology: model, bindings: None, connectors: vec![("mail".to_string(), mail)] })
            .unwrap_or_else(|outcome| panic!("unseen's model doesn't compile: {:#?}", outcome.errors));
        let (name, dsn) = store::seeded("mcp", &compiled.ontology, &DATA.replace("{version}", &compiled.version));
        Self { compiled, name, dsn }
    }

    fn client(&self) -> Client {
        Client::connect(&self.dsn, NoTls).unwrap()
    }

    fn engine(&self) -> Engine<'_> {
        Engine::open(&self.compiled, &self.dsn).unwrap()
    }

    fn token(&self, id: &str, kind: &str, level: &str, compartments: &[&str]) -> String {
        let compartments: Vec<String> = compartments.iter().map(|c| c.to_string()).collect();
        actors::add(&mut self.client(), &self.compiled.ontology, id, kind, level, &compartments, None).unwrap()
    }

    fn actor(&self, e: &mut Engine<'_>, id: &str, kind: &str, level: &str, compartments: &[&str]) -> Actor {
        let token = self.token(id, kind, level, compartments);
        e.authenticate(&token).unwrap()
    }

    /// The id of the overdue signal on an invoice.
    fn signal_on(&self, invoice: &str) -> i64 {
        let id = invoice.strip_prefix("Invoice/").unwrap();
        self.client().query_one("SELECT id FROM sepia.flags WHERE object_type = 'Invoice' AND object_id = $1", &[&id]).unwrap().get(0)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        store::drop(&self.name);
    }
}

/// Answers a whole conversation with the server in this process, and returns every line it wrote.
fn converse(e: &mut Engine<'_>, token: &str, requests: &[Value]) -> Vec<Value> {
    let input: String = requests.iter().map(|r| format!("{r}\n")).collect();
    let mut output = Vec::new();
    mcp::serve(e, token, std::io::Cursor::new(input), &mut output).unwrap();
    String::from_utf8(output).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect()
}

fn request(id: i64, method: &str, params: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })
}

fn reply(lines: &[Value], id: i64) -> &Value {
    lines.iter().find(|l| l["id"] == id).unwrap_or_else(|| panic!("no answer to {id}: {lines:?}"))
}

fn tool_result(lines: &[Value], id: i64) -> Value {
    let answered = reply(lines, id);
    serde_json::from_str(answered["result"]["content"][0]["text"].as_str().unwrap_or_else(|| panic!("{answered}"))).unwrap()
}

// The real server, as a separate process, so it can tell the client of changes between requests

/// How often the server looks at subscribed records again, shortened from its usual second.
const WATCH: std::time::Duration = std::time::Duration::from_millis(200);

struct Server {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    dir: std::path::PathBuf,
    next: i64,
}

impl Server {
    fn start(f: &Fixture, token: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("{}-model", f.name));
        std::fs::create_dir_all(dir.join("connectors")).unwrap();
        let (model, mail) = model_text();
        std::fs::write(dir.join("ontology.yaml"), model).unwrap();
        std::fs::write(dir.join("connectors").join("mail.yaml"), mail).unwrap();
        let mut child = Command::new(env!("CARGO_BIN_EXE_sepia-engine"))
            .arg("serve")
            .arg(&dir)
            .env("SEPIA_TOKEN", token)
            .env("SEPIA_STORE", &f.dsn)
            .env("SEPIA_WATCH_EVERY_MS", WATCH.as_millis().to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let stdin = child.stdin.take().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        let mut server = Self { child, stdin, stdout, dir, next: 0 };
        server.request("initialize", json!({ "protocolVersion": "2025-11-25", "capabilities": {}, "clientInfo": { "name": "test", "version": "1" } }));
        server
    }

    /// Asks one thing, and returns its answer, leaving out the word that its tools changed.
    fn request(&mut self, method: &str, params: Value) -> Value {
        self.next += 1;
        writeln!(self.stdin, "{}", request(self.next, method, params)).unwrap();
        self.stdin.flush().unwrap();
        loop {
            let mut line = String::new();
            self.stdout.read_line(&mut line).unwrap();
            let message: Value = serde_json::from_str(&line).unwrap_or_else(|_| panic!("not JSON: {line}"));
            if message["id"] == self.next {
                return message;
            }
            assert_eq!(message["method"], "notifications/tools/list_changed", "announced before its answer: {message}");
        }
    }

    /// What it announces over `cycles` of its watch, or until it announces something and one cycle more.
    fn heard(&mut self, cycles: u32, until_one: bool) -> Vec<Value> {
        let mut until = std::time::Instant::now() + WATCH * cycles;
        let mut heard: Vec<Value> = Vec::new();
        while std::time::Instant::now() < until {
            let before = heard.len();
            self.next += 1;
            let id = self.next;
            writeln!(self.stdin, "{}", request(id, "ping", json!({}))).unwrap();
            self.stdin.flush().unwrap();
            loop {
                let mut line = String::new();
                self.stdout.read_line(&mut line).unwrap();
                let message: Value = serde_json::from_str(&line).unwrap_or_else(|_| panic!("not JSON: {line}"));
                if message["id"] == id {
                    break;
                }
                heard.push(message);
            }
            if until_one && before == 0 && !heard.is_empty() {
                until = std::time::Instant::now() + WATCH;
            }
            std::thread::sleep(WATCH / 3);
        }
        heard
    }

    fn finish(self) {
        let Server { child, stdin, stdout, dir, .. } = self;
        drop(stdin);
        drop(stdout);
        let _ = child.wait_with_output();
        let _ = std::fs::remove_dir_all(dir);
    }
}

/// A sync that changes one value of a record, as the worker writes it.
fn sync_change(f: &Fixture, ty: &str, id: &str, column: &str, property: &str, before: &str, after: &str, value: &str) {
    f.client()
        .batch_execute(&format!(
            "INSERT INTO sepia.syncs (version) VALUES ('{version}');
             UPDATE objects.\"{ty}\" SET {column} = {value} WHERE _id = '{id}';
             INSERT INTO sepia.history (sync_id, object_type, object_id, property, old_value, new_value, source)
                 VALUES ((SELECT max(id) FROM sepia.syncs), '{ty}', '{id}', '{property}', '{before}', '{after}', 'erp');",
            version = f.compiled.version,
        ))
        .unwrap();
}

fn updated(uri: &str) -> Value {
    json!({ "jsonrpc": "2.0", "method": "notifications/resources/updated", "params": { "uri": uri } })
}

// Objects as resources

#[test]
fn an_mcp_client_reads_an_invoice_as_a_resource_subscribes_and_is_told_when_it_changes_at_its_clearance() {
    let f = Fixture::new();
    let mut e = f.engine();
    let token = f.token("collector", "agent", "internal", &["finance"]);
    let mut server = Server::start(&f, &token);
    let signal = f.signal_on(INVOICE);

    // What's waiting for it is listed: the three overdue signals, each as a resource it can read or decide.
    let listed = server.request("resources/list", json!({}));
    let resources = listed["result"]["resources"].as_array().unwrap_or_else(|| panic!("{listed}"));
    let uris: Vec<&str> = resources.iter().map(|r| r["uri"].as_str().unwrap()).collect();
    assert_eq!(uris.len(), 3, "{listed}");
    assert!(uris.contains(&format!("sepia://Signal/{signal}").as_str()), "{listed}");
    let first = resources.iter().find(|r| r["uri"] == format!("sepia://Signal/{signal}")).unwrap();
    assert_eq!(first["title"], "overdue on 500925", "{first}");
    assert_eq!(first["mimeType"], "application/json");
    // And each type it may read has its own template.
    let templates = server.request("resources/templates/list", json!({}));
    let names: Vec<&str> = templates["result"]["resourceTemplates"].as_array().unwrap().iter().map(|t| t["uriTemplate"].as_str().unwrap()).collect();
    for name in ["sepia://{type}/{id}", "sepia://Invoice/{id}", "sepia://Customer/{id}", "sepia://Signal/{id}", "sepia://Decision/{id}"] {
        assert!(names.contains(&name), "{name}: {names:?}");
    }

    // The invoice reads as its semantic object, the same as the read tool gives it.
    let read = server.request("resources/read", json!({ "uri": format!("sepia://{INVOICE}") }));
    let held: Value = serde_json::from_str(read["result"]["contents"][0]["text"].as_str().unwrap_or_else(|| panic!("{read}"))).unwrap();
    assert_eq!(held["identity"]["title"], "500925");
    assert_eq!(held["object"], INVOICE);
    // So does its signal, which says what it's on.
    let read = server.request("resources/read", json!({ "uri": format!("sepia://Signal/{signal}") }));
    assert!(read["result"]["contents"][0]["text"].as_str().unwrap().contains(INVOICE), "{read}");

    // Subscribed, it's told when the invoice changes: here a part payment arrives with a sync.
    for uri in [format!("sepia://{INVOICE}"), "sepia://Customer/erp:10095".to_string()] {
        assert_eq!(server.request("resources/subscribe", json!({ "uri": uri }))["result"], json!({}));
    }
    sync_change(&f, "Invoice", "erp:500925", "paid__amount", "paid", "{\"amount\": 0, \"currency\": \"EUR\"}", "{\"amount\": 4000, \"currency\": \"EUR\"}", "4000");
    let heard = server.heard(20, true);
    assert_eq!(heard, [updated(&format!("sepia://{INVOICE}"))], "{heard:?}");
    let read = server.request("resources/read", json!({ "uri": format!("sepia://{INVOICE}") }));
    assert!(read["result"]["contents"][0]["text"].as_str().unwrap().contains("4000"), "{read}");

    // At its clearance: the customer's contact is above it, so a new address moves nothing it reads.
    sync_change(&f, "Customer", "erp:10095", "contact_email", "contact_email", "\"ap@hansa.example\"", "\"pay@hansa.example\"", "'pay@hansa.example'");
    let heard = server.heard(4, false);
    assert!(heard.is_empty(), "{heard:?}");
    server.finish();

    // A client without finance can't read the invoice, and is refused as if it weren't there.
    let clerk = f.token("clerk", "agent", "internal", &[]);
    let lines = converse(
        &mut e,
        &clerk,
        &[
            request(1, "resources/read", json!({ "uri": format!("sepia://{INVOICE}") })),
            request(2, "resources/read", json!({ "uri": "sepia://Invoice/erp:999999" })),
            request(3, "resources/subscribe", json!({ "uri": format!("sepia://{INVOICE}") })),
            request(4, "resources/list", json!({})),
        ],
    );
    assert_eq!(reply(&lines, 1)["error"]["code"], -32002, "{lines:?}");
    assert_eq!(reply(&lines, 1)["error"], reply(&lines, 2)["error"]);
    assert_eq!(reply(&lines, 3)["error"], reply(&lines, 2)["error"]);
    assert_eq!(reply(&lines, 4)["result"]["resources"], json!([]), "{lines:?}");
}

// Prompts for common jobs

#[test]
fn a_client_lists_the_prompts_and_decides_a_signal_ending_in_a_decision_a_person_sees() {
    let f = Fixture::new();
    let mut e = f.engine();
    let token = f.token("collector", "agent", "internal", &["finance"]);
    let pat = f.actor(&mut e, "pat", "person", "internal", &["finance"]);
    let signal = f.signal_on(INVOICE);
    let lines = converse(
        &mut e,
        &token,
        &[
            request(1, "initialize", json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "claude", "version": "1" } })),
            request(2, "prompts/list", json!({})),
            request(3, "prompts/get", json!({ "name": "decide_signal", "arguments": { "signal": format!("Signal/{signal}") } })),
            request(4, "tools/list", json!({})),
            // The client does what the prompt says: the invoice is 12,400 EUR overdue, and a reminder answers it.
            request(5, "tools/call", json!({ "name": "Invoice_send_reminder", "arguments": {
                "object": INVOICE,
                "params": {},
                "reason": "12,400.00 EUR has been overdue since 2026-10-01 (Invoice/erp:500925#values.outstanding), and no reminder has gone out.",
                "key": "decide-1",
            } })),
        ],
    );
    assert!(reply(&lines, 1)["result"]["capabilities"]["prompts"].is_object(), "{lines:?}");
    let prompts: Vec<&str> = reply(&lines, 2)["result"]["prompts"].as_array().unwrap().iter().map(|p| p["name"].as_str().unwrap()).collect();
    assert_eq!(prompts, ["decide_signal", "investigate_record", "explain_number"]);

    // The prompt holds the job, the signal and its invoice, as the client may read them.
    let got = &reply(&lines, 3)["result"];
    let messages = got["messages"].as_array().unwrap_or_else(|| panic!("{got}"));
    assert_eq!(messages.len(), 3, "{got}");
    let job = messages[0]["content"]["text"].as_str().unwrap();
    assert!(job.contains("Invoice_<action>") && job.contains("open_work"), "{job}");
    assert_eq!(messages[1]["content"]["resource"]["uri"], format!("sepia://Signal/{signal}"));
    assert_eq!(messages[2]["content"]["resource"]["uri"], format!("sepia://{INVOICE}"));
    let invoice: Value = serde_json::from_str(messages[2]["content"]["resource"]["text"].as_str().unwrap()).unwrap();
    assert!(invoice["actions"].to_string().contains("send_reminder"), "{invoice}");
    // Reading for the prompt discovered invoices, so it's told its tools changed, and has the reminder's.
    let changed = lines.iter().position(|l| l["method"] == "notifications/tools/list_changed").unwrap_or_else(|| panic!("{lines:?}"));
    assert!(changed > lines.iter().position(|l| l["id"] == 3).unwrap());
    assert!(reply(&lines, 4)["result"]["tools"].to_string().contains("\"Invoice_send_reminder\""), "{lines:?}");

    // 12,400 EUR is above what may go out alone, so it waits for a person.
    let ran = tool_result(&lines, 5);
    assert_eq!(ran["state"], "waiting", "{ran}");
    let run = ran["run"].as_i64().unwrap();

    // Pat sees it in their queue, and the decision shows what the client read for it.
    let queue = e.call(&pat, "decisions", &json!({ "kind": "approve" })).to_string();
    assert!(queue.contains(INVOICE) && queue.contains("collector"), "{queue}");
    let seen = e.call(&pat, "decision", &json!({ "id": run }));
    assert_eq!(seen["decision"]["proposed_by"], "collector", "{seen}");
    assert!(seen["why"]["reason"].to_string().contains("12,400.00 EUR"), "{seen}");
    let read: Vec<Value> = seen["why"]["read"].as_array().unwrap_or_else(|| panic!("{seen}")).iter().map(|r| r["object"].clone()).collect();
    assert!(read.contains(&json!(INVOICE)) && read.contains(&json!(format!("Signal/{signal}"))), "{seen}");
    let invoice_read = seen["why"]["read"].as_array().unwrap().iter().find(|r| r["object"] == INVOICE).unwrap();
    assert!(invoice_read["parts"].as_array().unwrap().contains(&json!("values")), "{invoice_read}");
    assert!(invoice_read["read_at"].is_string(), "{invoice_read}");
    // The prompt's reads are on the record, as made for it.
    let through: i64 = f.client().query_one("SELECT count(*) FROM sepia.audit WHERE actor_id = 'collector' AND tool = 'read' AND through = 'prompt'", &[]).unwrap().get(0);
    assert_eq!(through, 2);
}

#[test]
fn the_other_prompts_investigate_a_record_and_explain_a_number() {
    let f = Fixture::new();
    let mut e = f.engine();
    let token = f.token("collector", "agent", "internal", &["finance"]);
    let lines = converse(
        &mut e,
        &token,
        &[
            request(1, "prompts/get", json!({ "name": "investigate_record", "arguments": { "object": "sepia://Customer/erp:10095" } })),
            request(2, "prompts/get", json!({ "name": "explain_number", "arguments": { "number": "Invoice/erp:500925#measures.days_overdue" } })),
            request(3, "prompts/get", json!({ "name": "explain_number", "arguments": { "number": "Invoice/erp:500925#values.outstanding" } })),
            request(4, "prompts/get", json!({ "name": "nothing", "arguments": {} })),
            request(5, "prompts/get", json!({ "name": "decide_signal", "arguments": {} })),
        ],
    );
    let investigate = &reply(&lines, 1)["result"];
    assert_eq!(investigate["messages"][1]["content"]["resource"]["uri"], "sepia://Customer/erp:10095", "{investigate}");
    assert!(investigate["messages"][0]["content"]["text"].as_str().unwrap().contains("Change nothing"), "{investigate}");
    let explain = &reply(&lines, 2)["result"];
    let job = explain["messages"][0]["content"]["text"].as_str().unwrap_or_else(|| panic!("{lines:?}"));
    assert!(job.contains("Invoice/erp:500925#measures.days_overdue") && job.contains("orient with type Invoice"), "{job}");
    // A value isn't a measure, and a prompt that isn't there or misses its argument is refused, saying how to fix it.
    for id in [3, 4, 5] {
        assert_eq!(reply(&lines, id)["error"]["code"], -32602, "{lines:?}");
    }
}

/// A person's own token over MCP is a client working for them, often a model, and a model working for a person isn't
/// their eyes (security review, 16). So deciding, settling and closing a flag aren't among their MCP tools, a call to one
/// is refused and on the record as made through MCP, and the run waits for them as it did. The same goes for every
/// other decision that's theirs, and for a call with their token.
#[test]
fn guard_a_persons_client_over_mcp_cant_decide_settle_or_close_a_flag() {
    let f = Fixture::new();
    let mut e = f.engine();
    let agent = f.token("collector", "agent", "internal", &["finance"]);
    let pat_token = f.token("pat", "person", "internal", &["finance"]);
    let pat = e.authenticate(&pat_token).unwrap();
    let signal = f.signal_on(INVOICE);
    let proposed = converse(
        &mut e,
        &agent,
        &[request(1, "tools/call", json!({ "name": "run_action", "arguments": {
            "object": INVOICE, "action": "send_reminder", "params": {}, "key": "mcp-eyes-1",
            "reason": "12,400.00 EUR has been overdue since 2026-10-01 (Invoice/erp:500925#values.outstanding).",
        } }))],
    );
    let ran = tool_result(&proposed, 1);
    assert_eq!(ran["state"], "waiting", "{ran}");
    let run = ran["run"].as_i64().unwrap();

    let lines = converse(
        &mut e,
        &pat_token,
        &[
            request(1, "tools/list", json!({})),
            request(2, "tools/call", json!({ "name": "decide", "arguments": { "id": run, "decision": "approve" } })),
            request(3, "tools/call", json!({ "name": "decide_batch", "arguments": { "key": "any", "decision": "approve" } })),
            request(4, "tools/call", json!({ "name": "settle", "arguments": { "id": run, "outcome": "done" } })),
            request(5, "tools/call", json!({ "name": "close_flag", "arguments": { "id": signal, "reason": "Paid." } })),
            request(6, "tools/call", json!({ "name": "decisions", "arguments": {} })),
        ],
    );
    let listed: Vec<String> = reply(&lines, 1)["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap().to_string()).collect();
    for eyes in ["decide", "decide_batch", "settle", "close_flag"] {
        assert!(!listed.contains(&eyes.to_string()), "{eyes} is among a person's MCP tools: {listed:?}");
    }
    assert!(listed.contains(&"decisions".to_string()), "a person's own reads are still theirs over MCP: {listed:?}");
    for id in [2, 3, 4, 5] {
        assert_eq!(tool_result(&lines, id)["error"], "not_over_mcp", "{}", reply(&lines, id));
    }
    // Reading their queue still works, and the run is still waiting for a person.
    assert!(tool_result(&lines, 6)["kinds"].is_object(), "{}", reply(&lines, 6));
    assert_eq!(e.call(&pat, "proposal", &json!({ "id": run }))["state"], "waiting");
    let open: i64 = f.client().query_one("SELECT count(*) FROM sepia.flags WHERE id = $1 AND closed_at IS NULL", &[&signal]).unwrap().get(0);
    assert_eq!(open, 1);
    // Each refusal is on the record as pat's, through MCP.
    let refused: i64 = f
        .client()
        .query_one("SELECT count(*) FROM sepia.audit WHERE actor_id = 'pat' AND through = 'mcp' AND outcome = 'refused' AND tool IN ('decide', 'decide_batch', 'settle', 'close_flag')", &[])
        .unwrap()
        .get(0);
    assert_eq!(refused, 4);
    // What else is theirs to decide or to undo: facts, mentions, matches and duplicates, stopping a run, and what
    // leaves the firm or lets others in.
    let theirs = ["decide_facts", "decide_mention", "decide_match", "decide_duplicate", "undo_merge", "stop_run", "send_for_signing", "revoke_public_link", "set_public_form"];
    let calls: Vec<Value> = theirs.iter().enumerate().map(|(n, tool)| request(n as i64 + 1, "tools/call", json!({ "name": tool, "arguments": { "id": run, "run": run } }))).collect();
    let lines = converse(&mut e, &pat_token, &calls);
    for (n, tool) in theirs.iter().enumerate() {
        assert!(!listed.contains(&tool.to_string()), "{tool} is among a person's MCP tools: {listed:?}");
        assert_eq!(tool_result(&lines, n as i64 + 1)["error"], "not_over_mcp", "{tool}: {lines:?}");
        assert_eq!(e.call_through(&pat, "api", tool, &json!({ "id": run, "run": run }))["error"], "not_over_api", "{tool}");
    }
    assert_eq!(e.call(&pat, "proposal", &json!({ "id": run }))["state"], "waiting");
    // In Sepia, as themselves, they decide.
    let decided = e.call(&pat, "decide", &json!({ "id": run, "decision": "decline", "note": "Not yet." }));
    assert!(decided.get("error").is_none(), "{decided}");
}
