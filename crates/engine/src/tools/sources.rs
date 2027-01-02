//! Each source on one line, for whoever's job is data. Nothing here quotes what a source or its connector said, since
//! that can hold the login or a row: a failure is said by its kind, in Sepia's words. Only whether a login is set or
//! sealed is read, never what it is.

use crate::tools::Tool;
use crate::engine::{Call, Engine, Refusal};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// How many of its last syncs a source's line shows.
const HISTORY: i64 = 10;
/// How many of the spreadsheets brought in `sources` lists, newest first.
const MOST_IMPORTS: i64 = 100;

/// A sync problem's kind, in plain words. A problem of a kind this doesn't know is "it couldn't be read".
fn what_went_wrong(code: &str) -> &'static str {
    match code {
        "source_unreachable" => "It couldn't be reached with its login",
        "discover_failed" => "Its tables couldn't be listed",
        "table_missing" => "A table the model reads is gone",
        "read_failed" => "A table couldn't be read",
        "column_gone" => "A column the model reads is gone",
        "binding_failed" => "Its rows didn't fit the model",
        "timezone_not_supported" => "Its time zone can't be read",
        _ => "It couldn't be read",
    }
}

/// What to check for a problem: the worker's own fix, which it writes from names alone, unless it only says to read
/// the message, which isn't shown here.
fn what_to_check(problem: &Value, source: &str) -> String {
    match problem["fix"].as_str() {
        Some(fix) if !fix.is_empty() && fix != "Read the message." && !fix.starts_with("Read the message") => fix.to_string(),
        _ => format!("Open its problem in Decisions, where its fix is drafted, or check {} holds its login.", crate::sources::dsn_env(source)),
    }
}

fn as_list(problems: &Value) -> Vec<Value> {
    match problems {
        Value::Array(list) => list.clone(),
        Value::Null => Vec::new(),
        one => vec![one.clone()],
    }
}

