//! What Build's pipeline shows of each source, its rows in quarantine, and checking a source before it's added.

use super::*;
use crate::{Actor, Engine};
use sepia_schema::table;
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// What each source gives: the tables it's read from, each whole or by what changed since its mark, any schema drift
/// detected since the previous sync, and how many records came from it.
fn with_reads(engine: &mut Engine<'_>, mut sources: Vec<Value>) -> Vec<Value> {
    let marks: Vec<(String, String, Option<String>)> = engine
        .client
        .query(
            "SELECT source, entity, cursor FROM sepia.sync_cursors WHERE entity <> '_mail_inbox' AND track <> ''",
            &[],
        )
        .map(|rows| rows.iter().map(|r| (r.get(0), r.get(1), r.get(2))).collect())
        .unwrap_or_default();
    let drifts: Vec<(String, String, Value, Option<String>)> = engine
        .client
        .query(
            "SELECT source, entity, schema_drift, drift_at::text
             FROM sepia.sync_cursors
             WHERE entity <> '_mail_inbox' AND schema_drift IS NOT NULL AND jsonb_array_length(schema_drift) > 0
             ORDER BY source, entity",
            &[],
        )
        .map(|rows| rows.iter().map(|r| (r.get(0), r.get(1), r.get(2), r.get(3))).collect())
        .unwrap_or_default();
    let compiled = engine.compiled;
    let counts: Vec<String> = compiled.ontology.object_types.keys().map(|ty| format!("SELECT _source, count(*) FROM {} GROUP BY 1", table(ty))).collect();
    let mut records: BTreeMap<String, i64> = BTreeMap::new();
    if !counts.is_empty() {
        for row in engine.client.query_typed(&counts.join(" UNION ALL "), &[]).unwrap_or_default() {
            *records.entry(row.get::<_, Option<String>>(0).unwrap_or_default()).or_default() += row.get::<_, i64>(1);
        }
    }
    for source in &mut sources {
        let name = source["name"].as_str().unwrap_or_default().to_string();
        let mut tables: Vec<Value> = Vec::new();
        for binding in compiled.bindings.iter().flat_map(|b| &b.bindings) {
            match (&binding.from, &binding.source) {
                (Some(from), _) if from.split_once('.').is_some_and(|(s, _)| s == name) => {
                    let entity = from.split_once('.').map(|(_, e)| e.to_string()).unwrap_or_default();
                    let mark = marks.iter().find(|(s, e, _)| s.eq_ignore_ascii_case(&name) && e.eq_ignore_ascii_case(&entity)).and_then(|(_, _, h)| h.clone());
                    tables.push(json!({ "table": entity, "type": binding.object_type, "by_change": binding.incremental.as_ref().map(|i| json!({ "column": i.column, "full_every": i.full_every, "since": mark })) }));
                }
                (None, Some(s)) if *s == name => tables.push(json!({ "table": "a query", "type": binding.object_type, "by_change": null })),
                (None, None) if binding.read_sources().contains(&name) => {
                    let with: Vec<String> = binding.read_sources().into_iter().filter(|s| *s != name).collect();
                    tables.push(json!({ "table": "a query", "type": binding.object_type, "by_change": null, "joined_with": with }));
                }
                _ => {}
            }
        }
        source["tables"] = json!(tables);
        source["records"] = json!(records.get(&name).unwrap_or(&0));
        let source_drift: Vec<Value> = drifts
            .iter()
            .filter(|(s, _, _, _)| s.eq_ignore_ascii_case(&name))
            .map(|(_, entity, changes, at)| json!({ "entity": entity, "detected_at": at, "changes": changes }))
            .collect();
        source["drift"] = json!(source_drift);
        if let Some(m) = source["connector"].as_str().and_then(sepia_core::connectors::manifest) {
            source["contract"] = m.contract_json();
        }
    }
    sources
}

/// Each source's own last sync and schedule: when it was last tried and last read, what stopped it the last time it
/// failed, and how often it syncs, its own way or the model's.
fn with_own_syncs(engine: &mut Engine<'_>, mut sources: Vec<Value>) -> Vec<Value> {
    let default = schedule(&mut engine.client);
    let own = source_schedules(&mut engine.client);
    for source in &mut sources {
        let name = source["name"].as_str().unwrap_or_default().to_string();
        let row = engine
            .client
            .query_opt("SELECT last_tried::text, last_read::text, last_sync, rows, problems FROM sepia.source_syncs WHERE source = $1", &[&name])
            .ok()
            .flatten();
        source["last_tried"] = json!(row.as_ref().map(|r| r.get::<_, String>(0)));
        source["last_read"] = json!(row.as_ref().and_then(|r| r.get::<_, Option<String>>(1)));
        source["last_sync"] = json!(row.as_ref().and_then(|r| r.get::<_, Option<i64>>(2)));
        source["rows_read"] = json!(row.as_ref().and_then(|r| r.get::<_, Option<i64>>(3)));
        source["last_problem"] = row.as_ref().and_then(|r| r.get::<_, Option<Value>>(4)).unwrap_or(Value::Null);
        source["schedule"] = match own.get(&name) {
            Some(every) => json!({ "every_minutes": every, "own": true }),
            None => json!({ "every_minutes": default, "own": false }),
        };
    }
    sources
}

