//! The typed SDK: `sepia-engine sdk` and `GET /api/sdk` write a TypeScript or Python client from
//! the model, which calls Sepia's guarded tools with an actor's token.
//!
//! - The clients for two samples, crm and maritime, are kept as snapshots, and each compiles: `tsc --noEmit` for the
//!   TypeScript and `py_compile` for the Python. Run with `SEPIA_SDK_SNAPSHOTS=update` to accept a change to them.
//! - Made over HTTP, a client names only what the caller may read and run, and only someone who looks after the
//!   model gets one. Against real Postgres: needs `docker compose up` in `deploy/`.
//! - Both clients, run against a live engine with an agent's token, read only what the agent may read, run its action,
//!   and every call they make is on the audit log.
//!
//! Tickets are internal, and payroll is confidential and in finance. A ticket's freight cost, its link to a payslip,
//! and its action's override code are confidential too. `bea` is internal and looks after the model, `lena` is
//! internal and doesn't, and `fred` is cleared for everything.

use crate::store;
use postgres::{Client, NoTls};
use sepia_engine::live::Live;
use sepia_engine::sdk::{self, Lang};
use sepia_engine::{actors, live};
use sepia_http::http;
use sepia_ontology::{Compiled, Inputs, compile_full};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

const MODEL: &str = r#"
language: "0.1"
levels: [public, internal, confidential, restricted]
compartments: [finance]
object_types:
  Ticket:
    meaning: "A request someone raised."
    title: number
    properties:
      number: { type: string, required: true, meaning: "Its number." }
      status: { type: enum, values: [open, closed], meaning: "Whether it's still open." }
      note: { type: string, meaning: "A note, owned by Sepia." }
      freight_cost: { type: money, meaning: "What shipping it cost." }
    links:
      payslip: { to: Payroll, cardinality: one, inverse: tickets, meaning: "The payslip it's about." }
    actions:
      note_it:
        meaning: "Note something about this ticket."
        use_when: "Someone has looked at it."
        context: [number]
        params:
          note: { type: string, meaning: "The note." }
          override_code: { type: string, required: false, meaning: "A code that lets it through.", security: { level: confidential } }
        effects:
          - set: { note: params.note }
        undo: irreversible
    security:
      read: { level: internal }
      properties:
        freight_cost: { level: confidential }
      actions:
        note_it: { run: { level: internal }, eyes: 0 }
  Payroll:
    meaning: "What one person is paid in a month."
    title: number
    properties:
      number: { type: string, required: true, meaning: "Its number." }
      gross_pay: { type: money, meaning: "What they're paid before tax." }
    actions:
      correct_pay:
        meaning: "Correct what someone is paid."
        use_when: "The pay was wrong."
        context: [number]
        params:
          note: { type: string, meaning: "Why." }
        effects:
          - set: { number: params.note }
        undo: irreversible
    security:
      read: { level: confidential, compartments: [finance] }
      actions:
        correct_pay: { run: { level: confidential, compartments: [finance] }, eyes: 0 }
"#;

const DATA: &str = r#"
INSERT INTO sepia.model_versions (version, language, model) VALUES ('{version}', '0.1', '{}');
INSERT INTO sepia.syncs (version) VALUES ('{version}');
INSERT INTO objects."Ticket" (_id, _level, _first_sync, _last_change, number, status) VALUES ('T1', 1, 1, 1, 'TK-1', 'open');
INSERT INTO objects."Payroll" (_id, _level, _first_sync, _last_change, number) VALUES ('P1', 2, 1, 1, 'PAY-7781');
INSERT INTO sepia.roles (id, name, spaces) VALUES ('modeller', 'Modeller', '{build}');
"#;

/// What only someone cleared for confidential may see named: the hidden type, its values and action, and the hidden
/// parts of the readable one.
const ABOVE_INTERNAL: [&str; 7] = ["Payroll", "gross_pay", "correct_pay", "freight_cost", "payslip", "override_code", "tickets"];

const PASSWORD: &str = "a-long-enough-password";
const FROM_SEPIA: &str = "Content-Type: application/json\r\nX-Sepia: 1\r\n";

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

