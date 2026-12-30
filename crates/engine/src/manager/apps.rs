//! Apps: the store, installing and updating one, an app somebody wrote, and an app's own views.

use super::*;
use crate::{Actor, Engine};
use serde_json::{Value, json};
use std::path::PathBuf;

/// Where the apps' packs are: the folder `SEPIA_APPS` names, or else `samples/apps` in the nearest folder above the
/// program that has one, as a checkout or an install that keeps the samples beside Sepia does.
fn packs_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("SEPIA_APPS").filter(|d| !d.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    let program = std::env::current_exe().ok()?;
    program.ancestors().map(|a| a.join("samples").join("apps")).find(|p| p.is_dir())
}

/// Whether this person may install and uninstall apps: they may manage, and their role gives them Build, as for
/// connecting a source. An app can take a type over from a source, so it's for whoever may change what's read.
pub fn may_manage_apps(engine: &mut Engine<'_>, actor: &Actor) -> bool {
    may_source(engine, actor)
}

/// Checks the person may install and uninstall apps, and logs the step, before anything is done.
pub(super) fn managing_apps(engine: &mut Engine<'_>, actor: &Actor, what: &str, args: &Value) -> Result<(), Value> {
    if !may_manage_apps(engine, actor) {
        audit(engine, actor, what, args, "refused");
        return Err(refused_with_fix(
            "not_an_app_manager",
            "Installing and uninstalling apps is for whoever may manage and has Build, as connecting a source is.",
            "Ask whoever manages Sepia to install it.",
        ));
    }
    if !audit(engine, actor, what, args, "ok") {
        return Err(refused("audit_failed", "This couldn't be logged, so it wasn't done."));
    }
    Ok(())
}

/// Starts a change that installs an app (`install_app`, the pack's name, with `joins` saying how each of its types
/// joins the model), updates one to its pack's newer version (`update_app`, with `joins` for the types that adds) or
/// uninstalls one (`uninstall_app`). Each is a change to the live model, reviewed part by part and published like any
/// other, and the person reviews and publishes it in Build's Changes. The worker works it out, and checks the app's
/// views against the model it makes.
pub(super) fn start_app_change(engine: &mut Engine<'_>, actor: &Actor, worker: &Worker, body: &Value) -> Value {
    let name = next_name(engine, "app");
    let mut args = onboard("start", &name);
    args.extend(["--from".to_string(), worker.model_dir.display().to_string()]);
    let update = body.get("update_app").is_some();
    let given = body.get("install_app").or_else(|| body.get("update_app"));
    let is_install = body.get("install_app").is_some();
    let has_take_over = body
        .get("joins")
        .and_then(Value::as_object)
        .is_some_and(|m| m.values().any(|v| v.get("take_over").and_then(Value::as_str).is_some_and(|s| !s.is_empty())));
    if let Some(app) = given {
        let Some(app) = app.as_str().filter(|a| is_a_plain_name(a)) else {
            let (what, key) = if update { ("update", "update_app") } else { ("install", "install_app") };
            return refused_with_fix("bad_app", format!("Say which app to {what}, by its name."), &format!("Send `{key}` with an app's name from Build's Apps, such as `crm`."));
        };
        match packs_dir().map(|d| d.join(app)).filter(|d| d.join("app.yaml").is_file()) {
            Some(pack) => args.extend([if update { "--update-app" } else { "--install-app" }.to_string(), pack.display().to_string()]),
            // An app the workspace wrote is read from the store by the worker, and checked again as it installs.
            None if is_custom_app(engine, app) => args.extend([if update { "--update-custom-app" } else { "--install-custom-app" }.to_string(), app.to_string()]),
            None => return refused_with_fix("no_such_app", format!("There's no app called `{app}`."), "Pick one from Build's Apps."),
        }
        if let Some(joins) = body.get("joins").filter(|j| !j.is_null()) {
            if !joins.is_object() {
                return refused_with_fix("bad_joins", "`joins` says how each of the app's types joins the model.", "Send a map such as { \"Client\": { \"link\": \"Customer\" } }, or leave it out to add every type as it is.");
            }
            args.extend(["--joins".to_string(), joins.to_string()]);
        }
    } else {
        let Some(app) = body["uninstall_app"].as_str().filter(|a| is_a_plain_name(a)) else {
            return refused_with_fix("bad_app", "Say which app to uninstall, by its name.", "Send `uninstall_app` with the name of an installed app, such as `crm`.");
        };
        args.extend(["--uninstall-app".to_string(), app.to_string()]);
    }
    args.extend(["--by".to_string(), actor.id.clone()]);
    let mut started = answer(worker.run(&args), "onboard");
    if started.get("error").is_none() {
        keep_starter(engine, actor, &name);
        if let Some(app) = given.and_then(Value::as_str) {
            let _ = engine.client.execute("UPDATE sepia.onboardings SET installs_pack = $2 WHERE name = $1", &[&name, &app]);
        }
        // A clean built-in pack install (no take-overs), update or uninstall requested with `publish: true` by an admin
        // cleared for everything approves and publishes immediately so it takes one click while still keeping the full
        // versioned record in Build's Changes for rollback. An update that lets anyone see or do more with what's there
        // already waits for someone to look at it, and so does an app that sends something nobody has reviewed.
        let lowers = started["lowers"].as_i64().unwrap_or(0) > 0;
        let sends = given.and_then(Value::as_str).is_some_and(|app| !crate::build::writes_waiting(engine, app).is_empty());
        let can_quick_publish = body["publish"] == true && may_manage(engine, actor) && (!is_install || !has_take_over) && !lowers && !sends;
        if can_quick_publish {
            if let Some(published) = approve_and_publish(engine, actor, worker, &name, true) {
                started["published"] = published;
            }
        }
    }
    started
}