/// `POST /api/manager/sources/seen`: `{ "source": NAME }` accepts a source's columns as they are now, so its changes are
/// no longer shown.
pub fn columns_seen(engine: &mut Engine<'_>, actor: &Actor, body: &Value) -> Value {
    if let Err(no) = sourcing(engine, actor, "source.columns_seen", body) {
        return no;
    }
    let Some(source) = body["source"].as_str() else { return refused_with_fix("missing_argument", "`source` is required.", "Give the source's name.") };
    let accept = |engine: &mut Engine<'_>| -> Result<usize, postgres::Error> {
        let mut txn = engine.client.transaction()?;
        let rows = txn.query(
            "SELECT entity, schema_columns, schema_drift FROM sepia.sync_cursors WHERE lower(source) = lower($1) AND jsonb_array_length(schema_drift) > 0 FOR UPDATE",
            &[&source],
        )?;
        for row in &rows {
            let before: Vec<(String, String)> = row.get::<_, Option<Value>>(1).and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default();
            let changes: Value = row.get(2);
            let now = sepia_core::connectors::with_changes(&before, changes.as_array().map(Vec::as_slice).unwrap_or_default());
            txn.execute(
                "UPDATE sepia.sync_cursors SET schema_columns = $3, schema_drift = '[]', drift_at = NULL WHERE lower(source) = lower($1) AND entity = $2",
                &[&source, &row.get::<_, String>(0), &json!(now)],
            )?;
        }
        txn.commit()?;
        Ok(rows.len())
    };
    match accept(engine) {
        Ok(tables) => json!({ "source": source, "tables": tables }),
        Err(_) => refused_with_fix("failed", "The change couldn't be marked as seen.", "Try again in a minute."),
    }
}

/// The pipeline: its sources, the runs and syncs, and what's waiting in quarantine.
pub fn pipeline(engine: &mut Engine<'_>, actor: &Actor) -> Value {
    if let Err(no) = looking(engine, actor, "pipeline", &json!({})) {
        return no;
    }
    sweep(engine);
    // Only whether a source's login is there, never what it is.
    let sources: Vec<Value> = engine
        .compiled
        .bindings
        .iter()
        .flat_map(|b| &b.sources)
        .map(|(name, s)| (name.clone(), s.connector.clone(), s.timezone.clone()))
        .collect::<Vec<_>>()
        .into_iter()
        .map(|(name, connector, timezone)| {
            let set = crate::logins::given(&mut engine.client, &name).is_some();
            json!({ "name": name, "connector": connector, "timezone": timezone, "login_set": set })
        })
        .collect();
    let sources = with_reads(engine, sources);
    let sources = with_own_syncs(engine, sources);
    let runs = engine.client.query(&format!("SELECT {RUN_COLUMNS} FROM sepia.pipeline_runs ORDER BY id DESC LIMIT 20"), &[]).map(|rows| rows.iter().map(run_json).collect::<Vec<_>>()).unwrap_or_default();
    let syncs = engine
        .client
        .query("SELECT id, version, started_at::text, stats - 'checked' FROM sepia.syncs ORDER BY id DESC LIMIT 10", &[])
        .map(|rows| rows.iter().map(|r| json!({ "sync": r.get::<_, i64>(0), "version": r.get::<_, String>(1), "started_at": r.get::<_, String>(2), "stats": r.get::<_, Option<Value>>(3) })).collect::<Vec<_>>())
        .unwrap_or_default();
    let waiting = engine
        .client
        .query(
            "SELECT object_type, reason, count(*) FROM sepia.quarantine, jsonb_array_elements_text(reasons) AS reason WHERE resolved_sync IS NULL GROUP BY 1, 2 ORDER BY 3 DESC, 1, 2 LIMIT 100",
            &[],
        )
        .map(|rows| rows.iter().map(|r| json!({ "type": r.get::<_, String>(0), "reason": r.get::<_, String>(1), "rows": r.get::<_, i64>(2) })).collect::<Vec<_>>())
        .unwrap_or_default();
    let total = engine.client.query_one("SELECT count(*) FROM sepia.quarantine WHERE resolved_sync IS NULL", &[]).map(|r| r.get::<_, i64>(0)).unwrap_or(0);
    let last_synced = engine.client.query_one(crate::health::LAST_READ, &[]).ok().and_then(|r| r.get::<_, Option<String>>(0));
    let jobs = sepia_core::jobs::metrics(&mut engine.client);
    json!({
        "model_version": engine.compiled.version,
        "sources": sources,
        "runs": runs,
        "syncs": syncs,
        "quarantine": { "rows": total, "reasons": waiting },
        "last_synced": last_synced,
        "schedule": schedule(&mut engine.client),
        "jobs": jobs,
    })
}