/// A folder of its own for one test's files, emptied first.
fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("sepia-sdk-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Python, as the test scripts run it: `SEPIA_PYTHON`, or `py -3`.
fn python() -> Command {
    let given = std::env::var("SEPIA_PYTHON").unwrap_or_else(|_| if cfg!(windows) { "py -3".to_string() } else { "python3".to_string() });
    let mut words = given.split_whitespace();
    let mut command = Command::new(words.next().expect("SEPIA_PYTHON names a program"));
    command.args(words);
    command
}

/// The TypeScript compiler from the app's own packages.
fn tsc() -> Command {
    let compiler = repo().join("app").join("node_modules").join("typescript").join("bin").join("tsc");
    assert!(compiler.exists(), "TypeScript isn't installed in app/. Run `npm ci --offline` in app/ first.");
    let mut command = Command::new("node");
    command.arg(compiler);
    command
}

fn ran(command: &mut Command, what: &str) -> String {
    let output = command.output().unwrap_or_else(|e| panic!("{what} couldn't start: {e}"));
    let said = format!("{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    assert!(output.status.success(), "{what} failed:\n{said}");
    said
}

fn compiles(lang: Lang, file: &Path) {
    match lang {
        Lang::Ts => ran(tsc().args(["--noEmit", "--strict", "--target", "es2020", "--lib", "es2020,dom", "--module", "es2020"]).arg(file), &format!("tsc on {}", file.display())),
        Lang::Py => ran(python().args(["-m", "py_compile"]).arg(file), &format!("py_compile on {}", file.display())),
    };
}

#[test]
fn the_clients_for_two_samples_match_their_snapshots_and_compile() {
    let update = std::env::var("SEPIA_SDK_SNAPSHOTS").is_ok_and(|v| v == "update");
    let snapshots = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("snapshots").join("sdk");
    for (sample, dir) in [("crm", "samples/crm"), ("maritime", "samples/maritime/model")] {
        let compiled = live::load(&repo().join(dir)).unwrap();
        let shape = sdk::whole_model(&compiled);
        let out = scratch(sample);
        for lang in [Lang::Ts, Lang::Py] {
            let source = sdk::generate(&shape, lang);
            // Nothing in it depends on when or where it was made, so it's the same every time.
            assert_eq!(source, sdk::generate(&sdk::whole_model(&compiled), lang), "the {sample} client changed between two runs");
            let kept = snapshots.join(format!("{sample}.{}", lang.code()));
            if update {
                std::fs::create_dir_all(&snapshots).unwrap();
                std::fs::write(&kept, &source).unwrap();
            } else {
                let before = std::fs::read_to_string(&kept).unwrap_or_default().replace("\r\n", "\n");
                assert!(
                    before == source,
                    "The {sample} client in {} isn't what's made now. If the change is meant, run this test with SEPIA_SDK_SNAPSHOTS=update and commit the snapshot.",
                    lang.code()
                );
            }
            let file = sdk::write(&out, lang, &source).unwrap();
            compiles(lang, &file);
        }
        let _ = std::fs::remove_dir_all(&out);
    }
}

#[test]
fn a_client_names_every_part_of_the_model_with_its_type() {
    let compiled = compiled();
    let shape = sdk::whole_model(&compiled);
    let ts = sdk::generate(&shape, Lang::Ts);
    for expected in [
        "export interface Ticket {",
        "  number: string;",
        "export type TicketStatus = \"open\" | \"closed\";",
        "  status?: TicketStatus;",
        "  freight_cost?: SepiaMoney;",
        "  readonly payslip?: SepiaRef;",
        "export interface TicketLinks {\n  payslip: \"Payroll\";\n}",
        "export type TicketMetric = \"count\";",
        "export interface TicketNoteItParams {",
        "  override_code?: string;",
        "  note_it(id: string, params: TicketNoteItParams, options: SepiaActOptions): Promise<SepiaRun> {",
        "export interface Payroll {",
        "  readonly tickets?: SepiaList<SepiaRef>;",
    ] {
        assert!(ts.contains(expected), "the TypeScript client has no `{expected}`:\n{ts}");
    }
    let py = sdk::generate(&shape, Lang::Py);
    for expected in [
        "class Ticket:",
        "TicketStatus = Literal[\"open\", \"closed\"]",
        "    status: Optional[TicketStatus] = None",
        "    freight_cost: Optional[Money] = None",
        "class TicketNoteItParams:",
        "    note: str\n",
        "    override_code: Optional[str] = None",
        "    def note_it(self, id: str, params: Union[TicketNoteItParams, Dict[str, Any]], *, reason: str, key: str",
        "    def linked(self, id: str, link: Literal[\"payslip\"], filter: Optional[str] = None, limit: Optional[int] = None, offset: Optional[int] = None) -> Page[Payroll]:",
    ] {
        assert!(py.contains(expected), "the Python client has no `{expected}`:\n{py}");
    }
}

fn compiled() -> Compiled {
    let inputs = Inputs { ontology: MODEL.to_string(), bindings: None, connectors: Vec::new() };
    compile_full(&inputs).unwrap_or_else(|outcome| panic!("the test model doesn't compile: {:#?}", outcome.errors))
}

struct Served {
    compiled: &'static Compiled,
    name: String,
    dsn: String,
    port: u16,
    stop: &'static AtomicBool,
}

impl Served {
    fn start() -> Self {
        let compiled = compiled();
        let (name, dsn) = store::seeded("sdk", &compiled.ontology, &DATA.replace("{version}", &compiled.version));
        let live: &'static Live = Box::leak(Box::new(Live::new(None, self::compiled())));
        let compiled: &'static Compiled = Box::leak(Box::new(compiled));
        let server: &'static tiny_http::Server = Box::leak(Box::new(tiny_http::Server::http("127.0.0.1:0").unwrap()));
        let port = server.server_addr().to_ip().unwrap().port();
        let stop: &'static AtomicBool = Box::leak(Box::new(AtomicBool::new(false)));
        let served = dsn.clone();
        std::thread::spawn(move || {
            http::serve_until(server, live, &served, 2, &http::App { dir: None, secure_cookie: false, worker: None, forwarded_for: false }, stop);
        });
        Self { compiled, name, dsn, port, stop }
    }

    fn client(&self) -> Client {
        Client::connect(&self.dsn, NoTls).unwrap()
    }

    /// Adds a person with a password, and a role if they have one, and signs them in, giving their cookie.
    fn person(&self, name: &str, level: &str, compartments: &[&str], role: Option<&str>) -> String {
        let compartments: Vec<String> = compartments.iter().map(|c| c.to_string()).collect();
        actors::add(&mut self.client(), &self.compiled.ontology, name, "person", level, &compartments, None).unwrap();
        actors::set_password(&mut self.client(), name, PASSWORD).unwrap();
        if let Some(role) = role {
            self.client().execute("UPDATE sepia.actors SET role = $1 WHERE id = $2", &[&role, &name]).unwrap();
        }
        let (status, head, body) = request(self.port, "POST", "/api/sign-in", FROM_SEPIA, &json!({ "name": name, "password": PASSWORD }).to_string());
        assert_eq!(status, 200, "{body}");
        let line = head.lines().find(|l| l.to_lowercase().starts_with("set-cookie: sepia_login=")).unwrap_or_else(|| panic!("no login cookie in {head}"));
        format!("Cookie: {}\r\n", line["set-cookie: ".len()..].split(';').next().unwrap())
    }

    /// The client someone downloads, and how it was answered.
    fn sdk(&self, who: &str, lang: &str) -> (u16, String, String) {
        request(self.port, "GET", &format!("/api/sdk?lang={lang}"), who, "")
    }

    fn audit(&self, actor: &str) -> Vec<(String, String, Option<String>, Value)> {
        self.client()
            .query("SELECT tool, outcome, through, args FROM sepia.audit WHERE actor_id = $1 ORDER BY id", &[&actor])
            .unwrap()
            .iter()
            .map(|r| (r.get(0), r.get(1), r.get(2), r.get(3)))
            .collect()
    }
}

impl Drop for Served {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        store::drop(&self.name);
    }
}

fn request(port: u16, method: &str, path: &str, headers: &str, body: &str) -> (u16, String, String) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    write!(stream, "{method} {path} HTTP/1.0\r\n{headers}Content-Length: {}\r\n\r\n{body}", body.len()).unwrap();
    let mut reply = String::new();
    stream.read_to_string(&mut reply).unwrap();
    let status = reply.split_whitespace().nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
    let (head, rest) = reply.split_once("\r\n\r\n").unwrap_or((&reply, ""));
    (status, head.to_string(), rest.to_string())
}

