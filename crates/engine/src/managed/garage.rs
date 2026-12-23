//! Garage (https://garagehq.deuxfleurs.fr), file storage on Sepia's own server, meeting `blob_store` and `backup_store`.
//! It runs as the `garage` Compose service in `deploy/prod/docker-compose.yml`, idle until a resource is turned
//! on, on the internal `managed` network: its S3 API on port 3900 and its admin API (v1) on 3903, which Sepia calls with the admin token
//! it made and wrote to Garage's key folder. Garage reads its RPC secret from there too.
//!
//! Provisioning a resource gives the one node its role the first time (a zone and the space the person chose), makes a
//! bucket `sepia-<name>` with that space as its quota, and a key that may read and write only that bucket. The key is
//! sealed as the source's login, for the `lake` connector over S3, and Garage's S3 host is pinned for that source. For
//! `backup_store` the key is sealed instead as the backup destination `backup_here`, which restic writes to.
//! Suspending takes the key's rights to the bucket away, keeping every file; resuming gives them back. Removing deletes
//! the key and keeps the bucket and its files, which whoever runs Sepia deletes with Garage's own tools if they mean to.

use super::{Admin, Login, Problem, Provisioned, Provisioner, Resource, Secret, Status, Step};
use serde_json::{Value, json};

pub struct Garage;

pub static GARAGE: Garage = Garage;

/// Where Garage's S3 API is on the internal network, as the `lake` connector reaches it.
pub const S3_HOST: &str = "garage";
pub const S3_PORT: u16 = 3900;

/// The region Garage answers to, as its `garage.toml` in deploy/prod/managed/ sets it.
pub const REGION: &str = "garage";

/// The space a resource gets when the person doesn't say, in gigabytes.
pub const DEFAULT_GB: u64 = 100;

const GB: u64 = 1_000_000_000;

/// The source a resource of each capability is read as.
fn source_for(name: &str) -> String {
    if name == "files" { "lake".to_string() } else { format!("managed_{name}") }
}

fn bucket_of(name: &str) -> String {
    format!("sepia-{}", name.replace('_', "-"))
}

fn gigabytes(settings: &Value) -> Result<u64, Problem> {
    match settings.get("gigabytes") {
        None | Some(Value::Null) => Ok(DEFAULT_GB),
        Some(v) => v.as_u64().filter(|g| (1..=1_000_000).contains(g)).ok_or_else(|| Problem::new("bad_space", "The space has to be a whole number of gigabytes, from 1.", "Give how much it may use, such as 200.")),
    }
}

fn bucket_id(admin: &Admin, bucket: &str) -> Result<Option<String>, Problem> {
    match admin.call("GET", &format!("/v1/bucket?globalAlias={bucket}"), None) {
        Ok(info) => Ok(info["id"].as_str().map(str::to_string)),
        Err(p) if p.code == "service_missing" => Ok(None),
        Err(p) => Err(p),
    }
}

fn key_id(resource: &Resource) -> Result<String, Problem> {
    resource.details["key_id"].as_str().map(str::to_string).ok_or_else(|| Problem::new("no_key", "Sepia has no record of this resource's key in Garage.", "Remove it and turn it on again."))
}

fn permit(admin: &Admin, resource: &Resource, allow: bool) -> Result<(), Problem> {
    let bucket = resource.details["bucket_id"].as_str().ok_or_else(|| Problem::new("no_bucket", "Sepia has no record of this resource's bucket.", "Remove it and turn it on again."))?;
    let body = json!({ "bucketId": bucket, "accessKeyId": key_id(resource)?, "permissions": { "read": true, "write": true, "owner": false } });
    admin.call("POST", if allow { "/v1/bucket/allow" } else { "/v1/bucket/deny" }, Some(&body)).map(|_| ())
}

