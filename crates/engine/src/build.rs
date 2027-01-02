//! Build as tools, for Build's screens, Ask and an AI over MCP with a person's token. An AI drafts; publishing, pinning
//! a private host and reviewing a pack's writes are a person's own, signed in. No login passes through a tool:
//! `start_connect` makes a link that works once, for 15 minutes, where a person types it. What the tools answer is the
//! model's names and Sepia's state, never a source's values.

use crate::actors::{self, Actor};
use crate::connectors::{self, System};
use crate::engine::Engine;
use crate::manager;
use sepia_gateway::sealed::{self, Key};
use serde_json::{Value, json};

/// Every Build tool, in the order they're listed.
pub const TOOLS: [&str; 28] = [
    "build_status",
    "list_packs",
    "pack_reference",
    "save_pack",
    "test_pack",
    "install_pack",
    "edit_pack",
    "list_connectors",
    "start_connect",
    "probe_source",
    "draft_types",
    "list_changes",
    "publish_change",
    "pin_private_host",
    "review_pack_writes",
    "managed_services",
    "turn_on_storage",
    "backup_status",
    "add_backup_destination",
    "back_up_now",
    "check_restore",
    "set_backup_retention",
    "mail_server_status",
    "check_mail_dns",
    "test_mail_server",
    "set_shared_mailbox",
    "turn_on_mail_server",
    "set_mail_sending",
];

/// What only a person does, signed in as themselves: each publishes, opens a host or writes to another system. An AI
/// isn't shown them, and is refused if it calls one anyway.
pub const PEOPLE_ONLY: [&str; 9] = ["publish_change", "pin_private_host", "review_pack_writes", "turn_on_storage", "back_up_now", "check_restore", "set_backup_retention", "turn_on_mail_server", "set_mail_sending"];

/// How long a sealing link works, in minutes.
const SEAL_MINUTES: i32 = 15;

/// Where a sealing link opens, before its token.
pub const SEAL_PATH: &str = "/build/data/seal/";

/// Whether a tool is one of Build's.
pub fn is_tool(name: &str) -> bool {
    TOOLS.contains(&name)
}

fn no(code: &str, message: impl Into<String>, fix: impl Into<String>) -> Value {
    json!({ "error": code, "message": message.into(), "fix": fix.into() })
}

fn schema(properties: Value, required: &[&str]) -> Value {
    json!({ "type": "object", "properties": properties, "required": required, "additionalProperties": false })
}

/// The Build tools an AI is shown: every one but those only a person does.
pub fn definitions() -> Vec<Value> {
    all_definitions().into_iter().filter(|d| d["name"].as_str().is_some_and(|n| !PEOPLE_ONLY.contains(&n))).collect()
}

