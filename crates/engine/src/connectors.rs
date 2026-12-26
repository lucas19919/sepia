//! The connector registry: every connector the worker runs, and every system Build's Connect shows,
//! declared once here. Connect's tiles, the sources a login can be given for, the presets a connector reads, the app
//! sources a sealed login stands in for, and the worker's own list of readers all come from it, so adding a kind of
//! system is one manifest here and its connector in `connectors/`, with no new screen code.
//!
//! A connector's manifest says what it reads, what its login looks like, whether it reads a source's tables, the
//! capabilities it meets (`blob_store`, `mailbox`, as a pack asks for them in language `0.2`), and the verbs it speaks.
//! Every connector speaks the same verbs (`VERBS`): `discover`, `read_changes`, `stream`, `watch`, `write`, `probe`
//! and, optionally, `provision`. `connectors/sepia_connectors/base.py` has the same list, and the worker's `connect`
//! suite checks each Python connector declares the verbs its manifest says.
//!
//! A system is one tile: its name, logo or glyph, kind and size on the board, and, when it's live, the connector it's
//! read with, its preset, the source it starts as, the app whose source it signs in for, and its login's fields. A
//! system with no connector is coming soon. Nothing here is secret: a login's fields are only their names and labels.
//!
//! The registry is read through `Engine::call`, as the `connectors` tool, and in the `sources` tool's answer, both on
//! the audit log.

use serde_json::{Value, json};

/// The verbs every connector speaks, in this order. `watch` and `provision` may be declared and do nothing yet.
pub const VERBS: [&str; 7] = ["discover", "read_changes", "stream", "watch", "write", "probe", "provision"];

/// The kinds of system on Connect's board, each a filter.
pub const KINDS: [&str; 10] = ["crm", "billing", "finance", "erp", "lake", "db", "files", "mail", "services", "backups"];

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
}

/// How a live system signs in: its fields, each `(name, label)`, the ones that may be left empty, a choice between a
/// few ways, `(name, label, options)` with the first chosen at first, and its secret's, typed hidden.
pub struct Login {
    pub fields: &'static [(&'static str, &'static str)],
    pub optional: &'static [&'static str],
    pub choice: Option<(&'static str, &'static str, &'static [(&'static str, &'static str)])>,
    pub secret: Option<(&'static str, &'static str)>,
}

/// One system on Connect's board.
pub struct System {
    pub id: &'static str,
    pub name: &'static str,
    /// Its logo, `/logos/<logo>.svg`, or else a glyph: `file`, `shield`, `cloud`, `server`, `mail` or `webhook`.
    pub logo: Option<&'static str>,
    pub glyph: Option<&'static str>,
    pub kind: &'static str,
    /// `big` or `wide` on the board when nothing is filtered.
    pub size: Option<&'static str>,
    /// The connector it's read with. None: coming soon.
    pub connector: Option<&'static str>,
    /// A ready kind of its connector's system, such as `webdav` for the lake connector.
    pub preset: Option<&'static str>,
    /// The source's name it starts as.
    pub source: Option<&'static str>,
    /// The app whose own source this login is for, and its name: the sheet signs in, and installing the app adds the
    /// source.
    pub app: Option<(&'static str, &'static str)>,
    pub login: Option<Login>,
}

const fn soon(id: &'static str, name: &'static str, logo: &'static str, kind: &'static str, size: Option<&'static str>) -> System {
    System { id, name, logo: Some(logo), glyph: None, kind, size, connector: None, preset: None, source: None, app: None, login: None }
}

const DATABASE: Login = Login { fields: &[("host", "Host"), ("database", "Database"), ("user", "User")], optional: &[], choice: None, secret: Some(("password", "Password")) };
const FOLDER: Login = Login { fields: &[("folder", "Folder")], optional: &[], choice: None, secret: None };
const DRIVE: Option<(&str, &str)> = Some(("drive", "Drive"));
const EMAIL: Option<(&str, &str)> = Some(("email", "Email"));
const BACKUPS: Option<(&str, &str)> = Some(("backups", "Backups"));
const BACKUP_SFTP: Login = Login {
    fields: &[("host", "Host"), ("prefix", "Folder"), ("user", "User"), ("host_key", "Host key")],
    optional: &["prefix"],
    choice: None,
    secret: Some(("password", "Password")),
};