/// Tries an app the workspace saved on real records, in a throwaway copy. It reads whole types, so it's for someone
/// cleared for everything, and it answers with counts and times, never values.
pub fn test_pack(engine: &mut Engine<'_>, actor: &Actor, worker: &Worker, body: &Value) -> Value {
    if !may_manage(engine, actor) {
        return refused_with_fix("not_cleared_for_everything", "A test run reads everything the app would, so it's for someone cleared for everything in the model.", "Ask someone who is, or call install_pack, and look at the app once it's published.");
    }
    let Some(app) = body["app"].as_str().filter(|a| is_a_plain_name(a) && is_custom_app(engine, a)) else {
        return refused_with_fix("no_such_app", "There's no pack of that name saved here.", "Save it with save_pack, then test it by its id.");
    };
    let mut args = onboard("try-app", app);
    args.extend(["--from".to_string(), worker.model_dir.display().to_string()]);
    match body.get("joins").filter(|j| !j.is_null()) {
        Some(joins) if joins.is_object() => args.extend(["--joins".to_string(), joins.to_string()]),
        Some(_) => return refused_with_fix("bad_joins", "`joins` says how each of the app's types joins the model.", "Send a map such as { \"Client\": { \"link\": \"Customer\" } }, or leave it out."),
        None => {}
    }
    answer(worker.run(&args), "onboard")
}

/// Whether the workspace, or an AI, saved an app of this name in Sepia.
fn is_custom_app(engine: &mut Engine<'_>, app: &str) -> bool {
    engine.client.query_opt("SELECT 1 FROM sepia.packs WHERE id = $1 AND origin <> 'builtin'", &[&app]).ok().flatten().is_some()
}

/// A pack's files from what `sepia.packs` keeps, by path.
fn files_of(value: &Value) -> std::collections::BTreeMap<String, String> {
    value.as_object().into_iter().flatten().filter_map(|(path, text)| Some((path.clone(), text.as_str()?.to_string()))).collect()
}

/// The packs a workspace or an AI saved in Sepia, read as a built-in one is, with who saved each and when, and which of
/// their operations a person has reviewed. A pack that can't be read says why instead.
fn custom_packs(engine: &mut Engine<'_>) -> Vec<(Result<sepia_schema::apps::Pack, String>, Value)> {
    let rows = engine
        .client
        .query("SELECT id, files, created_by, updated_at::text, origin, reviewed_operations FROM sepia.packs WHERE origin <> 'builtin' ORDER BY id", &[])
        .unwrap_or_default();
    rows.iter()
        .map(|r| {
            let (id, files): (String, Value) = (r.get(0), r.get(1));
            let files = files_of(&files);
            let pack = sepia_schema::apps::pack_from_files(&id, &files);
            let text = |f: &str| files.get(f).cloned();
            let saved = json!({
                "ontology_yaml": text("ontology.yaml"), "app_yaml": text("app.yaml"), "bindings_yaml": text("bindings.yaml"), "files": files,
                "created_by": r.get::<_, Option<String>>(2), "updated_at": r.get::<_, Option<String>>(3), "origin": r.get::<_, String>(4),
                "reviewed_operations": r.get::<_, Value>(5),
            });
            (pack, saved)
        })
        .collect()
}