/// Every Build tool's definition, as MCP lists a tool: `name`, `description` and `inputSchema`.
fn all_definitions() -> Vec<Value> {
    let tool = |name: &str, description: &str, input: Value| json!({ "name": name, "description": description, "inputSchema": input });
    vec![
        tool(
            "build_status",
            "Where Build stands: the live model's version, the apps installed, each source with its connector and whether its login is given, the changes waiting, and the sealing links you asked for, each waiting, sealed, expired or cancelled. Start here, and come back to it after a person has opened a link.",
            schema(json!({}), &[]),
        ),
        tool(
            "list_packs",
            "Every pack Sepia has, built in or saved by a workspace or an AI: what each adds, the capabilities it needs (such as mailbox or blob_store) and the systems that meet them, which of the model's types its types could join, whether it's installed, and any writes to other systems still waiting for a person's review.",
            schema(json!({}), &[]),
        ),
        tool(
            "pack_reference",
            "How to write a pack: a guide, a small example that works, and the names of the language's sections. Read it before you write one. With `section`, that part of the language, such as `Functions` or `The logic language`.",
            schema(json!({ "section": { "type": "string", "description": "One of the language's sections, by its title." } }), &[]),
        ),
        tool(
            "save_pack",
            "Saves a pack you wrote, as pack_reference says to write one, checked as installing it would be, without installing it. A pack is its files by path: ontology.yaml and app.yaml, and if it has them bindings.yaml, transforms.yaml, connectors/<system>.yaml and templates/<file>. A connector profile may hold no host or secret, and each write to another system it brings waits for a person's review. Says what's wrong, file by file, if it doesn't pass. Call test_pack next.",
            schema(
                json!({
                    "id": { "type": "string", "description": "The pack's id: lowercase letters, digits and underscores, starting with a letter." },
                    "files": { "type": "object", "description": "The pack's files, each path to its text.", "additionalProperties": { "type": "string" } },
                    "joins": { "type": "object", "description": "How each of its types joins the model, as install_pack takes it, to check against." },
                }),
                &["id", "files"],
            ),
        ),
        tool(
            "test_pack",
            "Tries a saved pack on real records before anyone installs it, in a throwaway copy: reads its types from their sources, works out each formula, rule and screen and times it. Warns about what's slow, empty, the same for every record, or reads a column that isn't there. Answers with counts and times, never values, and changes nothing. Takes up to a minute.",
            schema(
                json!({
                    "app": { "type": "string", "description": "The id of a pack saved with save_pack." },
                    "joins": { "type": "object", "description": "How each of its types joins the model, as install_pack takes it." },
                }),
                &["app"],
            ),
        ),
        tool(
            "install_pack",
            "Drafts installing a pack as a change to the live model, or updating it to its newer version if it's installed, for a person to review and publish in Build's Changes. It never publishes. An update keeps what was changed here since. `joins` says how each of the pack's types joins the model, such as { \"Client\": { \"link\": \"Customer\" } }; leave it out to add every type as it is.",
            schema(json!({ "app": { "type": "string", "description": "The pack's id, from list_packs." }, "joins": { "type": "object" } }), &["app"]),
        ),
        tool(
            "edit_pack",
            "Changes a pack. With `views` or `app_yaml`, an installed app's tabs, drafted as a change for a person to publish. With `files`, a pack you or the workspace wrote, saved again and checked; call install_pack to bring the installed app up to date.",
            schema(
                json!({
                    "app": { "type": "string", "description": "The pack's id." },
                    "views": { "type": "object", "description": "What the app's tabs become: its name, icon and entries, as list_packs shows them." },
                    "app_yaml": { "type": "string", "description": "The app's app.yaml, as text, instead of `views`." },
                    "files": { "type": "object", "additionalProperties": { "type": "string" } },
                }),
                &["app"],
            ),
        ),
        tool(
            "list_connectors",
            "The systems Sepia can connect, from its connector registry: each one's connector, the source it starts as, the app it signs in for, the capabilities it meets, the names of its login's fields (never a value), and the only hosts its login goes to.",
            schema(
                json!({
                    "capability": { "type": "string", "description": "Only systems that meet this capability, such as mailbox or blob_store." },
                    "kind": { "type": "string", "description": "Only systems of this kind: crm, billing, finance, erp, lake, db, files, mail or services." },
                }),
                &[],
            ),
        ),
        tool(
            "start_connect",
            "Starts connecting a system. It never takes a login: it gives back a sealing link, which a person who may manage sources opens signed in to Sepia and types the login into, so you never see it. The link names the system and the hosts the login goes to, works once and lasts 15 minutes. Give the person the link, then check build_status until it's sealed, and probe_source.",
            schema(
                json!({
                    "system": { "type": "string", "description": "The system's id, from list_connectors, such as gmail, stripe or postgres." },
                    "source": { "type": "string", "description": "The source's name, if not the one the system starts as." },
                }),
                &["system"],
            ),
        ),
        tool(
            "probe_source",
            "Checks a source with its login, step by step (reach, TLS, sign-in, read), and says which step failed and how to fix it, in Sepia's own words. It never says what the source holds, only how much.",
            schema(json!({ "source": { "type": "string" } }), &["source"]),
        ),
        tool(
            "draft_types",
            "Has Sepia read connected sources and draft the types, links and rules they hold, as a change for a person to review and publish. It never publishes. `goal` is what the person wants to get done, in their own words. Takes a few minutes: follow it with list_changes, which names the types once they're drafted.",
            schema(
                json!({
                    "sources": { "type": "array", "items": { "type": "string" }, "description": "The sources to read, by their names in build_status, each with its login given." },
                    "goal": { "type": "string", "description": "What the person wants to get done, such as: see which invoices are late and who to call." },
                }),
                &["sources", "goal"],
            ),
        ),
        tool(
            "list_changes",
            "The changes to the model waiting in Build's Changes, each with the link a person opens it by, the types it adds or changes, its parts and how many are reviewed, who started it and with which AI, and writes to other systems it brings that wait for a person; and the published versions.",
            schema(json!({}), &[]),
        ),
        tool(
            "publish_change",
            "Publishes a change. Only a person signed in to Sepia does this, never an AI working for them.",
            schema(json!({ "change": { "type": "string" } }), &["change"]),
        ),
        tool(
            "pin_private_host",
            "Pins one private host and port for a source, such as a NAS on Tailscale, so it's reached in production. Only a person signed in to Sepia does this.",
            schema(json!({ "source": { "type": "string" }, "host": { "type": ["string", "null"] }, "port": { "type": "integer" } }), &["source", "host"]),
        ),
        tool(
            "review_pack_writes",
            "Reviews writes to other systems a pack brings, each written system.operation. Only a person signed in to Sepia does this.",
            schema(json!({ "app": { "type": "string" }, "operations": { "type": "array", "items": { "type": "string" } } }), &["app", "operations"]),
        ),
        tool(
            "managed_services",
            "The services Sepia can run beside itself on this server, such as file storage (Garage, meeting blob_store and backup_store), whether each answers, and what's been made in it, with how much is used. A person turns one on in Build's Systems.",
            schema(json!({}), &[]),
        ),
        tool(
            "turn_on_storage",
            "Turns on file storage on this server, with up to `gigabytes` of the disk. Only a person signed in to Sepia does this.",
            schema(json!({ "gigabytes": { "type": "integer" } }), &[]),
        ),
        tool(
            "backup_status",
            "Where Backups stands: whether the recovery key is made (only its public half is ever on the server), whether backups have started, what's kept, the last backups with where each went and its restore check, the destinations, and when the next backup and check are. Never a login or a key.",
            schema(json!({}), &[]),
        ),
        tool(
            "add_backup_destination",
            "Starts adding a place backups go: `kind` is s3 (Amazon S3, Cloudflare R2, Backblaze B2 or another S3-compatible bucket), sftp (a NAS or server), storagebox (a Hetzner Storage Box) or webdav. It never takes a login: it gives back a sealing link for a person who may manage sources to type the login into, where it's checked by reaching it, signing in, writing, reading and deleting a test file. A NAS on a private network also needs its host pinned by a person. `here` gives Backups a bucket of its own in the file storage on this server, with no login and no link, once a person has turned that storage on.",
            schema(json!({ "kind": { "type": "string", "enum": ["s3", "sftp", "storagebox", "webdav", "here"] } }), &["kind"]),
        ),
        tool("back_up_now", "Makes a backup now. Only a person signed in to Sepia does this.", schema(json!({}), &[])),
        tool("check_restore", "Restores the newest backup into a scratch database and checks every table. Only a person signed in to Sepia does this.", schema(json!({}), &[])),
        tool(
            "set_backup_retention",
            "Changes how many daily, weekly and monthly backups are kept, or starts the nightly backups. Only a person signed in to Sepia does this.",
            schema(json!({ "daily": { "type": "integer" }, "weekly": { "type": "integer" }, "monthly": { "type": "integer" }, "start": { "type": "boolean" } }), &[]),
        ),
        tool(
            "mail_server_status",
            "Where the mail server Sepia runs stands: whether it's on, the firm's domain, whether mail goes out directly or through a relay (by name, never its key), every mailbox with its level and readers, and what's left to set up.",
            schema(json!({}), &[]),
        ),
        tool(
            "check_mail_dns",
            "Looks up each DNS record the firm's mail needs, now: MX, SPF, DKIM, DMARC, the server's A record and reverse DNS, autoconfig and the relay's own. Each is found, not yet there or wrong, with the fix naming the record. Also whether port 25 is open, the blocklist, and whether a relay is suggested.",
            schema(json!({}), &[]),
        ),
        tool(
            "test_mail_server",
            "Tests the whole mail setup step by step without sending anything: the server answers, every record is found, mail can go out, and every person's mailbox is there.",
            schema(json!({}), &[]),
        ),
        tool(
            "set_shared_mailbox",
            "Adds a shared mailbox at the firm's domain, such as info@ or billing@, at a level, read by the people whose role is among `roles` (or everyone cleared for its level when it names none). Its threads take its level. Changing an existing one's readers or level is only for a person signed in to Sepia.",
            schema(
                json!({ "address": { "type": "string" }, "level": { "type": "string" }, "roles": { "type": "array", "items": { "type": "string" } } }),
                &["address", "level"],
            ),
        ),
        tool(
            "turn_on_mail_server",
            "Turns on the mail server Sepia runs, for the firm's domain, with a DKIM key made for it. Only a person signed in to Sepia does this.",
            schema(json!({ "domain": { "type": "string" }, "ip": { "type": "string" }, "from": { "type": "string" } }), &["domain"]),
        ),
        tool(
            "set_mail_sending",
            "Chooses how mail goes out: directly, or through a relay whose key a person typed in Sepia. Only a person signed in to Sepia does this.",
            schema(json!({ "relay": { "type": ["string", "null"] } }), &["relay"]),
        ),
    ]
}