/// Every connector the worker runs. The readers come first, in the order `sepia-worker check-source` lists them.
pub const CONNECTORS: &[Manifest] = &[
    Manifest { name: "postgres", reads: "A Postgres database's tables", login: "postgresql://USER:PASSWORD@HOST:5432/DATABASE", needs_entities: false, reads_tables: true, meets: &[], verbs: &["discover", "read_changes", "probe"] },
    Manifest { name: "stripe", reads: "Stripe's customers, invoices and payments, in test mode", login: "sk_test_… or rk_test_…", needs_entities: false, reads_tables: true, meets: &[], verbs: &["discover", "read_changes", "write", "probe"] },
    Manifest { name: "salesforce", reads: "A Salesforce org's objects", login: "https://ORG.my.salesforce.com?access_token=TOKEN", needs_entities: false, reads_tables: true, meets: &[], verbs: &["discover", "read_changes", "write", "probe"] },
    Manifest { name: "hubspot", reads: "HubSpot's contacts, companies and deals with your own fields, and their notes, calls, tasks and meetings", login: "https://api.hubapi.com?token=TOKEN", needs_entities: false, reads_tables: true, meets: &[], verbs: &["discover", "read_changes", "probe"] },
    Manifest { name: "mysql", reads: "A MySQL database's tables, read-only, over verified TLS", login: "mysql://USER:PASSWORD@HOST:3306/DATABASE", needs_entities: false, reads_tables: true, meets: &[], verbs: &["discover", "read_changes", "probe"] },
    Manifest { name: "mssql", reads: "A SQL Server database's tables, read-only, over verified TLS", login: "mssql://USER:PASSWORD@HOST:1433/DATABASE", needs_entities: false, reads_tables: true, meets: &[], verbs: &["discover", "read_changes", "probe"] },
    Manifest { name: "rest", reads: "Any REST API, by the entities you list", login: "https://HOST?key=KEY", needs_entities: true, reads_tables: true, meets: &[], verbs: &["discover", "read_changes", "write", "probe"] },
    Manifest { name: "files", reads: "Excel, CSV, JSON and Parquet files in a folder, on Sepia's server or in a file store, each file or sheet a table", login: "/path/to/folder, or a file store's login", needs_entities: false, reads_tables: true, meets: &[], verbs: &["discover", "read_changes", "probe"] },
    Manifest {
        name: "lake",
        reads: "Files and folders in a connected file store (S3, WebDAV, SFTP, Google Drive, OneDrive), never their contents",
        login: "https://ENDPOINT/BUCKET?key=KEY&secret=SECRET",
        needs_entities: false,
        reads_tables: true,
        meets: &["blob_store"],
        verbs: &["discover", "read_changes", "stream", "write", "probe"],
    },
    Manifest { name: "mail", reads: "A mailbox's messages, and sends from it", login: "smtp://USER:PASSWORD@HOST:587?from=ADDRESS&imap=993", needs_entities: false, reads_tables: false, meets: &["mailbox"], verbs: &["discover", "read_changes", "write", "probe"] },
    Manifest { name: "webhook", reads: "Nothing: an outside service actions call", login: "https://HOST/PATH?auth=bearer&token=TOKEN", needs_entities: false, reads_tables: false, meets: &[], verbs: &["discover", "read_changes", "write", "probe"] },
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
    },
];

