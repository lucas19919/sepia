//! Live updates: the notices that say something changed. A notice holds a kind and at most a type's name, never a
//! record's id, a value or a count. A change to one record also carries its level on the channel, so nobody cleared
//! for less is told. The level never goes to a browser.

use postgres::GenericClient;
use serde_json::{Value, json};

/// The Postgres channel notices go on.
pub const CHANNEL: &str = "sepia_events";

/// What changed: a type's records, the Decisions queue, a record's notes, an action's run, the apps installed, or
/// the work Sepia is doing in the background, which the screen reads again with `working`.
pub const KINDS: [&str; 6] = ["records", "decisions", "notes", "runs", "apps", "work"];

/// The longest a type's name may be in a notice. Anything longer isn't one of the model's names.
const LONGEST_TYPE: usize = 128;

/// A notice, as it's sent on the channel and to the browser: `{"kind": ..., "type": ...}`, with `type` left out when
/// the change isn't about one type's records.
pub fn payload(kind: &str, ty: Option<&str>) -> String {
    match ty {
        Some(ty) => json!({ "kind": kind, "type": ty }).to_string(),
        None => json!({ "kind": kind }).to_string(),
    }
}

/// Whether a type's name could be one, as the model names types: letters, digits and underscores.
fn plain_name(ty: &str) -> bool {
    !ty.is_empty() && ty.len() <= LONGEST_TYPE && ty.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// A notice as the channel carries it.
#[derive(Debug, PartialEq)]
pub struct Notice {
    pub kind: String,
    pub ty: Option<String>,
    /// The level of the one record it's about, when it's about one.
    pub level: Option<i32>,
}

/// A notice read from the channel, only if it's exactly one: a known kind, and at most a type's plain name and a level,
/// with nothing else in it. Anything else is dropped, so nothing put on the channel by mistake reaches a browser.
pub fn parse(payload: &str) -> Option<Notice> {
    let value: Value = serde_json::from_str(payload).ok()?;
    let object = value.as_object()?;
    if object.keys().any(|k| k != "kind" && k != "type" && k != "level") {
        return None;
    }
    let kind = object.get("kind")?.as_str().filter(|k| KINDS.contains(k))?;
    let ty = match object.get("type") {
        None => None,
        Some(Value::String(ty)) if plain_name(ty) => Some(ty.clone()),
        Some(_) => return None,
    };
    let level = match object.get("level") {
        None => None,
        Some(level) => Some(level.as_i64().and_then(|l| i32::try_from(l).ok())?),
    };
    Some(Notice { kind: kind.to_string(), ty, level })
}

/// Sends a notice on the channel. In a transaction, Postgres sends it only when the transaction commits, and not at
/// all if it rolls back, so a notice never comes before the change it's about.
pub fn notify<C: GenericClient>(client: &mut C, kind: &str, ty: Option<&str>) -> Result<(), postgres::Error> {
    notify_at(client, kind, ty, None)
}

/// Sends a notice about one record at `level`, which only those cleared for it are told.
pub fn notify_at<C: GenericClient>(client: &mut C, kind: &str, ty: Option<&str>, level: Option<i32>) -> Result<(), postgres::Error> {
    debug_assert!(KINDS.contains(&kind), "a notice's kind is one of KINDS");
    let mut notice = json!({ "kind": kind });
    if let Some(ty) = ty {
        notice["type"] = json!(ty);
    }
    if let Some(level) = level {
        notice["level"] = json!(level);
    }
    client.execute("SELECT pg_notify($1, $2)", &[&CHANNEL, &notice.to_string()])?;
    Ok(())
}

/// What's sent on the channel when an account's access ends, so every server ends that account's streams at once:
/// `{"revoked": ...}` with the account's id. It's never passed to a browser.
pub fn revoked_payload(actor: &str) -> String {
    json!({ "revoked": actor }).to_string()
}

/// The account whose access ended, if the payload is exactly that notice.
pub fn parse_revoked(payload: &str) -> Option<String> {
    let value: Value = serde_json::from_str(payload).ok()?;
    let object = value.as_object()?;
    if object.len() != 1 {
        return None;
    }
    object.get("revoked")?.as_str().filter(|id| !id.is_empty() && id.len() <= 256).map(str::to_string)
}

/// Tells every server an account's access ended. In a transaction, it's sent only once that commits.
pub fn notify_revoked<C: GenericClient>(client: &mut C, actor: &str) -> Result<(), postgres::Error> {
    client.execute("SELECT pg_notify($1, $2)", &[&CHANNEL, &revoked_payload(actor)])?;
    Ok(())
}

/// What's sent on the channel when a sync commits a model version, so every server reloads without polling on each
/// HTTP request: `{"model": ...}` with the version hash. Never passed to a browser.
pub fn model_payload(version: &str) -> String {
    json!({ "model": version }).to_string()
}

/// The model version a sync committed, if the payload is exactly that notice.
pub fn parse_model(payload: &str) -> Option<String> {
    let value: Value = serde_json::from_str(payload).ok()?;
    let object = value.as_object()?;
    if object.len() != 1 {
        return None;
    }
    object.get("model")?.as_str().filter(|v| !v.is_empty() && v.len() <= 64).map(str::to_string)
}

/// Tells every server a sync committed this model version. In a transaction, it's sent only once that commits.
pub fn notify_model<C: GenericClient>(client: &mut C, version: &str) -> Result<(), postgres::Error> {
    client.execute("SELECT pg_notify($1, $2)", &[&CHANNEL, &model_payload(version)])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_ended_account_is_only_its_id_and_never_a_notice() {
        assert_eq!(parse_revoked(&revoked_payload("dana")), Some("dana".to_string()));
        assert_eq!(parse(&revoked_payload("dana")), None);
        assert_eq!(parse_revoked(&payload("records", Some("Deal"))), None);
        assert_eq!(parse_revoked(r#"{"revoked":"dana","kind":"records"}"#), None);
        assert_eq!(parse_model(&model_payload("abc123")), Some("abc123".to_string()));
        assert_eq!(parse(&model_payload("abc123")), None);
        assert_eq!(parse_revoked(&model_payload("abc123")), None);
    }

    #[test]
    fn a_notice_is_only_a_kind_and_a_type() {
        let notice = |kind: &str, ty: Option<&str>, level| Some(Notice { kind: kind.to_string(), ty: ty.map(str::to_string), level });
        assert_eq!(parse(&payload("records", Some("Deal"))), notice("records", Some("Deal"), None));
        assert_eq!(parse(&payload("apps", None)), notice("apps", None, None));
        assert_eq!(parse(&payload("work", None)), notice("work", None, None));
        assert_eq!(parse(r#"{"kind":"records","type":"Deal","level":2}"#), notice("records", Some("Deal"), Some(2)));
        assert_eq!(parse(r#"{"kind":"records","type":"Deal","level":"high"}"#), None);
        // Anything more, an unknown kind, or a type that isn't a plain name is dropped.
        assert_eq!(parse(r#"{"kind":"records","type":"Deal","id":"7"}"#), None);
        assert_eq!(parse(r#"{"kind":"secrets"}"#), None);
        assert_eq!(parse(r#"{"kind":"records","type":"Deal/7"}"#), None);
        assert_eq!(parse(r#"{"kind":"records","type":7}"#), None);
        assert_eq!(parse("not json"), None);
    }
}