/// Keeps the built-in packs Sepia ships in `sepia.packs` too, as they are in their folder, so every pack is in one
/// place in one format. The folder is what installs them, so this only mirrors it.
fn mirror_builtin_packs(engine: &mut Engine<'_>, packs: &[Result<sepia_schema::apps::Pack, String>]) {
    for pack in packs.iter().flatten() {
        let name = pack.app.get("name").and_then(serde_norway::Value::as_str).unwrap_or(&pack.id).to_string();
        let _ = engine.client.execute(
            "INSERT INTO sepia.packs (id, origin, name, language, files, updated_at) VALUES ($1, 'builtin', $2, $3, $4, now())
             ON CONFLICT (id) DO UPDATE SET name = EXCLUDED.name, language = EXCLUDED.language, files = EXCLUDED.files, updated_at = now()
             WHERE sepia.packs.origin = 'builtin' AND sepia.packs.files IS DISTINCT FROM EXCLUDED.files",
            &[&pack.id, &name, &pack.language, &json!(pack.files)],
        );
    }
}

/// The version of an installed app and of its pack where the pack's is newer, so it can be updated: the pack says
/// something else than the files the app was installed from, and isn't an earlier version. `None` when there's nothing
/// newer, or Sepia didn't keep those files.
fn newer(engine: &mut Engine<'_>, record: &Value, pack: &sepia_schema::apps::Pack) -> Option<Value> {
    let change = record["change"].as_str()?.to_string();
    let files: Value = engine.client.query_opt("SELECT files FROM sepia.app_files WHERE change = $1 AND app = $2", &[&change, &pack.id]).ok().flatten()?.get(0);
    let (from, to) = (record["version"].as_i64().unwrap_or(1), sepia_schema::apps::version_of(pack));
    (to >= from && !sepia_schema::apps::same_files(&files_of(&files), &pack.files)).then(|| json!({ "from": from, "to": to }))
}

/// The live model's staged transforms, as its folder holds them.
fn live_transforms(worker: &Worker) -> Option<String> {
    std::fs::read_to_string(worker.model_dir.join(sepia_schema::transforms::FILE)).ok().filter(|t| !t.trim().is_empty())
}

/// Saves an app the workspace writes (`POST /api/manager/apps/save`): `id`, and its `files` by path as a pack's folder
/// holds them (`ontology.yaml`, `app.yaml`, and if it has them `bindings.yaml`, `transforms.yaml`,
/// `connectors/<system>.yaml` and `templates/<file>`), or only its `ontology_yaml`, `app_yaml` and `bindings_yaml`.
/// It's the same pack a built-in one is, checked by the same checker, as installing it would be, against the live
/// model, with `joins` if given, before it's kept: its YAML, its types compiled into the model, every view against what
/// that makes, and its three gates (`sepia_schema::apps::custom_problems`): a profile holds no host or secret, a
/// transform fills nothing less protected than its sources, and its templates stay in the sandbox. Saving installs
/// nothing: it's offered in Build's Apps, and installing it is a change like any other. Each operation its profiles
/// bring that the model doesn't have waits for a person's review before it runs, and saving its profiles again empties
/// that review.
pub fn save_custom_app(engine: &mut Engine<'_>, actor: &Actor, worker: &Worker, body: &Value) -> Value {
    save_pack(engine, actor, worker, body, "workspace")
}