/// The rows of one type waiting in quarantine, raw, as their source gave them.
pub fn quarantined(engine: &mut Engine<'_>, actor: &Actor, ty: &str) -> Value {
    if let Err(no) = looking(engine, actor, "quarantine", &json!({ "type": ty })) {
        return no;
    }
    let rows = engine.client.query(
        "SELECT object_id, reasons, source_row, first_sync, last_sync FROM sepia.quarantine WHERE object_type = $1 AND resolved_sync IS NULL ORDER BY object_id LIMIT 200",
        &[&ty],
    );
    let rows: Vec<Value> = rows
        .map(|rows| rows.iter().map(|r| json!({ "id": r.get::<_, String>(0), "reasons": r.get::<_, Value>(1), "row": r.get::<_, Option<Value>>(2), "first_sync": r.get::<_, i64>(3), "last_sync": r.get::<_, i64>(4) })).collect())
        .unwrap_or_default();
    json!({ "type": ty, "rows": rows })
}

/// What a check of a source can say, all in the worker's own words. Anything else it says isn't passed on.
pub const CHECK_SAYS: [&str; 28] = [
    // A private host that isn't pinned for the source in production, a metadata service, and an SFTP server whose host
    // key isn't the login's.
    "private_not_pinned",
    "off_limits",
    "host_key_mismatch",
    "bad_source",
    "bad_connector",
    "login_missing",
    "login_sealed_elsewhere",
    "no_profile",
    "needs_https",
    "needs_test_key",
    "incomplete_login",
    "bad_key",
    "no_folder",
    "no_answer",
    "cannot_list",
    // What a connector's words are told apart as, in the worker's own words (`sepia_worker::check::KNOWN`).
    "lake_refused",
    "no_bucket",
    "lake_off_limits",
    "local_not_allowed",
    "not_its_host",
    "token_refused",
    "db_off_limits",
    "login_refused",
    "nothing_allowed",
    "no_warehouse",
    "tls_unverified",
    "no_odbc_driver",
    "needs_tls",
];

/// Checks a source before it's connected, or again once it is: whether its login is set where Sepia runs or sealed
/// here, and whether the source answers with it. It says what to fix in Sepia's own words, never the login or anything
/// the source said, and keeps what it found in `sepia.source_checks`, so a source's line shows when it was last checked
/// and how.
pub fn check_source(engine: &mut Engine<'_>, actor: &Actor, worker: &Worker, body: &Value) -> Value {
    // What's on the record is what was asked: a name, a connector and what to read, none of it secret.
    if let Err(no) = sourcing(engine, actor, "source.check", &crate::sources::on_record(body)) {
        return no;
    }
    let lowest = engine.compiled.ontology.levels.first().cloned().unwrap_or_else(|| "public".to_string());
    let given = match crate::sources::given(body, &lowest) {
        Ok(given) => given,
        Err(no) => return no,
    };
    check_given(engine, actor, worker, &given, None)
}

