//! Saved views: a list someone set up, with its columns, filter, sort, and the links it followed to get there. A view is
//! stored as the `query` it runs, never as what it gave, so it runs again through the guard each time it's opened, at
//! the clearance of whoever opens it. Views are each person's own until boards can be shared.

use crate::{Actor, Engine};
use serde_json::{Value, json};

const LONGEST_TITLE: usize = 120;

/// The parts of a `query` a view keeps. Paging isn't one of them.
const KEPT: [&str; 10] = ["type", "fields", "filter", "sort", "descending", "via", "flagged", "text", "ids", "ui"];

fn refused(code: &str, message: impl Into<String>) -> Value {
    json!({ "error": code, "message": message.into() })
}

/// The person's views, of one type or all of them.
pub fn list(engine: &mut Engine<'_>, actor: &Actor, of_type: Option<&str>) -> Value {
    let rows = engine.client.query(
        "SELECT id, title, type, spec FROM sepia.views WHERE owner = $1 AND ($2::text IS NULL OR type = $2) ORDER BY type, title, id",
        &[&actor.id, &of_type],
    );
    match rows {
        Ok(rows) => json!({
            "views": rows.iter().map(|r| json!({
                "id": r.get::<_, i64>(0),
                "title": r.get::<_, String>(1),
                "type": r.get::<_, String>(2),
                "query": r.get::<_, Value>(3),
            })).collect::<Vec<_>>()
        }),
        Err(_) => refused("failed", "The views couldn't be read."),
    }
}

/// Saves a view, once it has run for the person who saves it. Saving it goes on the audit log, and so does a refusal.
pub fn save(engine: &mut Engine<'_>, actor: &Actor, body: &Value) -> Value {
    // Trying it is a call of its own, so it runs before the change, which is made with its line on the record.
    let (title, ty, spec) = match checked(engine, actor, body) {
        Ok(checked) => checked,
        Err(refusal) => {
            return match engine.log_line(actor, "views.save", body, "refused") {
                Ok(()) => refusal,
                Err(_) => refused("audit_failed", "This change couldn't be put on the record, so it wasn't made. Tell whoever runs Sepia."),
            };
        }
    };
    engine.logged_change(actor, "views.save", body, |engine| {
        let (level, compartments) = (actor.clearance.level as i32, actor.clearance.compartments.iter().cloned().collect::<Vec<String>>());
        match engine.client.query_one(
            "INSERT INTO sepia.views (owner, title, type, spec, writer_level, writer_compartments) VALUES ($1, $2, $3, $4, $5, $6) RETURNING id",
            &[&actor.id, &title, &ty, &spec, &level, &compartments],
        ) {
            Ok(row) => json!({ "id": row.get::<_, i64>(0), "title": title, "type": ty, "query": spec }),
            Err(_) => refused("failed", "The view couldn't be saved."),
        }
    })
}

/// A view's title, type and the query it keeps, once it has run for the person saving it.
fn checked(engine: &mut Engine<'_>, actor: &Actor, body: &Value) -> Result<(String, String, Value), Value> {
    let title = body["title"].as_str().unwrap_or_default().trim().to_string();
    if title.is_empty() || title.chars().count() > LONGEST_TITLE {
        return Err(refused("bad_title", format!("A view needs a name of at most {LONGEST_TITLE} characters.")));
    }
    let Some(given) = body["query"].as_object() else { return Err(refused("bad_view", "A view is a query: a type, and its columns, filter and links.")) };
    let spec: serde_json::Map<String, Value> = given.iter().filter(|(k, v)| KEPT.contains(&k.as_str()) && !v.is_null()).map(|(k, v)| (k.clone(), v.clone())).collect();
    let Some(ty) = spec.get("type").and_then(Value::as_str).map(str::to_string) else { return Err(refused("bad_view", "A view needs a type.")) };
    // `ui` is how the app built the conditions, kept so the view reopens the same way. It's the app's own, so it's only
    // kept when small, and it isn't part of what runs.
    if spec.get("ui").is_some_and(|ui| !ui.is_object() || ui.to_string().len() > 8_000) {
        return Err(refused("bad_view", "A view's conditions are too long to keep."));
    }
    let spec = Value::Object(spec);
    let mut tried = spec.clone();
    if let Some(run) = tried.as_object_mut() {
        run.remove("ui");
    }
    tried["limit"] = json!(1);
    let result = engine.call(actor, "query", &tried);
    if let Some(message) = result.get("error").and(result["message"].as_str()) {
        return Err(refused("doesnt_run", format!("This view can't be saved, because it doesn't run: {message}")));
    }
    Ok((title, ty, spec))
}

/// Removes one of the person's own views, with its line on the audit log.
pub fn remove(engine: &mut Engine<'_>, actor: &Actor, id: i64) -> Value {
    engine.logged_change(actor, "views.remove", &json!({ "view": id }), |engine| match engine.client.execute("DELETE FROM sepia.views WHERE id = $1 AND owner = $2", &[&id, &actor.id]) {
        Ok(1) => json!({ "removed": id }),
        Ok(_) => refused("not_found", "There's no such view, or it isn't yours."),
        Err(_) => refused("failed", "The view couldn't be removed."),
    })
}