pub(crate) fn save_pack(engine: &mut Engine<'_>, actor: &Actor, worker: &Worker, body: &Value, origin: &str) -> Value {
    let id = body["id"].as_str().unwrap_or_default().trim().to_string();
    if let Err(no) = managing_apps(engine, actor, "apps.save", &json!({ "id": id, "origin": origin })) {
        return no;
    }
    // One sent as a map rather than as text would be left out of the pack.
    if let Some((path, _)) = body["files"].as_object().into_iter().flatten().find(|(_, text)| !text.is_string()) {
        return refused_with_fix("bad_app", format!("`{path}` isn't text."), "Send each file as text: the YAML as it would stand in the file, not a map of it.");
    }
    let mut files = files_of(&body["files"]);
    for (key, file) in [("ontology_yaml", "ontology.yaml"), ("app_yaml", "app.yaml"), ("bindings_yaml", "bindings.yaml")] {
        if let Some(text) = body[key].as_str().filter(|t| !t.trim().is_empty() || file != "bindings.yaml") {
            files.insert(file.to_string(), text.to_string());
        }
    }
    if !files.contains_key("ontology.yaml") || !files.contains_key("app.yaml") {
        return refused_with_fix("bad_app", "Give the app's `ontology_yaml` and `app_yaml`.", "Send both as text, as a pack's ontology.yaml and app.yaml hold them, or all its files in `files`.");
    }
    let unsaved = |problems: Vec<String>| json!({ "error": "invalid_app", "message": format!("`{id}` wasn't saved, because {}", problems.first().cloned().unwrap_or_default()), "problems": problems, "fix": "Fix what each problem says, then save again." });
    let pack = match sepia_schema::apps::pack_from_files(&id, &files) {
        Ok(pack) => pack,
        Err(why) => return unsaved(vec![why]),
    };
    if packs_dir().is_some_and(|d| d.join(&id).join("app.yaml").is_file()) {
        return unsaved(vec![format!("Sepia has a built-in app called `{id}`. Give yours another name, such as `{id}_own`.")]);
    }
    let live = match sepia_ontology::read_dir(&worker.model_dir) {
        Ok(live) => live,
        Err(_) => return refused_with_fix("no_live_model", "Sepia couldn't read the live model to check the app against.", "Tell whoever runs Sepia."),
    };
    let problems = sepia_schema::apps::custom_problems(&pack, live.bindings.as_deref().unwrap_or_default());
    if !problems.is_empty() {
        return unsaved(problems);
    }
    // The model the app would install into: the live one, without the app if an earlier save of it is installed, so it
    // doesn't clash with itself.
    let installed = engine.installed_apps().unwrap_or_default();
    let mut model = live.clone();
    let mut transforms = live_transforms(worker);
    if let Some(record) = installed.iter().find(|a| a["app"] == id.as_str()) {
        let bindings = model.bindings.clone().unwrap_or_default();
        match (sepia_schema::apps::uninstall(&model.ontology, record), sepia_schema::apps::uninstall_bindings(&bindings, record), sepia_schema::apps::uninstall_transforms(transforms.as_deref(), record)) {
            (Ok(ontology), Ok(bindings), Ok(without)) => {
                model.connectors = sepia_schema::apps::uninstall_connectors(&model.connectors, record, &bindings);
                model.ontology = ontology;
                model.bindings = Some(bindings);
                transforms = without;
            }
            (Err(why), _, _) | (_, Err(why), _) | (_, _, Err(why)) => return unsaved(vec![why]),
        }
    }
    let needs: Vec<String> = pack.app.get("needs").and_then(serde_norway::Value::as_sequence).into_iter().flatten().filter_map(serde_norway::Value::as_str).map(str::to_string).collect();
    if let Some(missing) = needs.iter().find(|n| !installed.iter().any(|a| a["app"] == n.as_str())) {
        return unsaved(vec![format!("The app needs `{missing}`, which isn't installed. Install it from Build's Apps first, or take it out of `needs`.")]);
    }
    let needed: Vec<Value> = installed.iter().filter(|a| needs.iter().any(|n| a["app"] == n.as_str())).cloned().collect();
    let joins = body.get("joins").cloned().unwrap_or(Value::Null);
    let checked = match sepia_schema::apps::dry_run_with(&model, transforms.as_deref(), &pack, &joins, &needed) {
        Ok(checked) => checked,
        Err(problems) => return unsaved(problems),
    };
    let name = pack.app.get("name").and_then(serde_norway::Value::as_str).unwrap_or(&id).to_string();
    // A review is of an operation as it was: one saved otherwise asks for it again.
    let before = engine.client.query_opt("SELECT files, reviewed_operations FROM sepia.packs WHERE id = $1", &[&id]).ok().flatten();
    let reviewed = match before.as_ref().map(|row| (sepia_schema::apps::pack_from_files(&id, &files_of(&row.get::<_, Value>(0))), row.get::<_, Value>(1))) {
        Some((Ok(was), reviewed)) => sepia_schema::apps::still_reviewed(&reviewed, &was.connectors, &pack.connectors),
        _ => json!({}),
    };
    let saved = engine.client.execute(
        "INSERT INTO sepia.packs (id, origin, name, language, files, reviewed_operations, created_by, updated_at) VALUES ($1, $2, $3, $4, $5, $6, $7, now())
         ON CONFLICT (id) DO UPDATE SET origin = EXCLUDED.origin, name = EXCLUDED.name, language = EXCLUDED.language, files = EXCLUDED.files,
           reviewed_operations = EXCLUDED.reviewed_operations, created_by = EXCLUDED.created_by, updated_at = now()",
        &[&id, &origin, &name, &pack.language, &json!(pack.files), &reviewed, &actor.id],
    );
    if saved.is_err() {
        return refused_with_fix("failed", "The app couldn't be saved.", "Try again, and tell whoever runs Sepia if it keeps happening.");
    }
    let to_review: Vec<String> = sepia_schema::apps::new_operations(&pack, &model.connectors).into_iter().filter(|op| reviewed.get(op).is_none()).collect();
    json!({ "saved": id, "name": name, "checked": checked, "installed": installed.iter().any(|a| a["app"] == id.as_str()), "to_review": to_review })
}