#[test]
fn a_client_made_over_http_never_names_what_the_caller_cant_read() {
    let served = Served::start();
    let bea = served.person("bea", "internal", &[], Some("modeller"));
    let fred = served.person("fred", "restricted", &["finance"], None);
    let lena = served.person("lena", "internal", &[], None);
    for lang in ["ts", "py"] {
        let (status, head, source) = served.sdk(&bea, lang);
        assert_eq!(status, 200, "{source}");
        assert!(head.contains(&format!("filename=\"sepia_client.{lang}\"")), "{head}");
        assert!(source.contains("Ticket") && source.contains("note_it") && source.contains("TicketStatus"), "bea's client should name what she may read:\n{source}");
        assert!(source.contains("It names only what bea at internal may read and run."), "{source}");
        for hidden in ABOVE_INTERNAL {
            assert!(!source.contains(hidden), "bea's {lang} client names `{hidden}`, which she may not read:\n{source}");
        }
        // Someone cleared for everything is given everything, so what's left out for bea is left out by her clearance.
        let (status, _, everything) = served.sdk(&fred, lang);
        assert_eq!(status, 200, "{everything}");
        for named in ABOVE_INTERNAL {
            assert!(everything.contains(named), "fred's {lang} client should name `{named}`");
        }
    }
    // Only someone who looks after the model gets one, and asking for a language there isn't is refused.
    let (status, _, refused) = served.sdk(&lena, "ts");
    assert_eq!(status, 403, "{refused}");
    assert_eq!(serde_json::from_str::<Value>(&refused).unwrap()["error"], "not_a_model_manager");
    assert!(!refused.contains("Ticket"), "{refused}");
    let (status, _, unknown) = served.sdk(&bea, "cobol");
    assert_eq!(status, 400, "{unknown}");
    // Every one is on the audit log as the `sdk` tool, refused or not.
    let sdk_lines = |who: &str| served.audit(who).into_iter().filter(|(tool, ..)| tool == "sdk").map(|(_, outcome, _, args)| (outcome, args["lang"].as_str().unwrap_or_default().to_string())).collect::<Vec<_>>();
    assert_eq!(sdk_lines("bea"), vec![("ok".to_string(), "ts".to_string()), ("ok".to_string(), "py".to_string()), ("refused".to_string(), "cobol".to_string())]);
    assert_eq!(sdk_lines("lena"), vec![("refused".to_string(), "ts".to_string())]);
}

