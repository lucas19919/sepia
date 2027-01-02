//! Each connector the worker runs, declared once. `connectors/sepia_connectors/base.py` has the same verbs and
//! contract policy, and the worker's `connect` suite checks that the two agree. Nothing here is secret.

use serde_json::{Value, json};

/// The verbs every connector speaks, in this order.
pub const VERBS: [&str; 7] = ["discover", "read_changes", "stream", "watch", "write", "probe", "provision"];

/// One connector the worker runs (`connectors/sepia_connectors/<name>.py`).
pub struct Manifest {
    pub name: &'static str,
    /// What it reads, in a few words.
    pub reads: &'static str,
    /// What its login looks like, with no real value in it.
    pub login: &'static str,
    /// Whether it reads what it can do from a profile the person writes: which entities, at which paths.
    pub needs_entities: bool,
    /// Whether it reads a source's tables, so a source can be connected with it in Build. `mail` reads a mailbox's
    /// messages and `webhook` only calls out, so each signs in for its app instead.
    pub reads_tables: bool,
    /// The capabilities it meets, as a pack asks for them.
    pub meets: &'static [&'static str],
    /// The verbs it speaks, from `VERBS`.
    pub verbs: &'static [&'static str],
    /// Whether this connector supports watermark-based incremental reads (`read_changes`).
    pub incremental: bool,
    /// Client-side outbound request rate cap in requests per second, if the connector calls a rate-limited web API.
    pub rate_per_second: Option<u32>,
    /// Maximum retry attempts for transient connection or 429/5xx errors.
    pub max_attempts: u32,
}

impl Manifest {
    /// Contract summary exposed on `/api/manager/pipeline` (contains no login or stored values).
    pub fn contract_json(&self) -> Value {
        json!({
            "verbs": self.verbs,
            "incremental": self.incremental,
            "rate_per_second": self.rate_per_second,
            "max_attempts": self.max_attempts,
        })
    }
}

/// Every connector the worker runs. The readers come first, in the order `sepia-worker check-source` lists them.
pub const CONNECTORS: &[Manifest] = &[
    Manifest { name: "postgres", reads: "A Postgres database's tables", login: "postgresql://USER:PASSWORD@HOST:5432/DATABASE", needs_entities: false, reads_tables: true, meets: &[], verbs: &["discover", "read_changes", "probe"], incremental: true, rate_per_second: None, max_attempts: 3 },
    Manifest { name: "stripe", reads: "Stripe's customers, invoices and payments, in test mode", login: "sk_test_… or rk_test_…", needs_entities: false, reads_tables: true, meets: &[], verbs: &["discover", "read_changes", "write", "probe"], incremental: true, rate_per_second: Some(20), max_attempts: 5 },
    Manifest { name: "salesforce", reads: "A Salesforce org's objects", login: "https://ORG.my.salesforce.com?access_token=TOKEN", needs_entities: false, reads_tables: true, meets: &[], verbs: &["discover", "read_changes", "write", "probe"], incremental: true, rate_per_second: Some(15), max_attempts: 5 },
    Manifest { name: "hubspot", reads: "HubSpot's contacts, companies and deals with your own fields, and their notes, calls, tasks and meetings", login: "https://api.hubapi.com?token=TOKEN", needs_entities: false, reads_tables: true, meets: &[], verbs: &["discover", "read_changes", "probe"], incremental: true, rate_per_second: Some(8), max_attempts: 5 },
    Manifest { name: "shopify", reads: "A Shopify shop's customers, orders and their lines, products, variants, stock and locations", login: "https://SHOP.myshopify.com?client_id=ID&client_secret=SECRET", needs_entities: false, reads_tables: true, meets: &[], verbs: &["discover", "read_changes", "probe"], incremental: true, rate_per_second: Some(4), max_attempts: 5 },
    Manifest { name: "jira", reads: "A Jira site's issues with your own fields, its projects and its people", login: "https://SITE.atlassian.net?user=EMAIL&token=TOKEN", needs_entities: false, reads_tables: true, meets: &[], verbs: &["discover", "read_changes", "probe"], incremental: true, rate_per_second: Some(10), max_attempts: 5 },
    Manifest { name: "mysql", reads: "A MySQL database's tables, read-only, over verified TLS", login: "mysql://USER:PASSWORD@HOST:3306/DATABASE", needs_entities: false, reads_tables: true, meets: &[], verbs: &["discover", "read_changes", "probe"], incremental: true, rate_per_second: None, max_attempts: 3 },
    Manifest { name: "mssql", reads: "A SQL Server database's tables, read-only, over verified TLS", login: "mssql://USER:PASSWORD@HOST:1433/DATABASE", needs_entities: false, reads_tables: true, meets: &[], verbs: &["discover", "read_changes", "probe"], incremental: true, rate_per_second: None, max_attempts: 3 },
    Manifest { name: "snowflake", reads: "A Snowflake database's tables and views, only ever selected from", login: "https://ACCOUNT.snowflakecomputing.com/DATABASE?warehouse=WAREHOUSE&token=TOKEN", needs_entities: false, reads_tables: true, meets: &[], verbs: &["discover", "read_changes", "probe"], incremental: true, rate_per_second: None, max_attempts: 5 },
    Manifest { name: "rest", reads: "Any REST API, by the entities you list", login: "https://HOST?key=KEY", needs_entities: true, reads_tables: true, meets: &[], verbs: &["discover", "read_changes", "write", "probe"], incremental: true, rate_per_second: Some(10), max_attempts: 5 },
    Manifest { name: "files", reads: "Excel, CSV, JSON and Parquet files in a folder, on Sepia's server or in a file store, each file or sheet a table", login: "/path/to/folder, or a file store's login", needs_entities: false, reads_tables: true, meets: &[], verbs: &["discover", "read_changes", "probe"], incremental: true, rate_per_second: None, max_attempts: 3 },
    Manifest {
        name: "lake",
        reads: "Files and folders in a connected file store (S3, WebDAV, SFTP, Google Drive, OneDrive), never their contents",
        login: "https://ENDPOINT/BUCKET?key=KEY&secret=SECRET",
        needs_entities: false,
        reads_tables: true,
        meets: &["blob_store"],
        verbs: &["discover", "read_changes", "stream", "write", "probe"],
        incremental: false,
        rate_per_second: None,
        max_attempts: 5,
    },
    Manifest { name: "mail", reads: "A mailbox's messages, and sends from it", login: "smtp://USER:PASSWORD@HOST:587?from=ADDRESS&imap=993", needs_entities: false, reads_tables: false, meets: &["mailbox"], verbs: &["discover", "read_changes", "write", "probe"], incremental: true, rate_per_second: None, max_attempts: 3 },
    Manifest { name: "webhook", reads: "Nothing: an outside service actions call", login: "https://HOST/PATH?auth=bearer&token=TOKEN", needs_entities: false, reads_tables: false, meets: &[], verbs: &["discover", "read_changes", "write", "probe"], incremental: false, rate_per_second: None, max_attempts: 3 },
    // A backup destination: Backups sends its encrypted archives there with restic, and reads back the list of
    // what's kept, never what's in a backup. It signs in for the Backups app, so it isn't read as a source's tables.
    Manifest {
        name: "restic",
        reads: "The backups kept at a destination, by when and how big, never what's in them",
        login: "a bucket (S3, R2, B2), an SFTP server or a WebDAV folder, with its login",
        needs_entities: false,
        reads_tables: false,
        meets: &["backup_store"],
        verbs: &["discover", "read_changes", "probe"],
        incremental: false,
        rate_per_second: None,
        max_attempts: 3,
    },
];