/// What Ask is told when it's scoped to Build, after the copilot's own prompt.
pub const ASK_PROMPT: &str = "You're working in Build, for the person asking, with Build's tools: build_status, list_packs, pack_reference, save_pack, test_pack, install_pack, edit_pack, list_connectors, start_connect, probe_source, list_changes, managed_services, backup_status, add_backup_destination, mail_server_status, check_mail_dns, test_mail_server and set_shared_mailbox. They're the same tools any AI uses over MCP, and you act as the person. You draft; the person decides. You never publish a change, pin a private host, review a write to another system, turn on storage on this server, back up, check a restore or change what backups keep: say the person does that on Sepia's screens. You may read where the mail server stands, check its DNS and add a shared mailbox, but turning the mail server on, choosing how its mail goes out and changing who reads a mailbox are the person's, in Build's Apps, under Systems. You never see or ask for a login: when a system needs one, call start_connect and tell the person to open its link, then stop and wait for them to say it's done. When they have, check build_status and probe_source, draft the install with install_pack, and say it's ready for their review in Changes. Keep your answer short, and leave numbers and change names out of it: the calls you made are shown beside it.";

/// The guide to writing a pack with its example, or one section of the language.
fn pack_reference(args: &Value) -> Value {
    use sepia_schema::apps::reference::{EXAMPLE, GUIDE, section, sections};
    match args["section"].as_str().filter(|s| !s.trim().is_empty()) {
        None => json!({ "guide": GUIDE, "example": EXAMPLE.iter().map(|(path, text)| (path.to_string(), json!(text))).collect::<serde_json::Map<_, _>>(), "sections": sections() }),
        Some(title) => match section(title) {
            Some(text) => json!({ "section": title, "text": text }),
            None => no("no_such_section", format!("The language has no section called `{title}`."), format!("Use one of: {}.", sections().join(", "))),
        },
    }
}

/// Who a Build tool runs as. A person on Sepia's screens, over MCP or with a token is themselves. Ask is the person too,
/// since the AI is their hands, but only if its model may receive everything they can read, because Build's state
/// covers the whole model. `None` and a refusal otherwise.
fn person(engine: &mut Engine<'_>, actor: &Actor) -> Result<Actor, Value> {
    if actor.kind != "person" {
        return Err(no(
            "people_only",
            "Build's tools are for people who look after the model, and the AI each works with. An agent works on its own account, so it can't use them.",
            "Ask a person with Build to do it, or to connect their own AI over MCP.",
        ));
    }
    if actor.via.is_none() {
        return Ok(actor.clone());
    }
    let ontology = &engine.compiled.ontology;
    let Ok(now) = actors::current(&mut engine.client, ontology, &actor.id) else {
        return Err(no("not_authorised", "This account can't be used.", "Tell whoever runs Sepia."));
    };
    if actor.clearance.level < now.clearance.level || !now.clearance.compartments.is_subset(&actor.clearance.compartments) {
        return Err(no(
            "model_not_cleared",
            "Build's tools read the whole model, and Ask's model may not receive all of it.",
            "Use Build's own screens, or ask whoever manages Sepia to clear Ask's model for every level and compartment in Build's Agents, under Models.",
        ));
    }
    Ok(now)
}

/// The arguments a tool's line on the audit log keeps: only those it names, so a login or a key an AI sent anyway is
/// never kept, and a pack's files by their paths alone.
fn on_record(tool: &str, args: &Value) -> Value {
    let pick = |keys: &[&str]| {
        let mut out = json!({});
        for key in keys {
            if let Some(v) = args.get(*key).filter(|v| !v.is_null()) {
                out[*key] = v.clone();
            }
        }
        out
    };
    let mut out = match tool {
        "save_pack" => pick(&["id"]),
        "install_pack" | "test_pack" => pick(&["app", "joins"]),
        "pack_reference" => pick(&["section"]),
        "edit_pack" => pick(&["app"]),
        "list_connectors" => pick(&["capability", "kind"]),
        "start_connect" => pick(&["system", "source"]),
        "probe_source" => pick(&["source"]),
        "draft_types" => pick(&["sources", "goal"]),
        "publish_change" => pick(&["change"]),
        "pin_private_host" => pick(&["source", "host", "port"]),
        "review_pack_writes" => pick(&["app", "operations"]),
        "turn_on_storage" => pick(&["gigabytes"]),
        "add_backup_destination" => pick(&["kind"]),
        "set_backup_retention" => pick(&["daily", "weekly", "monthly", "start"]),
        "set_shared_mailbox" => pick(&["address", "level", "roles"]),
        "turn_on_mail_server" => pick(&["domain"]),
        "set_mail_sending" => pick(&["relay"]),
        _ => json!({}),
    };
    if let Some(files) = args["files"].as_object() {
        out["files"] = json!(files.keys().collect::<Vec<_>>());
    }
    if tool == "edit_pack" {
        out["views"] = json!(args.get("views").is_some_and(|v| !v.is_null()) || args.get("app_yaml").is_some_and(|v| !v.is_null()));
    }
    // A field that looks like a login is named as sent, and refused, but its value is never kept.
    let sent: Vec<&String> = args.as_object().into_iter().flatten().map(|(k, _)| k).filter(|k| LOGIN_FIELDS.contains(&k.as_str())).collect();
    if !sent.is_empty() {
        out["refused_fields"] = json!(sent);
    }
    out
}

/// Fields an AI might send a login in, which no Build tool takes.
const LOGIN_FIELDS: [&str; 8] = ["login", "password", "secret", "token", "key", "dsn", "credentials", "access_token"];