impl Engine<'_> {
    /// Each source the live model reads, on one line: whether it's healthy, how often it syncs, when it was last read,
    /// what it gave, and its last syncs. Then the sources being added, each with its change and last check, and the
    /// connectors a source can be added with. For whoever may manage and has Build on their rail.
    pub(crate) fn sources(&mut self, call: &mut Call<'_>, _args: &Value) -> Result<Value, Refusal> {
        if call.actor.kind != "person" || call.actor.via.is_some() {
            return Err(Refusal::new("people_only", "Sources are for the people who look after the data.", "Read `Source` and `Sync` with `query` and `metric`."));
        }
        if !self.data_is_their_job(call)? {
            return Err(Refusal::new(
                "not_a_data_manager",
                "Sources are for whoever may manage and has Build on their rail, because a source can hold anything at any level.",
                "Ask whoever manages Sepia to give you a role with Build, if data is your job.",
            ));
        }
        let default = crate::manager::schedule(&mut self.client);
        let own = crate::manager::source_schedules(&mut self.client);
        let checks = self.last_checks()?;
        let runs = self.rows(
            &format!("SELECT id, started_at::text, ok, result FROM sepia.pipeline_runs WHERE kind = 'sync' AND finished_at IS NOT NULL ORDER BY id DESC LIMIT {HISTORY}"),
            &[],
        )?;
        // How a table's columns changed since somebody last saw them: their names and types, never a value.
        let changed: Vec<(String, Value)> = self
            .rows("SELECT source, entity, drift_at::text, schema_drift FROM sepia.sync_cursors WHERE jsonb_array_length(schema_drift) > 0 ORDER BY source, entity", &[])?
            .iter()
            .map(|r| (r.get(0), json!({ "table": r.get::<_, String>(1), "at": r.get::<_, Option<String>>(2), "changes": r.get::<_, Value>(3) })))
            .collect();
        let compiled = self.compiled;
        let mut lines = Vec::new();
        for (name, source) in compiled.bindings.iter().flat_map(|b| &b.sources) {
            let last = self.rows("SELECT last_tried::text, last_read::text, rows, problems FROM sepia.source_syncs WHERE source = $1", &[name])?;
            let (tried, read, rows, problems): (Option<String>, Option<String>, Option<i64>, Vec<Value>) = match last.first() {
                Some(r) => (Some(r.get(0)), r.get(1), r.get(2), as_list(&r.get::<_, Option<Value>>(3).unwrap_or(Value::Null))),
                None => (None, None, None, Vec::new()),
            };
            let login = crate::logins::line(&mut self.client, name);
            let peer = crate::peers::line(&mut self.client, name);
            let state = if login["set"] != true {
                "no_login"
            } else if tried.is_none() {
                "not_read_yet"
            } else if problems.is_empty() && read.is_some() && read == tried {
                "healthy"
            } else {
                "failed"
            };
            // What stopped it, by kind, with what to check, and never what it said.
            let problem = (state == "failed").then(|| {
                let first = problems.first().cloned().unwrap_or(Value::Null);
                json!({ "what": what_went_wrong(first["code"].as_str().unwrap_or_default()), "check": what_to_check(&first, name), "more": problems.len().saturating_sub(1) })
            });
            let history: Vec<Value> = runs
                .iter()
                .map(|r| {
                    let (run, at, ok, result): (i64, String, Option<bool>, Value) = (r.get(0), r.get(1), r.get(2), r.get::<_, Option<Value>>(3).unwrap_or(Value::Null));
                    let read = &result["sync"]["sources"][name.as_str()];
                    let named = as_list(&result["errors"]).iter().any(|e| e["source"].as_str() == Some(name.as_str()));
                    let state = match read["state"].as_str() {
                        Some(state) => state,
                        // A sync that stopped before it loaded anything left this source out if it named it, and
                        // otherwise loaded nothing from it either.
                        None if named || ok == Some(false) => "failed",
                        None => "read",
                    };
                    json!({ "run": run, "at": at, "state": state, "rows": read["rows"] })
                })
                .collect();
            // The last sync that loaded anything says what became of each join, and which tables it read whole.
            let last_sync = runs.iter().map(|r| r.get::<_, Option<Value>>(3).unwrap_or(Value::Null)).find(|r| r["sync"].is_object()).map(|r| r["sync"].clone()).unwrap_or(Value::Null);
            let mut tables = Vec::new();
            for binding in compiled.bindings.iter().flat_map(|b| &b.bindings) {
                match (&binding.from, &binding.source) {
                    (Some(from), _) if from.split_once('.').is_some_and(|(s, _)| s == name) => {
                        let table = from.split_once('.').map(|(_, t)| t.to_string()).unwrap_or_default();
                        let mut line = json!({ "table": table, "type": binding.object_type, "by_change": binding.incremental.as_ref().map(|i| i.column.clone()) });
                        if let Some(whole) = as_list(&last_sync["read_whole"]).iter().find(|w| w["table"].as_str() == Some(from.as_str())) {
                            line["read_whole"] = whole["because"].clone();
                        }
                        tables.push(line);
                    }
                    (None, Some(s)) if s == name => tables.push(json!({ "table": null, "type": binding.object_type, "by_change": null })),
                    // A binding over several sources is on each of their lines, with the others it joins, and whether
                    // it was held last time because one of them wasn't read.
                    (None, None) if binding.read_sources().contains(name) => {
                        let sources = binding.read_sources();
                        let with: Vec<&String> = sources.iter().filter(|s| *s != name).collect();
                        let join = as_list(&last_sync["joins"]).into_iter().find(|j| j["type"].as_str() == Some(binding.object_type.as_str()) && j["sources"] == json!(sources));
                        let held = join.filter(|j| j["state"] != "read").map(|j| json!({ "state": j["state"], "because": j["because"], "why": j["why"] }));
                        tables.push(json!({ "table": null, "type": binding.object_type, "by_change": null, "joined_with": with, "held": held }));
                    }
                    _ => {}
                }
            }
            let schedule = match own.get(name) {
                Some(every) => json!({ "every_minutes": every, "own": true }),
                None => json!({ "every_minutes": default, "own": false }),
            };
            call.records.push(format!("Source/{name}"));
            lines.push(json!({
                "name": name,
                "connector": source.connector,
                "timezone": source.timezone,
                "login": login,
                "peer": peer,
                "state": state,
                "problem": problem,
                "schedule": schedule,
                "last_tried": tried,
                "last_read": read,
                "rows": rows,
                "tables": tables,
                "history": history,
                "check": checks.get(name),
                "changed": changed.iter().filter(|(s, _)| s.eq_ignore_ascii_case(name)).map(|(_, c)| c).collect::<Vec<_>>(),
            }));
        }
        let adding = self.sources_being_added(&checks)?;
        // Sealed logins (e.g. a file store or mailbox connected before Drive or Email is installed). Never returns secrets.
        let mut sealed_logins: Vec<Value> = self
            .rows("SELECT source, connector, how FROM sepia.source_logins ORDER BY source", &[])
            .unwrap_or_default()
            .into_iter()
            .map(|r| {
                let source: String = r.get(0);
                let connector: String = r.get(1);
                let how: String = r.get(2);
                json!({ "source": source, "connector": connector, "how": how, "set": true })
            })
            .collect();
        for (source, connector) in crate::connectors::app_sources() {
            if crate::sources::login_set(source) && !sealed_logins.iter().any(|l| l["source"] == source) {
                sealed_logins.push(json!({ "source": source, "connector": connector, "how": "env", "set": true }));
            }
        }
        // The spreadsheets brought in, newest first: each file with the type it went into, how many records it made
        // and when. A file isn't a source, so nothing else says it arrived.
        let imports: Vec<Value> = self
            .rows(
                &format!(
                    "SELECT imported, object_type, count(*) FILTER (WHERE state = 'done'), max(created_at)::text FROM sepia.runs
                     WHERE imported IS NOT NULL GROUP BY 1, 2 ORDER BY max(created_at) DESC LIMIT {MOST_IMPORTS}"
                ),
                &[],
            )?
            .into_iter()
            .map(|r| json!({ "file": r.get::<_, String>(0), "type": r.get::<_, String>(1), "records": r.get::<_, i64>(2), "at": r.get::<_, String>(3) }))
            .collect();
        Ok(json!({
            "sources": lines,
            "imports": imports,
            "adding": adding,
            "sealed_logins": sealed_logins,
            "connectors": crate::sources::catalog(),
            // Connect's board, from the connector registry.
            "systems": crate::connectors::systems(),
            "schedule": default,
            "connect": crate::logins::offered(),
        }))
    }

    /// The connector registry: the verbs every connector speaks, each connector's manifest and Connect's board.
    /// For people, as `sources` is, and for anyone signed in, since nothing in it is secret or the firm's data.
    pub(crate) fn connectors(&mut self, call: &mut Call<'_>, _args: &Value) -> Result<Value, Refusal> {
        if call.actor.kind != "person" {
            return Err(Refusal::new("people_only", "The connector registry is for people, on Build's Connect.", "Read `Source` with `query` to see what's connected."));
        }
        Ok(crate::connectors::registry())
    }

    /// Each source's last check, as the manager kept it: in Sepia's own words.
    fn last_checks(&mut self) -> Result<BTreeMap<String, Value>, Refusal> {
        let mut out = BTreeMap::new();
        for r in self.rows("SELECT DISTINCT ON (source) source, checked_at::text, checked_by, ok, outcome FROM sepia.source_checks ORDER BY source, id DESC", &[])? {
            let outcome: Value = r.get(4);
            out.insert(
                r.get::<_, String>(0),
                json!({ "at": r.get::<_, String>(1), "by": r.get::<_, String>(2), "ok": r.get::<_, bool>(3), "code": outcome["code"], "message": outcome["message"], "fix": outcome["fix"], "read_only": outcome["read_only"], "tables": outcome["tables"] }),
            );
        }
        Ok(out)
    }

    /// The sources changes are adding that aren't published or abandoned yet, each with its change.
    fn sources_being_added(&mut self, checks: &BTreeMap<String, Value>) -> Result<Vec<Value>, Refusal> {
        let live: Vec<String> = self.compiled.bindings.iter().flat_map(|b| b.sources.keys().cloned()).collect();
        let mut out = Vec::new();
        for r in self.rows(
            // What a change adds, the first model's own sources, and what joined a change and isn't in it yet.
            "SELECT name, state, added FROM (
                 SELECT name, state, started_at, CASE WHEN seed IS NULL THEN sources ELSE COALESCE(seed->'added_sources', '[]') END
                     || COALESCE((SELECT jsonb_agg(s) FROM jsonb_array_elements(joined) j, jsonb_array_elements(j->'sources') s WHERE j->>'state' = 'waiting'), '[]') AS added
                 FROM sepia.onboardings WHERE state NOT IN ('published', 'abandoned')
             ) open WHERE jsonb_array_length(added) > 0 ORDER BY started_at DESC",
            &[],
        )? {
            let (change, state, added): (String, String, Value) = (r.get(0), r.get(1), r.get(2));
            for source in added.as_array().into_iter().flatten() {
                let Some(name) = source["name"].as_str() else { continue };
                if live.iter().any(|l| l == name) {
                    continue;
                }
                out.push(json!({
                    "name": name,
                    "connector": source["connector"],
                    "change": change,
                    "change_state": state,
                    "login": crate::logins::line(&mut self.client, name),
                    "check": checks.get(name),
                }));
            }
        }
        Ok(out)
    }
}

/// The tools this answers, as the toolkit lists and runs them (see `crate::tools::Tool`).
pub(crate) const TOOLS: &[Tool] = &[
    Tool::unlisted("sources", |e, c, a| e.sources(c, a)),
    Tool::unlisted("connectors", |e, c, a| e.connectors(c, a)),
];