/// Connect's board, in the order it shows, with SFTP beside the other file stores.
pub const SYSTEMS: &[System] = &[
    System {
        id: "salesforce",
        name: "Salesforce",
        logo: Some("salesforce"),
        glyph: None,
        kind: "crm",
        size: Some("big"),
        connector: Some("salesforce"),
        preset: None,
        source: Some("salesforce"),
        app: None,
        login: Some(Login { fields: &[("address", "Address")], optional: &[], choice: None, secret: Some(("token", "Access token")) }),
    },
    soon("sap", "SAP S/4HANA", "sap", "erp", Some("big")),
    soon("databricks", "Databricks", "databricks", "lake", Some("big")),
    System {
        id: "stripe",
        name: "Stripe",
        logo: Some("stripe"),
        glyph: None,
        kind: "billing",
        size: Some("wide"),
        connector: Some("stripe"),
        preset: None,
        source: Some("billing"),
        app: Some(("subscriptions", "Subscriptions")),
        login: Some(Login { fields: &[], optional: &[], choice: None, secret: Some(("key", "Test key")) }),
    },
    System { id: "postgres", name: "PostgreSQL", logo: Some("postgres"), glyph: None, kind: "db", size: Some("wide"), connector: Some("postgres"), preset: None, source: Some("postgres"), app: None, login: Some(DATABASE) },
    soon("snowflake", "Snowflake", "snowflake", "lake", Some("wide")),
    System {
        id: "hubspot",
        name: "HubSpot",
        logo: Some("hubspot"),
        glyph: None,
        kind: "crm",
        size: None,
        connector: Some("hubspot"),
        preset: None,
        source: Some("hubspot"),
        app: None,
        login: Some(Login { fields: &[], optional: &[], choice: None, secret: Some(("token", "Access token")) }),
    },
    soon("dynamics", "Dynamics 365", "microsoft", "crm", None),
    soon("pipedrive", "Pipedrive", "pipedrive", "crm", None),
    soon("zendesk", "Zendesk", "zendesk", "crm", None),
    soon("jira", "Jira", "jira", "crm", None),
    soon("bc", "Business Central", "microsoft", "erp", None),
    soon("odoo", "Odoo", "odoo", "erp", None),
    soon("datev", "DATEV", "datev", "finance", None),
    soon("quickbooks", "QuickBooks", "quickbooks", "finance", None),
    soon("xero", "Xero", "xero", "finance", None),
    soon("shopify", "Shopify", "shopify", "finance", None),
    soon("bigquery", "BigQuery", "bigquery", "lake", None),
    soon("redshift", "Redshift", "redshift", "lake", None),
    System { id: "sqlserver", name: "SQL Server", logo: Some("microsoft"), glyph: None, kind: "db", size: None, connector: Some("mssql"), preset: None, source: Some("sqlserver"), app: None, login: Some(DATABASE) },
    System { id: "mysql", name: "MySQL", logo: Some("mysql"), glyph: None, kind: "db", size: None, connector: Some("mysql"), preset: None, source: Some("mysql"), app: None, login: Some(DATABASE) },
    soon("oracle", "Oracle", "oracle", "db", None),
    System {
        id: "s3",
        name: "Amazon S3",
        logo: Some("s3"),
        glyph: None,
        kind: "files",
        size: None,
        connector: Some("lake"),
        preset: None,
        source: Some("lake"),
        app: DRIVE,
        login: Some(Login { fields: &[("address", "Address"), ("bucket", "Bucket"), ("prefix", "Folder"), ("key", "Access key")], optional: &["prefix"], choice: None, secret: Some(("secret", "Secret key")) }),
    },
    System {
        id: "webdav",
        name: "WebDAV",
        logo: None,
        glyph: Some("cloud"),
        kind: "files",
        size: None,
        connector: Some("lake"),
        preset: Some("webdav"),
        source: Some("lake"),
        app: DRIVE,
        login: Some(Login { fields: &[("address", "Address"), ("user", "User")], optional: &[], choice: None, secret: Some(("password", "Password")) }),
    },
    System {
        id: "sftp",
        name: "SFTP",
        logo: None,
        glyph: Some("server"),
        kind: "files",
        size: None,
        connector: Some("lake"),
        preset: Some("sftp"),
        source: Some("lake"),
        app: DRIVE,
        login: Some(Login {
            fields: &[("host", "Host"), ("prefix", "Folder"), ("user", "User"), ("host_key", "Host key")],
            optional: &["prefix"],
            choice: None,
            secret: Some(("password", "Password")),
        }),
    },
    System {
        id: "google_drive",
        name: "Google Drive",
        logo: Some("google"),
        glyph: None,
        kind: "files",
        size: None,
        connector: Some("lake"),
        preset: Some("google_drive"),
        source: Some("lake"),
        app: DRIVE,
        login: Some(Login { fields: &[("folder", "Folder ID")], optional: &["folder"], choice: None, secret: Some(("token", "Access token")) }),
    },
    System {
        id: "onedrive",
        name: "OneDrive",
        logo: Some("microsoft"),
        glyph: None,
        kind: "files",
        size: None,
        connector: Some("lake"),
        preset: Some("onedrive"),
        source: Some("lake"),
        app: DRIVE,
        login: Some(Login { fields: &[("folder", "Folder"), ("drive_id", "Drive ID")], optional: &["folder", "drive_id"], choice: None, secret: Some(("token", "Access token")) }),
    },
    System {
        id: "mailbox",
        name: "IMAP / JMAP",
        logo: None,
        glyph: Some("mail"),
        kind: "mail",
        size: None,
        connector: Some("mail"),
        preset: None,
        source: Some("mailbox"),
        app: EMAIL,
        login: Some(Login { fields: &[("address", "Address"), ("server", "Mail server"), ("user", "Account")], optional: &["server", "user"], choice: None, secret: Some(("password", "Password or app password")) }),
    },
    System {
        id: "gmail",
        name: "Gmail",
        logo: Some("google"),
        glyph: None,
        kind: "mail",
        size: None,
        connector: Some("mail"),
        preset: Some("gmail"),
        source: Some("mailbox"),
        app: EMAIL,
        login: Some(Login { fields: &[("address", "Address")], optional: &[], choice: None, secret: Some(("token", "Access token")) }),
    },
    System {
        id: "m365",
        name: "Microsoft 365",
        logo: Some("microsoft"),
        glyph: None,
        kind: "mail",
        size: None,
        connector: Some("mail"),
        preset: Some("m365"),
        source: Some("mailbox"),
        app: EMAIL,
        login: Some(Login { fields: &[("address", "Address")], optional: &[], choice: None, secret: Some(("token", "Access token")) }),
    },
    // Sheets kept in a drive, each a table of a source of its own, read again when it changes. The folder has to be
    // named, so only the lists somebody chose are read as tables.
    System {
        id: "sheets",
        name: "Google Sheets",
        logo: Some("sheets"),
        glyph: None,
        kind: "files",
        size: None,
        connector: Some("files"),
        preset: Some("google_drive"),
        source: Some("sheets"),
        app: None,
        login: Some(Login { fields: &[("folder", "Folder ID")], optional: &[], choice: None, secret: Some(("token", "Access token")) }),
    },
    System {
        id: "excel",
        name: "Excel in OneDrive",
        logo: Some("microsoft"),
        glyph: None,
        kind: "files",
        size: None,
        connector: Some("files"),
        preset: Some("onedrive"),
        source: Some("excel"),
        app: None,
        login: Some(Login { fields: &[("folder", "Folder"), ("drive_id", "Drive ID")], optional: &["drive_id"], choice: None, secret: Some(("token", "Access token")) }),
    },
    System { id: "files", name: "Files", logo: None, glyph: Some("file"), kind: "files", size: None, connector: Some("files"), preset: None, source: Some("files"), app: None, login: Some(FOLDER) },
    System {
        id: "rest",
        name: "JSON API",
        logo: Some("json"),
        glyph: None,
        kind: "files",
        size: None,
        connector: Some("rest"),
        preset: None,
        source: Some("api"),
        app: None,
        login: Some(Login { fields: &[("address", "Address")], optional: &[], choice: None, secret: Some(("key", "Key")) }),
    },
    System {
        id: "webhook",
        name: "Webhook",
        logo: None,
        glyph: Some("webhook"),
        kind: "services",
        size: None,
        connector: Some("webhook"),
        preset: None,
        source: Some("delivery"),
        app: Some(("web_delivery", "Web delivery")),
        login: Some(Login {
            fields: &[("address", "Address")],
            optional: &[],
            choice: Some(("auth", "Signing", &[("bearer", "Bearer token"), ("hmac", "HMAC signature")])),
            secret: Some(("token", "Token")),
        }),
    },
    System {
        id: "backup_s3",
        name: "Bucket for backups",
        logo: None,
        glyph: Some("cloud"),
        kind: "backups",
        size: None,
        connector: Some("restic"),
        preset: Some("s3"),
        source: Some("backup"),
        app: BACKUPS,
        login: Some(Login {
            fields: &[("address", "Address"), ("bucket", "Bucket"), ("prefix", "Folder"), ("region", "Region"), ("key", "Access key")],
            optional: &["prefix", "region"],
            choice: None,
            secret: Some(("secret", "Secret key")),
        }),
    },
    System { id: "backup_sftp", name: "NAS or server over SFTP", logo: None, glyph: Some("server"), kind: "backups", size: None, connector: Some("restic"), preset: Some("sftp"), source: Some("backup"), app: BACKUPS, login: Some(BACKUP_SFTP) },
    System { id: "backup_storagebox", name: "Hetzner Storage Box", logo: None, glyph: Some("server"), kind: "backups", size: None, connector: Some("restic"), preset: Some("storagebox"), source: Some("backup"), app: BACKUPS, login: Some(BACKUP_SFTP) },
    System {
        id: "backup_webdav",
        name: "WebDAV folder for backups",
        logo: None,
        glyph: Some("cloud"),
        kind: "backups",
        size: None,
        connector: Some("restic"),
        preset: Some("webdav"),
        source: Some("backup"),
        app: BACKUPS,
        login: Some(Login { fields: &[("address", "Address"), ("user", "User")], optional: &[], choice: None, secret: Some(("password", "Password")) }),
    },
    System { id: "opensanctions", name: "OpenSanctions", logo: None, glyph: Some("shield"), kind: "files", size: None, connector: Some("files"), preset: Some("opensanctions"), source: Some("sanctions"), app: None, login: Some(FOLDER) },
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

/// Whether `preset` is a ready kind of system `connector` reads, as a source.
pub fn is_preset(preset: &str, connector: &str) -> bool {
    SYSTEMS.iter().any(|s| s.preset == Some(preset) && s.connector == Some(connector) && manifest(connector).is_some_and(|m| m.reads_tables))
}

/// The sources apps add, each with its connector, whose sealed login a tile on the board stands in for until the app
/// is installed: Drive's file store, Email's mailbox, Subscriptions' Stripe and Web delivery's service.
pub fn app_sources() -> Vec<(&'static str, &'static str)> {
    let mut out: Vec<(&str, &str)> = Vec::new();
    for system in SYSTEMS.iter().filter(|s| s.app.is_some()) {
        if let (Some(source), Some(connector)) = (system.source, system.connector)
            && !out.contains(&(source, connector))
        {
            out.push((source, connector));
        }
    }
    out
}

fn login_json(login: &Login) -> Value {
    json!({
        "fields": login.fields.iter().map(|(f, l)| json!([f, l])).collect::<Vec<_>>(),
        "optional": login.optional,
        "choice": login.choice.map(|(f, l, options)| json!([f, l, options.iter().map(|(v, l)| json!([v, l])).collect::<Vec<_>>()])),
        "secret": login.secret.map(|(f, l)| json!([f, l])),
    })
}

/// The system on Connect's board that's read with this connector and preset.
pub fn system_id(connector: &str, preset: Option<&str>) -> Option<&'static str> {
    SYSTEMS.iter().find(|s| s.connector == Some(connector) && s.preset == preset).map(|s| s.id)
}