/// The hosts a system's login goes to, for the sealing page and `list_connectors`. Empty where the person types the
/// host themselves, such as a database's, which then is the only one.
pub fn hosts(system: &System) -> Vec<&'static str> {
    connectors::fixed_hosts(system.id).to_vec()
}

/// A system on Connect's board that can be connected now, by its id.
fn live_system(id: &str) -> Option<&'static System> {
    connectors::SYSTEMS.iter().find(|s| s.id == id && s.connector.is_some())
}

/// The names of a system's login's fields, never a value: what the sealing page asks for.
fn login_fields(system: &System) -> Value {
    let Some(login) = &system.login else { return json!({}) };
    json!({
        "fields": login.fields.iter().map(|(f, l)| json!({ "name": f, "label": l, "optional": login.optional.contains(f) })).collect::<Vec<_>>(),
        "choice": login.choice.map(|(f, l, options)| json!({ "name": f, "label": l, "options": options.iter().map(|(v, l)| json!({ "value": v, "label": l })).collect::<Vec<_>>() })),
        "secret": login.secret.map(|(f, l)| json!({ "name": f, "label": l })),
    })
}

/// The address people reach Sepia at, if it's set, so a link can be given whole.
fn opens(path: &str) -> String {
    format!("{}{path}", crate::production::public_url().unwrap_or_default())
}

/// What a link says it's in now.
fn link_state(used: bool, cancelled: bool, ended: bool) -> &'static str {
    if used {
        "sealed"
    } else if cancelled {
        "cancelled"
    } else if ended {
        "expired"
    } else {
        "waiting"
    }
}

/// The changes a pack still has writes waiting in: the writes to other systems a workspace's or an AI's pack brings
/// that no person has reviewed yet. None for a built-in pack, or one that isn't there.
pub(crate) fn writes_waiting(engine: &mut Engine<'_>, pack: &str) -> Vec<String> {
    let Some(row) = engine.client.query_opt("SELECT files, reviewed_operations FROM sepia.packs WHERE id = $1 AND origin <> 'builtin'", &[&pack]).ok().flatten() else {
        return Vec::new();
    };
    let files: std::collections::BTreeMap<String, String> = row.get::<_, Value>(0).as_object().into_iter().flatten().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string()))).collect();
    let reviewed: Value = row.get(1);
    let Ok(found) = sepia_schema::apps::pack_from_files(pack, &files) else { return Vec::new() };
    let live = engine.worker.as_ref().and_then(|w| sepia_ontology::read_dir(&w.model_dir).ok());
    let connectors = live.map(|l| l.connectors).unwrap_or_default();
    sepia_schema::apps::new_operations(&found, &connectors).into_iter().filter(|op| reviewed.get(op).is_none()).collect()
}

/// The pack a change installs and the AI that drafted it, as Changes shows them.
pub(crate) fn drafted(engine: &mut Engine<'_>, change: &str) -> (Option<String>, Option<String>) {
    engine
        .client
        .query_opt("SELECT installs_pack, drafted_with FROM sepia.onboardings WHERE name = $1", &[&change])
        .ok()
        .flatten()
        .map(|r| (r.get(0), r.get(1)))
        .unwrap_or((None, None))
}