/// Reviews the new operations a pack a workspace or an AI wrote brings (`POST /api/manager/apps/review`): `id`, and the
/// `operations` reviewed, each written `system.operation`. Each is a write to another system, so only a person who may
/// manage apps reviews it, signed in as themselves, never an agent or a token (decision 6: adding a write to another
/// system always needs a person). From then on, an action calling it runs as any action does, through its approvals and
/// the outbox. Says what's reviewed and what still waits.
pub fn review_operations(engine: &mut Engine<'_>, actor: &Actor, body: &Value) -> Value {
    let id = body["id"].as_str().unwrap_or_default().to_string();
    let asked: Vec<String> = body["operations"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
    if actor.kind != "person" || actor.via.is_some() {
        audit(engine, actor, "apps.review", &json!({ "id": id, "operations": asked }), "refused");
        return refused_with_fix("people_only", "Only a person reviews what an app sends to another system, signed in as themselves.", "Ask a person who may manage apps to review it in Build's Apps.");
    }
    if let Err(no) = managing_apps(engine, actor, "apps.review", &json!({ "id": id, "operations": asked })) {
        return no;
    }
    let Some(row) = engine.client.query_opt("SELECT files, reviewed_operations FROM sepia.packs WHERE id = $1 AND origin <> 'builtin'", &[&id]).ok().flatten() else {
        return refused_with_fix("no_such_app", format!("There's no app called `{id}` that a workspace or an AI wrote."), "Pick one from Build's Apps. A built-in app's operations need no review.");
    };
    let pack = match sepia_schema::apps::pack_from_files(&id, &files_of(&row.get::<_, Value>(0))) {
        Ok(pack) => pack,
        Err(why) => return refused_with_fix("invalid_app", why, "Save the app again with what's wrong fixed."),
    };
    let offered = pack.operations();
    if asked.is_empty() {
        return refused_with_fix("bad_operations", "Say which operations you reviewed.", &format!("Send `operations`, each written system.operation, from {}.", offered.join(", ")));
    }
    if let Some(unknown) = asked.iter().find(|op| !offered.contains(op)) {
        return refused_with_fix("unknown_operation", format!("The app has no operation `{unknown}`."), &format!("Its operations are {}.", offered.join(", ")));
    }
    let mut reviewed: Value = row.get(1);
    if !reviewed.is_object() {
        reviewed = json!({});
    }
    for op in &asked {
        reviewed[op] = json!({ "by": actor.id, "at": now_text(engine) });
    }
    if engine.client.execute("UPDATE sepia.packs SET reviewed_operations = $2 WHERE id = $1", &[&id, &reviewed]).is_err() {
        return refused_with_fix("failed", "The review couldn't be kept.", "Try again, and tell whoever runs Sepia if it keeps happening.");
    }
    let waiting: Vec<&String> = offered.iter().filter(|op| reviewed.get(op.as_str()).is_none()).collect();
    json!({ "app": id, "reviewed": reviewed, "waiting": waiting })
}

/// The time the store says it is, as text.
fn now_text(engine: &mut Engine<'_>) -> String {
    engine.client.query_one("SELECT now()::text", &[]).map(|r| r.get(0)).unwrap_or_default()
}

/// An installed app's views, for its settings (`GET /api/manager/apps/views/<app>`): its `app.yaml` as it's installed,
/// as JSON and as YAML, and for each type a tab is over, what a column could show and which enums a board could group
/// by. Only whoever may manage apps reads it, and they're cleared for the whole model.
pub fn app_views(engine: &mut Engine<'_>, actor: &Actor, app: &str) -> Value {
    if let Err(no) = managing_apps(engine, actor, "apps.views", &json!({ "app": app })) {
        return no;
    }
    let installed = engine.installed_apps().unwrap_or_default();
    let Some(record) = installed.iter().find(|a| a["app"] == app) else {
        return refused_with_fix("not_found", format!("`{app}` isn't installed."), "Install it from Build's Apps first.");
    };
    let views = sepia_schema::apps::views_of(record);
    let yaml = serde_norway::to_string(&views).unwrap_or_default();
    let ontology = &engine.compiled.ontology;
    let mut types = serde_json::Map::new();
    for ty in views["entries"].as_array().into_iter().flatten().filter_map(|e| e["type"].as_str()) {
        let Some(t) = ontology.object_types.get(ty) else { continue };
        let mut columns: Vec<Value> = t.properties.iter().map(|(n, p)| json!({ "path": n, "kind": p.ty, "meaning": p.meaning })).collect();
        columns.extend(t.functions.iter().filter(|(_, f)| f.over != "set").map(|(n, f)| json!({ "path": n, "kind": f.returns, "meaning": f.meaning })));
        columns.extend(t.links.iter().map(|(n, l)| json!({ "path": n, "kind": "link", "to": l.to, "meaning": l.meaning })));
        let groups: Vec<&String> = t.properties.iter().filter(|(_, p)| p.ty == "enum" && !p.values.is_empty()).map(|(n, _)| n).collect();
        let moves: Vec<&String> = t.actions.keys().collect();
        types.insert(ty.to_string(), json!({ "columns": columns, "group_by": groups, "actions": moves, "title": t.title }));
    }
    json!({ "app": app, "views": views, "app_yaml": yaml, "types": types })
}

/// Changes an installed app's tabs from its settings (`POST /api/manager/apps/edit-views`): `app`, and what its views
/// become, as `app_yaml` text or as `views` (its name, icon and `entries`). It's a change in Build's Changes, checked
/// against the live model as an install is, reviewed and published like any other; with `publish: true`, someone who
/// may manage publishes it at once. The model itself doesn't change.
pub fn edit_app_views(engine: &mut Engine<'_>, actor: &Actor, worker: &Worker, body: &Value) -> Value {
    let app = body["app"].as_str().unwrap_or_default().to_string();
    if let Err(no) = managing_apps(engine, actor, "apps.edit_views", &json!({ "app": app, "publish": body["publish"] })) {
        return no;
    }
    if !is_a_plain_name(&app) {
        return refused_with_fix("bad_app", "Say which app's tabs to change, by its name.", "Send `app` with an installed app's name, such as `crm`.");
    }
    let views: Value = if let Some(text) = body["app_yaml"].as_str() {
        match serde_norway::from_str::<serde_norway::Value>(text) {
            Ok(yaml) => serde_json::to_value(yaml).unwrap_or(Value::Null),
            Err(e) => return json!({ "error": "invalid_app", "message": format!("The app.yaml isn't YAML: {e}."), "problems": [format!("The app.yaml isn't YAML: {e}.")], "fix": "Fix it where the message says, then save again." }),
        }
    } else if body["views"].is_object() {
        body["views"].clone()
    } else {
        return refused_with_fix("bad_views", "Say what the app's tabs become.", "Send `app_yaml` as text, or `views` with its name, icon and entries, as the app's settings read them.");
    };
    let name = next_name(engine, "app");
    let mut args = onboard("start", &name);
    args.extend(["--from".to_string(), worker.model_dir.display().to_string(), "--edit-views".to_string(), app.clone(), "--views".to_string(), views.to_string(), "--by".to_string(), actor.id.clone()]);
    let mut started = answer(worker.run(&args), "onboard");
    if started.get("error").is_some() {
        // What the check found, one problem to a line, so the settings can show each beside the YAML.
        if let Some(message) = started["message"].as_str() {
            started["problems"] = json!([message]);
        }
        return started;
    }
    keep_starter(engine, actor, &name);
    if body["publish"] == true && may_manage(engine, actor) {
        if let Some(published) = approve_and_publish(engine, actor, worker, &name, false) {
            started["published"] = published;
        }
    }
    started
}

/// The model's types a pack's type could join, best first: those whose name or other names match its name or other
/// names, as a reviewer would suggest.
fn suggested_joins(engine: &Engine<'_>, pack_type: &str, definition: &serde_norway::Value) -> Vec<Value> {
    let lower = |s: &str| s.to_lowercase();
    let mut theirs: Vec<String> = vec![lower(pack_type)];
    theirs.extend(definition.get("aliases").and_then(serde_norway::Value::as_sequence).into_iter().flatten().filter_map(serde_norway::Value::as_str).map(lower));
    engine
        .compiled
        .ontology
        .object_types
        .iter()
        .filter(|(name, t)| std::iter::once(lower(name)).chain(t.aliases.iter().map(|a| lower(a))).any(|n| theirs.contains(&n)))
        .map(|(name, t)| json!({ "type": name, "meaning": t.meaning, "owned_by_sepia": engine.owned.contains(name) }))
        .collect()
}

/// Build's Apps: every pack Sepia has, what each adds, which of the model's types its types could join, and whether
/// it's installed. Only whoever may install sees it, so it shows the whole model; each call is on the record.
pub fn app_store(engine: &mut Engine<'_>, actor: &Actor) -> Value {
    if let Err(no) = managing_apps(engine, actor, "apps", &json!({})) {
        return no;
    }
    let installed = engine.installed_apps().unwrap_or_default();
    // The built-in packs, then those the workspace or an AI saved in Sepia, each marked with who saved it and when. The
    // built-in ones are kept in `sepia.packs` too, as their folder has them.
    let builtin_packs = packs_dir().map(|dir| sepia_schema::apps::read_packs(&dir)).unwrap_or_default();
    mirror_builtin_packs(engine, &builtin_packs);
    let mut packs: Vec<(Result<sepia_schema::apps::Pack, String>, Value)> = builtin_packs.into_iter().map(|p| (p, Value::Null)).collect();
    let builtin = !packs.is_empty();
    packs.extend(custom_packs(engine));
    if packs.is_empty() && !builtin {
        return json!({ "apps": [], "problem": "Sepia can't find its apps. Set SEPIA_APPS to the folder that holds them, such as samples/apps." });
    }
    // Which systems with a login meet a capability an app asks for: those whose profile, the model's or the app's own,
    // says it `meets` it. A capability an app declares itself, such as `crm`, is met by the source of its name. A login
    // is given where Sepia runs, or sealed in Build's Connect.
    let sealed: Vec<String> = engine.client.query("SELECT source FROM sepia.source_logins", &[]).unwrap_or_default().into_iter().map(|r| r.get(0)).collect();
    let standard: Vec<String> = sepia_ontology::load::standard().1.keys().cloned().collect();
    let live_meets: Vec<(String, Vec<String>)> = engine.compiled.profiles.iter().map(|(system, p)| (system.clone(), p.meets.clone())).collect();
    let connected_for = |capability: &str, pack: &sepia_schema::apps::Pack| -> Vec<String> {
        let mut systems: std::collections::BTreeSet<String> = live_meets.iter().filter(|(_, meets)| meets.iter().any(|m| m == capability)).map(|(s, _)| s.clone()).collect();
        for (system, text) in &pack.connectors {
            let profile: serde_norway::Value = serde_norway::from_str(text).unwrap_or(serde_norway::Value::Null);
            let meets = match profile.get("meets") {
                Some(serde_norway::Value::String(one)) => vec![one.clone()],
                Some(serde_norway::Value::Sequence(list)) => list.iter().filter_map(serde_norway::Value::as_str).map(str::to_string).collect(),
                _ => Vec::new(),
            };
            if meets.iter().any(|m| m == capability) {
                systems.insert(system.clone());
            }
        }
        if !standard.iter().any(|c| c == capability) {
            systems.insert(capability.to_string());
        }
        systems.into_iter().filter(|s| crate::sources::login_set(s) || sealed.contains(s)).collect()
    };
    let mut apps = Vec::new();
    for (pack, custom) in packs {
        let pack = match pack {
            Ok(pack) => pack,
            Err(why) => {
                apps.push(json!({ "problem": why }));
                continue;
            }
        };
        let app = &pack.app;
        let text = |key: &str| app.get(key).and_then(serde_norway::Value::as_str).map(str::to_string);
        let problems = sepia_schema::apps::check_shape(app);
        let joins: Vec<String> = app.get("joins").and_then(serde_norway::Value::as_sequence).into_iter().flatten().filter_map(serde_norway::Value::as_str).map(str::to_string).collect();
        let mut types = Vec::new();
        let (mut actions, mut flags) = (0, 0);
        for (name, definition) in &pack.types {
            let Some(name) = name.as_str() else { continue };
            let count = |section: &str| definition.get(section).and_then(serde_norway::Value::as_mapping).map(|m| m.len()).unwrap_or(0);
            actions += count("actions");
            flags += definition.get("rules").and_then(serde_norway::Value::as_mapping).into_iter().flatten().filter(|(_, r)| r.get("kind").and_then(serde_norway::Value::as_str) == Some("flag")).count();
            let level = definition.get("security").and_then(|s| s.get("read")).and_then(|r| r.get("level")).and_then(serde_norway::Value::as_str);
            let aliases: Vec<&str> = definition.get("aliases").and_then(serde_norway::Value::as_sequence).into_iter().flatten().filter_map(serde_norway::Value::as_str).collect();
            // `joins` marks a type the pack expects a firm to have already, so the sheet links it by default.
            let mut entry = json!({
                "type": name,
                "meaning": definition.get("meaning").and_then(serde_norway::Value::as_str),
                "aliases": aliases,
                "level": level,
                "in_the_model": engine.compiled.ontology.object_types.contains_key(name),
                "joins": joins.iter().any(|j| j == name),
            });
            if joins.iter().any(|j| j == name) || engine.compiled.ontology.object_types.contains_key(name) {
                entry["could_join"] = json!(suggested_joins(engine, name, definition));
            }
            types.push(entry);
        }
        let was = installed.iter().find(|a| a["app"] == pack.id.as_str());
        let waiting: Option<String> = engine
            .client
            .query_opt("SELECT name FROM sepia.onboardings WHERE $1 IN (seed->'app'->>'install', seed->'app'->>'update') AND state NOT IN ('published', 'abandoned') ORDER BY name DESC LIMIT 1", &[&pack.id])
            .ok()
            .flatten()
            .map(|r| r.get(0));
        // What the app asks to be connected, as capabilities, and whether a system meeting each it needs is.
        let (needs_capability, optional_capability) = pack.capabilities();
        let mut connected_sources: Vec<String> = Vec::new();
        for capability in needs_capability.iter().chain(&optional_capability) {
            for source in connected_for(capability, &pack) {
                if !connected_sources.contains(&source) {
                    connected_sources.push(source);
                }
            }
        }
        let update = was.and_then(|record| newer(engine, record, &pack));
        let source_ready = needs_capability.iter().all(|c| !connected_for(c, &pack).is_empty());
        let needs_source = needs_capability.iter().find(|c| connected_for(c, &pack).is_empty()).or(needs_capability.first()).cloned();
        let optional_source = optional_capability.first().cloned();
        // Each operation a workspace's or an AI's pack brings that the model didn't have, until a person reviews it.
        let to_review: Vec<String> = if custom.is_null() {
            Vec::new()
        } else {
            let pending: Vec<String> = match was {
                Some(record) => record["reviews_needed"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect(),
                None => pack.operations().into_iter().filter(|op| !op.split_once('.').is_some_and(|(system, name)| engine.compiled.profiles.get(system).is_some_and(|p| p.operations.contains_key(name)))).collect(),
            };
            pending.into_iter().filter(|op| custom["reviewed_operations"].get(op.as_str()).is_none()).collect()
        };
        apps.push(json!({
            "app": pack.id,
            "name": text("name"),
            "icon": text("icon"),
            "summary": text("summary"),
            "version": app.get("version").and_then(serde_norway::Value::as_i64).unwrap_or(1),
            "needs": app.get("needs").and_then(serde_norway::Value::as_sequence).into_iter().flatten().filter_map(serde_norway::Value::as_str).collect::<Vec<_>>(),
            // The capability it needs that isn't connected, or else its first, and the first it may use, as the screens
            // ask to connect one.
            "needs_source": needs_source,
            "optional_source": optional_source,
            "needs_capability": needs_capability,
            "optional_capability": optional_capability,
            "language": pack.language,
            "to_review": to_review,
            "source_ready": source_ready,
            "connected_sources": connected_sources,
            "types": types,
            "actions": actions,
            "flags": flags,
            "agents": serde_json::to_value(app.get("agents")).unwrap_or(Value::Null),
            "installed": was.map(|a| json!({ "version": a["version"], "change": a["change"], "by": a["installed_by"], "types": a["types"], "links": a["links"], "taken_over": a["taken_over"] })),
            // The version it can be updated from and to, when the pack is newer than what's installed.
            "update": update,
            "in_review": waiting,
            "problems": problems,
            "custom": if custom.is_null() { Value::Null } else { custom },
        }));
    }
    json!({ "apps": apps })
}