impl Provisioner for Garage {
    fn kind(&self) -> &'static str {
        "garage"
    }

    fn name(&self) -> &'static str {
        "File storage on this server"
    }

    fn meets(&self) -> &'static [&'static str] {
        &["blob_store", "backup_store"]
    }

    fn address(&self) -> &'static str {
        "http://garage:3903"
    }

    fn secrets(&self) -> &'static [&'static str] {
        &["admin_token", "rpc_secret"]
    }

    fn provision(&self, admin: &Admin, name: &str, capability: &str, settings: &Value) -> Result<Provisioned, Problem> {
        let space = gigabytes(settings)? * GB;
        let status = admin.call("GET", "/v1/status", None)?;
        let node = status["node"].as_str().ok_or_else(|| Problem::new("service_unready", "Garage didn't say which node it is.", "Check Garage is the version deploy/prod/docker-compose.yml names."))?.to_string();
        let roles = status["layout"]["roles"].as_array().cloned().unwrap_or_default();
        // The first resource gives the node its role; a later one finds it there, and its space is only its quota.
        if !roles.iter().any(|r| r["id"] == node.as_str()) {
            let version = status["layout"]["version"].as_u64().unwrap_or(0);
            admin.call("POST", "/v1/layout", Some(&json!([{ "id": node, "zone": "sepia", "capacity": space, "tags": ["sepia"] }])))?;
            admin.call("POST", "/v1/layout/apply", Some(&json!({ "version": version + 1 })))?;
        }
        let bucket = bucket_of(name);
        let id = match bucket_id(admin, &bucket)? {
            Some(id) => id,
            None => admin.call("POST", "/v1/bucket", Some(&json!({ "globalAlias": bucket })))?["id"]
                .as_str()
                .ok_or_else(|| Problem::new("service_failed", "Garage made the bucket but didn't say its id.", "Try again."))?
                .to_string(),
        };
        admin.call("PUT", &format!("/v1/bucket?id={id}"), Some(&json!({ "quotas": { "maxSize": space, "maxObjects": null } })))?;
        let key = admin.call("POST", "/v1/key", Some(&json!({ "name": format!("sepia-{name}") })))?;
        let (Some(access), Some(secret)) = (key["accessKeyId"].as_str(), key["secretAccessKey"].as_str()) else {
            return Err(Problem::new("service_failed", "Garage made a key but didn't give it whole.", "Try again."));
        };
        admin.call("POST", "/v1/bucket/allow", Some(&json!({ "bucketId": id, "accessKeyId": access, "permissions": { "read": true, "write": true, "owner": false } })))?;
        let endpoint = format!("http://{S3_HOST}:{S3_PORT}");
        // Drive reads a bucket with the lake connector over S3; Backups sends to one with restic.
        let (source, connector, login) = if capability == "backup_store" {
            ("backup_here".to_string(), "restic", crate::backups::dest::Dest::managed(&endpoint, &bucket, access, secret).sealed_text())
        } else {
            (source_for(name), "lake", format!("{endpoint}/{bucket}?key={access}&secret={secret}&region={REGION}&managed=garage"))
        };
        Ok(Provisioned {
            details: json!({ "bucket": bucket, "bucket_id": id, "key_id": access, "space": space, "endpoint": format!("http://{S3_HOST}:{S3_PORT}") }),
            login: Some(Login { source, connector, how: "managed".to_string(), login: Secret::new(login), pin: Some((S3_HOST.to_string(), S3_PORT)) }),
        })
    }

    fn status(&self, admin: &Admin, resource: &Resource) -> Result<Status, Problem> {
        let health = admin.call("GET", "/v1/health", None)?;
        let healthy = health["status"].as_str().is_none_or(|s| s == "healthy");
        let mut details = json!({ "health": health["status"] });
        if let Some(id) = resource.details["bucket_id"].as_str() {
            let info = admin.call("GET", &format!("/v1/bucket?id={id}"), None)?;
            details["used"] = info["bytes"].clone();
            details["objects"] = info["objects"].clone();
            details["space"] = info["quotas"]["maxSize"].clone();
        }
        Ok(Status { healthy, details })
    }

    fn suspend(&self, admin: &Admin, resource: &Resource) -> Result<(), Problem> {
        permit(admin, resource, false)
    }

    fn resume(&self, admin: &Admin, resource: &Resource) -> Result<(), Problem> {
        permit(admin, resource, true)
    }

    fn remove(&self, admin: &Admin, resource: &Resource) -> Result<(), Problem> {
        match admin.call("DELETE", &format!("/v1/key?id={}", key_id(resource)?), None) {
            Ok(_) => Ok(()),
            Err(p) if p.code == "service_missing" => Ok(()),
            Err(p) => Err(p),
        }
    }

    fn probe(&self, admin: &Admin, resource: &Resource) -> Vec<Step> {
        let mut steps = Vec::new();
        match admin.call("GET", "/v1/health", None) {
            Ok(_) => steps.push(Step::passed("answers", "Starting")),
            Err(p) => {
                steps.push(Step::failed("answers", "Starting", p.fix));
                return steps;
            }
        }
        steps.push(Step::passed("key", "Sealing Sepia's account"));
        if resource.id == 0 {
            return steps;
        }
        match self.status(admin, resource) {
            Ok(s) if s.healthy => steps.push(Step::passed("ready", "Checking")),
            Ok(_) => steps.push(Step::failed("ready", "Checking", "Garage answers but isn't healthy. Look at its log on the server, with docker compose logs garage in deploy/prod/.")),
            Err(p) => steps.push(Step::failed("ready", "Checking", p.fix)),
        }
        steps
    }
}