impl Engine<'_> {
    /// Which AI is calling, as a change it drafts and a link it asks for say: a token's name, Ask, or MCP or the API
    /// when it's a person's own token. `None` on Sepia's own screens.
    fn drafting_with(&self, actor: &Actor) -> Option<String> {
        if let Some(name) = &self.client_name {
            return Some(name.clone());
        }
        if actor.via.is_some() {
            return Some("Ask".to_string());
        }
        match self.through() {
            Some(crate::engine::MCP) => Some("MCP".to_string()),
            Some("api") => Some("API".to_string()),
            _ => None,
        }
    }

    /// Whether the caller is a person signed in to Sepia's own screens, as themselves: not over MCP, a token or Ask.
    fn on_screens(&self, actor: &Actor) -> bool {
        actor.kind == "person" && actor.via.is_none() && self.through().is_none()
    }

    /// Runs one Build tool: checks who's calling, runs it, and puts it on the audit log with only the arguments it
    /// names. What the manager's own steps log, they log as well.
    pub(crate) fn build_tool(&mut self, actor: &Actor, tool: &str, args: &Value) -> Value {
        let recorded = on_record(tool, args);
        let value = self.run_build_tool(actor, tool, args);
        let outcome = if value.get("error").is_some() { "refused" } else { "ok" };
        match self.log_line(actor, tool, &recorded, outcome) {
            Ok(()) => value,
            Err(_) => no("audit_failed", "This call couldn't be logged, so its answer isn't returned.", "Tell whoever runs Sepia."),
        }
    }

    fn run_build_tool(&mut self, actor: &Actor, tool: &str, args: &Value) -> Value {
        if !args.is_object() {
            return no("bad_arguments", "A tool's arguments are a JSON object.", "Send them as an object, as its inputSchema says.");
        }
        let person = match person(self, actor) {
            Ok(person) => person,
            Err(no) => return no,
        };
        if PEOPLE_ONLY.contains(&tool) && !self.on_screens(actor) {
            return no(
                "signed_in_person_only",
                "Publishing a change, pinning a private host, reviewing a write to another system, turning on storage, backing up, checking a restore, changing what backups keep, turning the mail server on and choosing how its mail goes out are for a person signed in to Sepia, never an AI working for them.",
                "Ask the person to do it in Build, signed in as themselves. The person whose AI drafted a change may publish it.",
            );
        }
        if let Some(field) = LOGIN_FIELDS.iter().find(|f| args.get(**f).is_some()) {
            return no(
                "no_logins_here",
                format!("No Build tool takes a login, so `{field}` wasn't used or kept."),
                "Call start_connect for a sealing link, and let the person type the login there.",
            );
        }
        if !manager::may_change(self, &person) {
            return no("not_a_model_manager", "Build's tools are for people who look after the model, which their role says by giving them Build.", "Ask whoever manages Sepia for a role with Build.");
        }
        let Some(worker) = self.worker.clone() else {
            return no("no_worker", "Build's tools need Sepia's worker, which isn't running here.", "Serve Sepia with its worker, as `sepia-engine serve` does by default.");
        };
        let by_ai = !self.on_screens(actor);
        let drafting = self.drafting_with(actor);
        let answer = match tool {
            "build_status" => self.build_status(&person),
            "list_packs" => manager::app_store(self, &person),
            "save_pack" => manager::save_pack(self, &person, &worker, args, if by_ai { "ai" } else { "workspace" }),
            "pack_reference" => pack_reference(args),
            "test_pack" => manager::test_pack(self, &person, &worker, args),
            "install_pack" => {
                let installed = self.installed_apps().unwrap_or_default().iter().any(|a| !args["app"].is_null() && a["app"] == args["app"]);
                let what = if installed { "update_app" } else { "install_app" };
                let mut body = json!({ what: args["app"], "joins": args["joins"] });
                // Installing at once is a person's own one click on the screens, never an AI's.
                if !by_ai && args["publish"] == true {
                    body["publish"] = json!(true);
                }
                manager::start_onboarding(self, &person, &worker, &body)
            }
            "edit_pack" => {
                if args.get("files").is_some_and(|f| !f.is_null()) {
                    let body = json!({ "id": args["app"], "files": args["files"] });
                    manager::save_pack(self, &person, &worker, &body, if by_ai { "ai" } else { "workspace" })
                } else {
                    let mut body = json!({ "app": args["app"], "views": args["views"], "app_yaml": args["app_yaml"] });
                    if !by_ai && args["publish"] == true {
                        body["publish"] = json!(true);
                    }
                    manager::edit_app_views(self, &person, &worker, &body)
                }
            }
            "list_connectors" => list_connectors(args),
            "start_connect" => self.start_connect(&person, args, drafting.as_deref()),
            "probe_source" => self.probe_source(&person, &worker, args),
            "draft_types" => self.draft_types(&person, &worker, args),
            "list_changes" => self.list_changes(&person),
            "publish_change" => self.publish_change(&person, &worker, args),
            "pin_private_host" => crate::peers::pin(self, &person, &json!({ "name": args["source"], "host": args["host"], "port": args["port"] })),
            "review_pack_writes" => manager::review_operations(self, &person, &json!({ "id": args["app"], "operations": args["operations"] })),
            "add_backup_destination" => {
                let kind = args["kind"].as_str().unwrap_or_default();
                if kind == "here" {
                    crate::ops_hooks::build_tool(self, actor, &person, tool, args, drafting.as_deref())
                        .unwrap_or_else(|| no("not_available", "Backups aren't wired into this process.", "Start Sepia through sepia-http."))
                } else if !["s3", "sftp", "storagebox", "webdav"].contains(&kind) {
                    no("bad_kind", format!("`{kind}` isn't a kind of destination."), "Use s3, sftp, storagebox, webdav, or here for the storage on this server.")
                } else {
                    let existing: Vec<String> = self
                        .client
                        .query("SELECT source FROM sepia.backup_destinations", &[])
                        .unwrap_or_default()
                        .into_iter()
                        .map(|r| r.get(0))
                        .collect();
                    let source = (1..)
                        .map(|n| format!("backup_{n}"))
                        .find(|name| !existing.contains(name))
                        .unwrap_or_else(|| "backup_1".to_string());
                    self.start_connect(&person, &json!({ "system": format!("backup_{kind}"), "source": source }), drafting.as_deref())
                }
            }
            "managed_services"
            | "turn_on_storage"
            | "backup_status"
            | "back_up_now"
            | "check_restore"
            | "set_backup_retention"
            | "mail_server_status"
            | "check_mail_dns"
            | "test_mail_server"
            | "set_shared_mailbox"
            | "turn_on_mail_server"
            | "set_mail_sending" => crate::ops_hooks::build_tool(self, actor, &person, tool, args, drafting.as_deref())
                .unwrap_or_else(|| no("not_available", "Operational tools aren't wired into this process.", "Start Sepia through sepia-http.")),
            _ => no("unknown_tool", format!("There's no Build tool `{tool}`."), "Use one of the tools listed."),
        };
        // A change an AI drafted says which one, beside who started it.
        if matches!(tool, "install_pack" | "edit_pack" | "draft_types")
            && answer.get("error").is_none()
            && let Some(change) = answer["name"].as_str()
        {
            let pack = if tool == "install_pack" { args["app"].as_str() } else { None };
            let _ = self.client.execute("UPDATE sepia.onboardings SET drafted_with = $2, installs_pack = COALESCE($3, installs_pack) WHERE name = $1", &[&change, &drafting, &pack]);
        }
        answer
    }

    /// Where Build stands, for an AI to start from and come back to.
    fn build_status(&mut self, person: &Actor) -> Value {
        let installed: Vec<Value> = self.installed_apps().unwrap_or_default().iter().map(|a| json!({ "app": a["app"], "name": a["name"] })).collect();
        let live: Vec<(String, String)> = self.compiled.bindings.iter().flat_map(|b| &b.sources).map(|(n, s)| (n.clone(), s.connector.clone())).collect();
        let mut sources = Vec::new();
        for (name, connector) in &live {
            sources.push(json!({ "source": name, "connector": connector, "read": true, "login": crate::logins::given(&mut self.client, name), "pinned": crate::peers::line(&mut self.client, name) }));
        }
        // A login sealed for a source the model doesn't read yet, such as an app's own mailbox before it's installed.
        let sealed = self.client.query("SELECT source, connector FROM sepia.source_logins ORDER BY source", &[]).unwrap_or_default();
        for row in sealed {
            let (name, connector): (String, String) = (row.get(0), row.get(1));
            if !live.iter().any(|(n, _)| *n == name) {
                sources.push(json!({ "source": name, "connector": connector, "read": false, "login": crate::logins::given(&mut self.client, &name), "pinned": crate::peers::line(&mut self.client, &name) }));
            }
        }
        let links = self
            .client
            .query(
                "SELECT system, source, connector, made_at::text, ends_at::text, used_at IS NOT NULL, cancelled_at IS NOT NULL, ends_at <= now() FROM sepia.seal_links WHERE asked_by = $1 ORDER BY made_at DESC LIMIT 10",
                &[&person.id],
            )
            .unwrap_or_default()
            .iter()
            .map(|r| json!({ "system": r.get::<_, String>(0), "source": r.get::<_, String>(1), "connector": r.get::<_, String>(2), "made_at": r.get::<_, String>(3), "ends_at": r.get::<_, String>(4), "state": link_state(r.get(5), r.get(6), r.get(7)) }))
            .collect::<Vec<_>>();
        let waiting: i64 = self.client.query_one("SELECT count(*) FROM sepia.onboardings WHERE state NOT IN ('published', 'abandoned')", &[]).map(|r| r.get(0)).unwrap_or(0);
        let may_source = manager::may_source(self, person);
        json!({
            "model": { "version": self.compiled.version, "empty": crate::live::is_empty(self.compiled), "types": self.compiled.ontology.object_types.len() },
            "apps": installed,
            "sources": sources,
            "changes_waiting": waiting,
            "links": links,
            // Whether Sepia has a model of its own to draft types with.
            "can_draft_types": self.can_draft(),
            "you_may": { "manage_sources": may_source, "manage_apps": manager::may_manage_apps(self, person), "publish": true },
            "next": "start_connect gives the person a link to type a system's login on, and draft_types drafts the types of what's connected. They publish it in Build's Changes, signed in.",
        })
    }

    /// A sealing link for a person to type a system's login into, never the AI.
    fn start_connect(&mut self, person: &Actor, args: &Value, client: Option<&str>) -> Value {
        if !manager::may_source(self, person) {
            return no(
                "not_a_data_manager",
                "Connecting a source is for whoever may manage and has Build, because a source can hold anything at any level.",
                "Ask whoever manages Sepia to connect it.",
            );
        }
        let id = args["system"].as_str().unwrap_or_default().trim();
        let Some(system) = live_system(id) else {
            let live: Vec<&str> = connectors::SYSTEMS.iter().filter(|s| s.connector.is_some()).map(|s| s.id).collect();
            return no("no_such_system", format!("There's no system `{id}` that Sepia can connect."), format!("Use one of: {}. list_connectors says more of each.", live.join(", ")));
        };
        let source = args["source"].as_str().map(str::trim).filter(|s| !s.is_empty()).or(system.source).unwrap_or_default().to_string();
        if !crate::sources::is_a_plain_name(&source) {
            return no("bad_source", "A source's name is lowercase letters, digits and underscores, starting with a letter.", "Choose a name such as erp, or leave `source` out.");
        }
        if !Key::is_set() {
            return no("no_secrets_key", "Sepia can't seal logins here, because SEPIA_SECRETS_KEY isn't set where it runs.", sealed::HOW_TO_SET);
        }
        if crate::sources::login_set(&source) {
            let env = crate::sources::dsn_env(&source);
            return no("variable_set", format!("{env} is set where Sepia runs, and it wins over a login given here."), format!("Probe {source} with probe_source, or ask whoever runs Sepia to remove {env} first."));
        }
        let connector = system.connector.unwrap_or_default();
        let token = match actors::fresh_token("seal") {
            Ok(token) => token,
            Err(_) => return no("failed", "A link couldn't be made.", "Try again."),
        };
        let through = self.through().map(str::to_string).or_else(|| person.via.as_ref().map(|_| "copilot".to_string()));
        let made = self.client.query_one(
            &format!(
                "INSERT INTO sepia.seal_links (token_hash, source, connector, system, preset, asked_by, asked_through, asked_client, ends_at)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, now() + interval '{SEAL_MINUTES} minutes') RETURNING ends_at::text"
            ),
            &[&actors::token_hash(&token), &source, &connector, &system.id, &system.preset, &person.id, &through, &client],
        );
        let Ok(made) = made else {
            return no("failed", "The link couldn't be kept.", "Try again in a minute.");
        };
        let path = format!("{SEAL_PATH}{token}");
        let link = opens(&path);
        json!({
            "link": link,
            "for": { "source": source, "connector": connector, "system": system.id, "name": system.name, "app": system.app.map(|(_, n)| n) },
            "hosts": hosts(system),
            "expires_at": made.get::<_, String>(0),
            "minutes": SEAL_MINUTES,
            "once": true,
            "next": "Give the person this link. They open it signed in to Sepia, as someone who may manage sources, and type the login there; you never see it. Then check build_status until the link says sealed, and probe_source.",
        })
    }

    /// Checks a source with its login, as Connect's check does, without saying what it holds.
    fn probe_source(&mut self, person: &Actor, worker: &manager::Worker, args: &Value) -> Value {
        if !manager::may_source(self, person) {
            return no("not_a_data_manager", "Checking a source is for whoever may manage and has Build.", "Ask whoever manages Sepia to check it.");
        }
        let source = args["source"].as_str().unwrap_or_default().trim().to_string();
        if !crate::sources::is_a_plain_name(&source) {
            return no("bad_source", "Say which source, by its name.", "Use a source's name from build_status.");
        }
        let live = self.compiled.bindings.as_ref().and_then(|b| b.sources.get(&source)).map(|s| s.connector.clone());
        let sealed = self.client.query_opt("SELECT connector, how FROM sepia.source_logins WHERE source = $1", &[&source]).ok().flatten().map(|r| (r.get::<_, String>(0), r.get::<_, String>(1)));
        let Some(connector) = live.clone().or_else(|| sealed.as_ref().map(|(c, _)| c.clone())) else {
            return no("no_such_source", format!("There's no source `{source}` yet."), "Connect it first: start_connect gives a link for the person to sign in with.");
        };
        // A mailbox and a service actions call are checked as their login is sealed, by the sheet that seals it.
        if !connectors::manifest(&connector).is_some_and(|m| m.reads_tables) {
            let given = crate::logins::given(&mut self.client, &source);
            return match given {
                Some(how) => json!({ "ok": true, "source": source, "connector": connector, "login": how, "steps": [{ "step": "sign_in", "ok": true, "said": "Checked as its login was sealed." }] }),
                None => no("login_missing", format!("{source} has no login."), "Call start_connect for a sealing link, and ask the person to open it."),
            };
        }
        let mut body = json!({ "name": source, "connector": connector });
        if let Some((_, how)) = &sealed
            && connectors::is_preset(how, &connector)
        {
            body["preset"] = json!(how);
        }
        let mut checked = manager::check_source(self, person, worker, &body);
        // The source's own names stay out of an AI's answer: how many tables, never which.
        if let Some(map) = checked.as_object_mut() {
            map.remove("names");
        }
        checked
    }

    /// Whether a model is set to draft the ontology with.
    fn can_draft(&mut self) -> bool {
        self.client.query_opt("SELECT 1 FROM sepia.ai_jobs WHERE job = 'modelling'", &[]).ok().flatten().is_some()
    }

    /// Drafts the types of connected sources, as Connect does once a login is given. Sepia's own model reads them, cleared
    /// as it is, so the AI that asks learns only the model's names.
    fn draft_types(&mut self, person: &Actor, worker: &manager::Worker, args: &Value) -> Value {
        if !manager::may_source(self, person) {
            return no("not_a_data_manager", "Drafting from a source is for whoever may manage and has Build.", "Ask whoever manages Sepia to draft it.");
        }
        let names: Vec<&str> = args["sources"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::trim).collect();
        if names.is_empty() {
            return no("missing_sources", "Say which sources to read.", "Give `sources` as a list of names from build_status.");
        }
        let goal = args["goal"].as_str().unwrap_or_default().trim();
        if goal.is_empty() {
            return no("missing_goal", "Say what the person wants to get done, so the draft knows what to model.", "Ask them, and give their answer as `goal`.");
        }
        if !self.can_draft() {
            return no("no_model_to_draft_with", "Sepia has no AI model to draft types with yet.", format!("Ask the person to add one at {}, then call this again.", opens("/build/agents?view=models")));
        }
        let mut adding = Vec::new();
        for name in names {
            // One the model reads already is read again with the rest.
            if self.compiled.bindings.as_ref().is_some_and(|b| b.sources.contains_key(name)) {
                continue;
            }
            let Some(row) = self.client.query_opt("SELECT connector, how FROM sepia.source_logins WHERE source = $1", &[&name]).ok().flatten() else {
                return no("no_such_source", format!("There's no connected source `{name}`."), "Connect it first: start_connect gives a link for the person to sign in with.");
            };
            let (connector, how): (String, String) = (row.get(0), row.get(1));
            let mut source = json!({ "name": name, "connector": connector, "every_minutes": 60 });
            if connectors::is_preset(&how, &connector) {
                source["preset"] = json!(how);
            }
            adding.push(source);
        }
        let mut started = manager::start_onboarding(self, person, worker, &json!({ "grow": goal, "sources": adding }));
        if let Some(name) = started["name"].as_str().map(str::to_string) {
            started = json!({ "name": name, "open": opens(&format!("/build/changes/{name}")), "next": "Sepia is reading and drafting. Call list_changes in a minute, and give the person the link once `working` is false." });
        }
        started
    }

    /// Build's Changes, as the `changes` tool reads them, with which AI drafted each and the writes it brings that
    /// wait for a person.
    fn list_changes(&mut self, person: &Actor) -> Value {
        let mut changes = self.call(person, "changes", &json!({}));
        let names: Vec<String> = changes["waiting"].as_array().into_iter().flatten().filter_map(|w| w["name"].as_str().map(str::to_string)).collect();
        for (n, name) in names.iter().enumerate() {
            let (pack, with) = drafted(self, name);
            let waiting = pack.as_deref().map(|p| writes_waiting(self, p)).unwrap_or_default();
            changes["waiting"][n]["drafted_with"] = json!(with);
            changes["waiting"][n]["installs_pack"] = json!(pack);
            changes["waiting"][n]["writes_to_review"] = json!(waiting);
            changes["waiting"][n]["open"] = json!(opens(&format!("/build/changes/{name}")));
            let change = self.call(person, "change", &json!({ "name": name }));
            let types = change["parts"].as_array().into_iter().flatten().filter(|p| p["kind"] == "type" && (p["change"] == "new" || p["change"] == "changed")).map(|p| p["part"].clone());
            changes["waiting"][n]["types"] = json!(types.collect::<Vec<_>>());
            changes["waiting"][n]["failed"] = json!(!change["failed"].is_null());
        }
        changes
    }

    /// Publishes a change, as a person signed in. One that adds a write to another system nobody has reviewed waits.
    fn publish_change(&mut self, person: &Actor, worker: &manager::Worker, args: &Value) -> Value {
        let change = args["change"].as_str().unwrap_or_default().trim().to_string();
        let (pack, _) = drafted(self, &change);
        if let Some(pack) = pack {
            let waiting = writes_waiting(self, &pack);
            if !waiting.is_empty() {
                return no(
                    "writes_not_reviewed",
                    format!("This change adds writes to another system that nobody has reviewed yet: {}.", waiting.join(", ")),
                    "Approve each write in the change first, then publish.",
                );
            }
        }
        manager::onboarding_step(self, person, worker, &change, &json!({ "do": "publish" }))
    }
}