/// Checks a source someone may add, already on the record: with `candidate`, a login typed in Connect that isn't sealed
/// yet, given to the worker as its variable would be; otherwise with its variable, or the login sealed for it. Besides
/// how many tables it has, a check that answers names them, so Connect can offer them to tick. The names aren't kept.
pub(crate) fn check_given(engine: &mut Engine<'_>, actor: &Actor, worker: &Worker, given: &crate::sources::Given, candidate: Option<&str>) -> Value {
    let env = crate::sources::dsn_env(&given.name);
    let login_set = candidate.is_some() || crate::logins::given(&mut engine.client, &given.name).is_some();
    let mut names = Value::Null;
    let mut outcome = if !login_set {
        json!({
            "ok": false,
            "code": "login_missing",
            "message": format!("{} has no login.", given.name),
            "fix": format!("Sign in to it in Build's Connect, or set {env} to its login where Sepia runs and restart Sepia, then check again."),
        })
    } else {
        let mut args = vec!["check-source".to_string(), given.name.clone(), "--connector".to_string(), given.connector.clone()];
        if given.profile.is_some() {
            args.push("--profile-stdin".to_string());
        }
        // A login typed here and not sealed yet goes to the worker as the source's variable, so what it says names
        // Connect and not the variable.
        if candidate.is_some() {
            args.push("--typed".to_string());
        }
        let said = worker.run_given_env(&args, None, given.profile.as_deref(), candidate.map(|login| (env.as_str(), login)));
        if said["ok"] == true {
            let found = &said["check"];
            names = found["names"].clone();
            json!({ "ok": true, "read_only": found["read_only"], "tables": found["tables"], "warnings": found["warnings"] })
        } else {
            let first = &said["errors"][0];
            match first["code"].as_str() {
                Some(code) if CHECK_SAYS.contains(&code) => json!({ "ok": false, "code": code, "message": first["message"], "fix": first["fix"] }),
                _ => json!({ "ok": false, "code": "check_failed", "message": "The check couldn't be made here.", "fix": "Check sepia-worker and Python are set up on Sepia's server, then check again." }),
            }
        }
    };
    outcome["source"] = json!(given.name);
    outcome["connector"] = json!(given.connector);
    outcome["env"] = json!(env);
    outcome["login_set"] = json!(login_set);
    let kept = engine.client.query_one(
        "INSERT INTO sepia.source_checks (source, connector, checked_by, ok, outcome) VALUES ($1, $2, $3, $4, $5) RETURNING checked_at::text",
        &[&given.name, &given.connector, &actor.id, &(outcome["ok"] == true), &outcome],
    );
    match kept {
        Ok(row) => outcome["checked_at"] = json!(row.get::<_, String>(0)),
        Err(_) => return refused("failed", "The check couldn't be kept, so it isn't shown."),
    }
    if names.is_array() {
        outcome["names"] = names;
    }
    outcome
}

/// The sources in a request, checked, with the profile each is read with when its connector needs one.
pub(super) fn given_sources(engine: &Engine<'_>, body: &Value) -> Result<Vec<crate::sources::Given>, Value> {
    let lowest = engine.compiled.ontology.levels.first().cloned().unwrap_or_else(|| "public".to_string());
    body["sources"].as_array().into_iter().flatten().map(|s| crate::sources::given(s, &lowest)).collect()
}

/// The worker's `--source` arguments for the sources a change adds, and `--read` for those to read only some tables of.
/// Their logins have to be there already: in Sepia's environment, or sealed in Connect.
pub(super) fn source_args(engine: &mut Engine<'_>, given: &[crate::sources::Given]) -> Result<Vec<String>, Value> {
    let mut args = Vec::new();
    for source in given {
        if crate::logins::given(&mut engine.client, &source.name).is_none() {
            let env = crate::sources::dsn_env(&source.name);
            return Err(refused_with_fix(
                "login_missing",
                format!("{} has no login, so it can't be read.", source.name),
                &format!("Sign in to it in Build's Connect, or set {env} to its login where Sepia runs and restart Sepia, then check it again."),
            ));
        }
        args.extend(["--source".to_string(), format!("{}={}", source.name, source.connector)]);
        if let Some(tables) = &source.tables {
            args.extend(["--read".to_string(), format!("{}={}", source.name, json!(tables))]);
        }
    }
    Ok(args)
}

/// Gives a change the profiles of the sources it adds, so it reads them with those and publishing writes them beside
/// the model, and gives each source the schedule it was connected with.
pub(super) fn adopt_sources(engine: &mut Engine<'_>, name: &str, given: &[crate::sources::Given]) -> Result<(), Value> {
    let profiles: Vec<Value> = given.iter().filter_map(|g| g.profile.as_ref().map(|p| json!([g.name, p]))).collect();
    if !profiles.is_empty() {
        let added = engine.client.execute(
            "UPDATE sepia.onboardings SET seed = jsonb_set(seed, '{connectors}', COALESCE(seed->'connectors', '[]'::jsonb) || $2::jsonb) WHERE name = $1",
            &[&name, &json!(profiles)],
        );
        if !matches!(added, Ok(1)) {
            return Err(refused("failed", "The source's profile couldn't be kept with its change."));
        }
    }
    keep_schedules(engine, given);
    Ok(())
}

/// Gives each source the schedule it was connected with.
pub(super) fn keep_schedules(engine: &mut Engine<'_>, given: &[crate::sources::Given]) {
    let mut own = source_schedules(&mut engine.client);
    let mut changed = false;
    for source in given {
        if let Some(every) = source.schedule {
            own.insert(source.name.clone(), every);
            changed = true;
        }
    }
    if changed {
        let _ = engine.client.execute(
            "INSERT INTO sepia.settings (key, value) VALUES ('source_schedules', $1) ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value",
            &[&json!(own)],
        );
    }
}