/// Connect's board, as the screen draws it.
pub fn systems() -> Value {
    json!(SYSTEMS
        .iter()
        .map(|s| json!({
            "id": s.id,
            "name": s.name,
            "logo": s.logo,
            "glyph": s.glyph,
            "kind": s.kind,
            "size": s.size,
            "live": s.connector.is_some(),
            "connector": s.connector,
            "preset": s.preset,
            "source": s.source,
            "app": s.app.map(|(a, _)| a),
            "app_name": s.app.map(|(_, n)| n),
            "meets": s.connector.and_then(manifest).map(|m| m.meets).unwrap_or(&[]),
            "login": s.login.as_ref().map(login_json),
            "sign_in": s.connector.map(|c| crate::signing_in::offered(c, s.preset, s.login.as_ref().map(|l| l.fields).unwrap_or(&[]))),
        }))
        .collect::<Vec<_>>())
}

/// The connectors, as the screen and the worker read them.
pub fn connectors() -> Value {
    json!(CONNECTORS
        .iter()
        .map(|m| json!({
            "name": m.name,
            "reads": m.reads,
            "login": m.login,
            "needs_entities": m.needs_entities,
            "reads_tables": m.reads_tables,
            "meets": m.meets,
            "verbs": m.verbs,
        }))
        .collect::<Vec<_>>())
}