/// The systems Sepia can connect, from the registry, as `list_connectors` gives them.
fn list_connectors(args: &Value) -> Value {
    let capability = args["capability"].as_str().filter(|c| !c.is_empty());
    let kind = args["kind"].as_str().filter(|k| !k.is_empty());
    let systems: Vec<Value> = connectors::SYSTEMS
        .iter()
        .filter(|s| s.connector.is_some())
        .filter(|s| kind.is_none_or(|k| s.kind == k))
        .filter(|s| capability.is_none_or(|c| s.connector.and_then(connectors::manifest).is_some_and(|m| m.meets.contains(&c))))
        .map(|s| {
            let login = login_fields(s);
            json!({
                "system": s.id,
                "name": s.name,
                "kind": s.kind,
                "connector": s.connector,
                "preset": s.preset,
                "source": s.source,
                "app": s.app.map(|(a, _)| a),
                "meets": s.connector.and_then(connectors::manifest).map(|m| m.meets).unwrap_or(&[]),
                "login_fields": login["fields"].as_array().into_iter().flatten().map(|f| f["name"].clone()).chain(login["secret"].get("name").cloned()).collect::<Vec<_>>(),
                "hosts": hosts(s),
            })
        })
        .collect();
    json!({ "systems": systems, "verbs": connectors::VERBS, "how_to_connect": "start_connect gives a sealing link for the person; you never handle a login." })
}