#[test]
fn both_clients_read_and_act_through_the_guard_and_onto_the_audit_log() {
    let served = Served::start();
    let bea = served.person("bea", "internal", &[], Some("modeller"));
    let token = actors::add(&mut served.client(), &served.compiled.ontology, "bot", "agent", "internal", &[], None).unwrap();
    let base = format!("http://127.0.0.1:{}", served.port);
    let dir = scratch("live");
    for lang in ["ts", "py"] {
        let (status, _, source) = served.sdk(&bea, lang);
        assert_eq!(status, 200, "{source}");
        std::fs::write(dir.join(format!("sepia_client.{lang}")), source).unwrap();
    }

    // Python, with the agent's token.
    let script = dir.join("run.py");
    std::fs::write(
        &script,
        r#"import json, sys
sys.path.insert(0, sys.argv[1])
from sepia_client import SepiaClient, SepiaError, TicketNoteItParams
client = SepiaClient(sys.argv[2], sys.argv[3])
out = {}
page = client.Ticket.find()
out["total"] = page.total
out["number"] = page.records[0].fields.number
out["status"] = page.records[0].fields.status
out["read"] = sorted(client.Ticket.get("T1", parts=["identity"]).keys())
out["count"] = client.Ticket.measure("count")["value"]
try:
    client.call("query", {"type": "Payroll"})
    out["payroll"] = "read"
except SepiaError as refused:
    out["payroll"] = refused.code
run = client.Ticket.note_it("T1", TicketNoteItParams(note="checked"), reason="The SDK's test checks the ticket.", key="sdk-py")
out["run"] = run.get("state")
print(json.dumps(out))
"#,
    )
    .unwrap();
    let said = ran(python().arg(&script).arg(&dir).arg(&base).arg(&token), "the Python client");
    let py: Value = serde_json::from_str(said.trim().lines().last().unwrap_or_default()).unwrap_or_else(|_| panic!("the Python client said {said}"));
    assert_eq!(py["total"], 1, "{py}");
    assert_eq!(py["number"], "TK-1", "{py}");
    assert_eq!(py["status"], "open", "{py}");
    assert!(py["read"].as_array().is_some_and(|parts| parts.iter().any(|p| p == "identity")), "{py}");
    assert_eq!(py["count"], 1, "{py}");
    assert_ne!(py["payroll"], "read", "the agent read payroll: {py}");
    assert_eq!(py["run"], "done", "{py}");

    // TypeScript, compiled and run with node, with the same token.
    std::fs::write(
        dir.join("run.ts"),
        format!(
            r#"import {{ SepiaClient, SepiaError }} from "./sepia_client";

async function main(): Promise<void> {{
  const client = new SepiaClient({{ baseUrl: {base:?}, token: {token:?} }});
  const out: {{ [key: string]: unknown }} = {{}};
  const page = await client.Ticket.find({{ filter: "status == 'open'" }});
  out.total = page.total;
  out.number = page.records[0]?.fields.number;
  out.count = (await client.Ticket.measure("count")).value;
  try {{
    await client.call("query", {{ type: "Payroll" }});
    out.payroll = "read";
  }} catch (refused) {{
    out.payroll = refused instanceof SepiaError ? refused.code : String(refused);
  }}
  const run = await client.Ticket.note_it("T1", {{ note: "checked again" }}, {{ reason: "The SDK's test checks the ticket again.", key: "sdk-ts" }});
  out.run = run.state;
  console.log(JSON.stringify(out));
}}

main().catch((failed) => console.log(JSON.stringify({{ failed: String(failed) }})));
"#
        ),
    )
    .unwrap();
    let out = dir.join("out");
    ran(tsc().args(["--strict", "--target", "es2020", "--lib", "es2020,dom", "--module", "commonjs", "--outDir"]).arg(&out).arg(dir.join("run.ts")), "tsc on the TypeScript client");
    let said = ran(Command::new("node").arg(out.join("run.js")), "the TypeScript client");
    let ts: Value = serde_json::from_str(said.trim().lines().last().unwrap_or_default()).unwrap_or_else(|_| panic!("the TypeScript client said {said}"));
    assert_eq!(ts["total"], 1, "{ts}");
    assert_eq!(ts["number"], "TK-1", "{ts}");
    assert_eq!(ts["count"], 1, "{ts}");
    assert_ne!(ts["payroll"], "read", "the agent read payroll: {ts}");
    assert_eq!(ts["run"], "done", "{ts}");
    let _ = std::fs::remove_dir_all(&dir);

    // Both actions happened, as the agent.
    let note: Option<String> = served.client().query_one(r#"SELECT note FROM objects."Ticket" WHERE _id = 'T1'"#, &[]).unwrap().get(0);
    assert_eq!(note.as_deref(), Some("checked again"));
    // And every call either client made is on the audit log as the agent, through the API, the refused one too.
    let lines = served.audit("bot");
    for tool in ["query", "read", "metric", "run_action"] {
        assert!(lines.iter().any(|(t, outcome, through, _)| t == tool && outcome == "ok" && through.as_deref() == Some("api")), "no {tool} on the record: {lines:?}");
    }
    let refused: Vec<_> = lines.iter().filter(|(t, _, _, args)| t == "query" && args["type"] == "Payroll").collect();
    assert_eq!(refused.len(), 2, "{lines:?}");
    assert!(refused.iter().all(|(_, outcome, through, _)| outcome == "refused" && through.as_deref() == Some("api")), "{refused:?}");
    assert_eq!(lines.iter().filter(|(t, outcome, ..)| t == "run_action" && outcome == "ok").count(), 2, "{lines:?}");
}