/// The only hosts a system's login goes to, as a sealing link names them. Empty where the person types the host
/// themselves, such as a database's or a file store's, which is then the only one it goes to.
pub fn fixed_hosts(system: &str) -> &'static [&'static str] {
    match system {
        "stripe" => &["api.stripe.com"],
        "hubspot" => &["api.hubapi.com"],
        "salesforce" => &["*.salesforce.com"],
        "gmail" => &["gmail.googleapis.com"],
        "m365" | "onedrive" | "excel" => &["graph.microsoft.com"],
        "google_drive" | "sheets" => &["www.googleapis.com"],
        _ => &[],
    }
}

/// The whole registry: the verbs, the kinds, the connectors and the board.
pub fn registry() -> Value {
    json!({ "verbs": VERBS, "kinds": KINDS, "connectors": connectors(), "systems": systems() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn every_system_and_connector_is_declared_whole() {
        let mut ids = BTreeSet::new();
        for system in SYSTEMS {
            assert!(ids.insert(system.id), "{} is on the board twice", system.id);
            assert!(KINDS.contains(&system.kind), "{}: {}", system.id, system.kind);
            assert!(system.logo.is_some() != system.glyph.is_some(), "{} has a logo or a glyph, not both", system.id);
            assert!(system.glyph.is_none_or(|g| ["file", "shield", "cloud", "server", "mail", "webhook"].contains(&g)), "{}", system.id);
            assert!(system.size.is_none_or(|s| ["big", "wide"].contains(&s)), "{}", system.id);
            if let Some(logo) = system.logo {
                let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../app/public/logos").join(format!("{logo}.svg"));
                assert!(file.is_file(), "{} has no logo at {}", system.id, file.display());
            }
            match system.connector {
                Some(connector) => {
                    assert!(manifest(connector).is_some(), "{} names a connector there isn't: {connector}", system.id);
                    assert!(system.source.is_some_and(crate::sources::is_a_plain_name), "{} starts as a plain source name", system.id);
                    let login = system.login.as_ref().unwrap_or_else(|| panic!("{} is live with no login", system.id));
                    for optional in login.optional {
                        assert!(login.fields.iter().any(|(f, _)| f == optional), "{}: {optional}", system.id);
                    }
                }
                None => assert!(system.preset.is_none() && system.source.is_none() && system.app.is_none() && system.login.is_none(), "{} is coming soon", system.id),
            }
        }
        for manifest in CONNECTORS {
            assert!(!manifest.verbs.is_empty() && manifest.verbs.iter().all(|v| VERBS.contains(v)), "{}", manifest.name);
            // In the registry's own order, and with the three every connector speaks.
            let ordered: Vec<&str> = VERBS.iter().copied().filter(|v| manifest.verbs.contains(v)).collect();
            assert_eq!(ordered, manifest.verbs, "{}", manifest.name);
            for verb in ["discover", "read_changes", "probe"] {
                assert!(manifest.verbs.contains(&verb), "{} doesn't speak {verb}", manifest.name);
            }
            assert!(manifest.meets.iter().all(|c| ["mailbox", "blob_store", "calendar_store", "backup_store"].contains(c)), "{}", manifest.name);
        }
        // Every live system's connector is in the registry, and each connector has a system to connect it with.
        for manifest in CONNECTORS {
            assert!(SYSTEMS.iter().any(|s| s.connector == Some(manifest.name)), "{} has no tile", manifest.name);
        }
    }

    #[test]
    fn the_presets_and_app_sources_come_from_the_board() {
        for (preset, connector) in [("opensanctions", "files"), ("google_drive", "files"), ("onedrive", "files"), ("webdav", "lake"), ("sftp", "lake"), ("google_drive", "lake"), ("onedrive", "lake")] {
            assert!(is_preset(preset, connector), "{preset}");
        }
        // Mail's presets are signed in for Email, not read as a source's tables.
        assert!(!is_preset("gmail", "mail") && !is_preset("webdav", "files"));
        assert_eq!(app_sources(), [("billing", "stripe"), ("lake", "lake"), ("mailbox", "mail"), ("delivery", "webhook"), ("backup", "restic")]);
        assert_eq!(reader_names(), ["postgres", "stripe", "salesforce", "hubspot", "mysql", "mssql", "rest", "files", "lake"]);
    }

    /// The screen shows each label in the reader's language, from the app's German catalogue, so each has German there.
    #[test]
    fn every_label_has_its_german() {
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../app/src/i18n/de");
        let catalogue: String = std::fs::read_dir(&folder).unwrap().filter_map(|f| std::fs::read_to_string(f.ok()?.path()).ok()).collect();
        let mut words: BTreeSet<&str> = BTreeSet::new();
        for system in SYSTEMS {
            if let Some(login) = &system.login {
                words.extend(login.fields.iter().map(|(_, l)| *l));
                words.extend(login.secret.map(|(_, l)| l));
                if let Some((_, label, options)) = login.choice {
                    words.insert(label);
                    words.extend(options.iter().map(|(_, l)| *l));
                }
            }
        }
        words.insert("Files");
        // A catalogue's key is quoted, or bare when it's one plain word.
        let missing: Vec<&&str> = words.iter().filter(|w| !catalogue.contains(&format!("\"{w}\":")) && !catalogue.contains(&format!("
  {w}:"))).collect();
        assert!(missing.is_empty(), "add German for these to app/src/i18n/de/build.ts: {missing:?}");
    }
}