/// A sealing link as the page it opens shows it, for a person who may manage sources, signed in to Sepia's own screens.
/// Anyone else, a wrong token, and one that isn't there are all told the same: there's nothing here. One that's ended,
/// been used or been cancelled says which, to someone who may manage sources, and names nothing else.
pub fn seal_view(engine: &mut Engine<'_>, actor: &Actor, token: &str) -> (u16, Value) {
    match open_link(engine, actor, token, "seal_link.open") {
        Ok(link) => (200, link.shown()),
        Err(refused) => refused,
    }
}

/// Seals the login typed on a sealing link's page, checked as Connect checks one, and uses the link up.
pub fn seal(engine: &mut Engine<'_>, actor: &Actor, token: &str, body: &Value) -> (u16, Value) {
    let link = match open_link(engine, actor, token, "seal_link.seal") {
        Ok(link) => link,
        Err(refused) => return refused,
    };
    let Some(worker) = engine.worker.clone() else {
        return (503, no("no_worker", "Logins are checked by Sepia's worker, which isn't running here.", "Tell whoever runs Sepia."));
    };
    let mut asked = json!({ "name": link.source, "connector": link.connector, "login": body["login"] });
    if let Some(preset) = &link.preset {
        asked["preset"] = json!(preset);
    }
    // The link is taken before its login is checked, so two people using it at the same moment can't both seal one.
    let hashed = actors::token_hash(token);
    let taken = engine.client.execute("UPDATE sepia.seal_links SET used_at = now(), used_by = $2 WHERE token_hash = $1 AND used_at IS NULL AND cancelled_at IS NULL AND ends_at > now()", &[&hashed, &actor.id]);
    match taken {
        Ok(1) => {}
        // Someone else took it since it was opened, so opening it again says what became of it.
        Ok(_) => return open_link(engine, actor, token, "seal_link.seal").err().unwrap_or((409, no("used", "Someone else is using this link right now.", "Ask for a new one if their login isn't the right one."))),
        Err(_) => return (503, no("store_unavailable", "Sepia's store can't be reached right now, so nothing was sealed.", "Try again in a minute.")),
    }
    let outcome = crate::logins::give(engine, actor, &worker, &asked);
    if outcome.get("error").is_some() || outcome["ok"] == false {
        // A check that didn't pass gives the link back, so the person can try again while it lasts. What's said is in
        // Sepia's own words, never the login.
        let _ = engine.client.execute("UPDATE sepia.seal_links SET used_at = NULL, used_by = NULL WHERE token_hash = $1 AND used_by = $2", &[&hashed, &actor.id]);
        return (200, outcome);
    }
    let mut said = json!({ "sealed": true, "source": link.source, "system": link.system, "name": link.name });
    if let Some(address) = outcome.get("address") {
        said["address"] = address.clone();
    }
    (200, said)
}