/// A connector's manifest, by its name.
pub fn manifest(name: &str) -> Option<&'static Manifest> {
    CONNECTORS.iter().find(|m| m.name == name)
}

/// The connectors that read a source's tables.
pub fn readers() -> impl Iterator<Item = &'static Manifest> {
    CONNECTORS.iter().filter(|m| m.reads_tables)
}

/// The names of the connectors that read a source's tables.
pub fn reader_names() -> Vec<&'static str> {
    readers().map(|m| m.name).collect()
}

/// Computes a structured schema-drift diff between a source table's previous `(column, type)` list and its current one.
/// Reports only column names and type names (never row values). Column matching is case-insensitive.
pub fn diff_schema(before: &[(String, String)], after: &[(String, String)]) -> Vec<Value> {
    fn find<'a>(list: &'a [(String, String)], col: &str) -> Option<&'a (String, String)> {
        list.iter().find(|(c, _)| c.eq_ignore_ascii_case(col))
    }
    let mut changes = Vec::new();
    for (col, was_ty) in before {
        match find(after, col) {
            None => changes.push(json!({ "change": "removed", "column": col, "was": was_ty })),
            Some((_, now_ty)) if !now_ty.eq_ignore_ascii_case(was_ty) => {
                changes.push(json!({ "change": "type_changed", "column": col, "was": was_ty, "now": now_ty }));
            }
            Some(_) => {}
        }
    }
    for (col, now_ty) in after {
        if find(before, col).is_none() {
            changes.push(json!({ "change": "added", "column": col, "now": now_ty }));
        }
    }
    changes
}

/// A table's columns once the changes `diff_schema` gave are taken in.
pub fn with_changes(before: &[(String, String)], changes: &[Value]) -> Vec<(String, String)> {
    let mut columns = before.to_vec();
    for change in changes {
        let (Some(column), now) = (change["column"].as_str(), change["now"].as_str().unwrap_or_default()) else { continue };
        match change["change"].as_str() {
            Some("removed") => columns.retain(|(c, _)| !c.eq_ignore_ascii_case(column)),
            Some("type_changed") => columns.iter_mut().filter(|(c, _)| c.eq_ignore_ascii_case(column)).for_each(|(_, ty)| *ty = now.to_string()),
            _ => columns.push((column.to_string(), now.to_string())),
        }
    }
    columns
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schema_diff_detects_added_removed_and_type_changed_columns() {
        let before = vec![
            ("id".to_string(), "BIGINT".to_string()),
            ("email".to_string(), "VARCHAR".to_string()),
            ("legacy_flag".to_string(), "BOOLEAN".to_string()),
        ];
        let after = vec![
            ("ID".to_string(), "bigint".to_string()),
            ("email".to_string(), "INTEGER".to_string()),
            ("region".to_string(), "VARCHAR".to_string()),
        ];
        let diff = diff_schema(&before, &after);
        assert!(diff_schema(&with_changes(&before, &diff), &after).is_empty(), "taking the changes in leaves nothing changed");
        assert_eq!(
            diff,
            vec![
                json!({ "change": "type_changed", "column": "email", "was": "VARCHAR", "now": "INTEGER" }),
                json!({ "change": "removed", "column": "legacy_flag", "was": "BOOLEAN" }),
                json!({ "change": "added", "column": "region", "now": "VARCHAR" }),
            ]
        );
        assert!(diff_schema(&before, &before).is_empty());
    }
}