/// Cancels a sealing link the person didn't expect, so it can't be used.
pub fn cancel(engine: &mut Engine<'_>, actor: &Actor, token: &str) -> (u16, Value) {
    if let Err(refused) = open_link(engine, actor, token, "seal_link.cancel") {
        return refused;
    }
    match engine.client.execute("UPDATE sepia.seal_links SET cancelled_at = now() WHERE token_hash = $1 AND used_at IS NULL", &[&actors::token_hash(token)]) {
        Ok(_) => (200, json!({ "cancelled": true })),
        Err(_) => (500, no("failed", "The link couldn't be cancelled.", "Try again.")),
    }
}

/// One sealing link, as it was asked for.
struct Link {
    source: String,
    connector: String,
    system: String,
    name: String,
    preset: Option<String>,
    asked_by: String,
    asked_through: Option<String>,
    asked_client: Option<String>,
    made_at: String,
    ends_at: String,
}

impl Link {
    fn shown(&self) -> Value {
        let system = live_system(&self.system);
        json!({
            "system": self.system,
            "name": self.name,
            "logo": system.and_then(|s| s.logo),
            "glyph": system.and_then(|s| s.glyph),
            "source": self.source,
            "connector": self.connector,
            "app": system.and_then(|s| s.app.map(|(_, n)| n)),
            "asked_by": self.asked_by,
            "asked_through": self.asked_through,
            "asked_client": self.asked_client,
            "made_at": self.made_at,
            "ends_at": self.ends_at,
            "hosts": system.map(hosts).unwrap_or_default(),
            "login": system.map(login_fields).unwrap_or(Value::Null),
            "once": true,
        })
    }
}

/// A link that may be opened now by this person, or what they're told instead. Every try is on the audit log, with the
/// source it was for if the person may see that, and never the token.
fn open_link(engine: &mut Engine<'_>, actor: &Actor, token: &str, what: &str) -> Result<Link, (u16, Value)> {
    let nothing = (404, no("not_found", "There's nothing here.", "Ask whoever sent the link for a new one."));
    let allowed = actor.kind == "person" && actor.via.is_none() && engine.through().is_none() && manager::may_source(engine, actor);
    let row = if allowed && token.starts_with("seal_") && token.len() < 200 {
        engine
            .client
            .query_opt(
                "SELECT source, connector, system, preset, asked_by, asked_through, asked_client, made_at::text, ends_at::text, used_at IS NOT NULL, cancelled_at IS NOT NULL, ends_at <= now()
                 FROM sepia.seal_links WHERE token_hash = $1",
                &[&actors::token_hash(token)],
            )
            .ok()
            .flatten()
    } else {
        None
    };
    let Some(row) = row else {
        engine.log_helper(actor, what, &json!({}), "not_found");
        return Err(nothing);
    };
    let system: String = row.get(2);
    let link = Link {
        source: row.get(0),
        connector: row.get(1),
        name: live_system(&system).map(|s| s.name.to_string()).unwrap_or_else(|| system.clone()),
        system,
        preset: row.get(3),
        asked_by: row.get(4),
        asked_through: row.get(5),
        asked_client: row.get(6),
        made_at: row.get(7),
        ends_at: row.get(8),
    };
    let (used, cancelled, ended): (bool, bool, bool) = (row.get(9), row.get(10), row.get(11));
    let recorded = json!({ "source": link.source, "system": link.system });
    let refused = match link_state(used, cancelled, ended) {
        "sealed" => Some((410, no("used", "This link was already used.", "Ask whoever sent it for a new one."))),
        "cancelled" => Some((410, no("cancelled", "This link was cancelled.", "Ask whoever sent it for a new one."))),
        "expired" => Some((410, no("expired", "This link has expired.", "Ask whoever sent it for a new one."))),
        _ => None,
    };
    if let Some(refused) = refused {
        engine.log_helper(actor, what, &recorded, refused.1["error"].as_str().unwrap_or("refused"));
        return Err(refused);
    }
    if !engine.log_helper(actor, what, &recorded, "ok") {
        return Err((500, no("audit_failed", "This couldn't be logged, so it isn't shown.", "Tell whoever runs Sepia.")));
    }
    Ok(link)
}
