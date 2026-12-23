//! A backup destination's login: an S3-compatible bucket (Amazon S3, Cloudflare R2, Backblaze B2, Garage on this
//! server, or another), an SFTP server (a NAS, a Hetzner Storage Box) or a WebDAV folder. It's composed from the fields
//! a person types, sealed as the destination source's login for the `restic` connector, and opened only to run a
//! backup. Nothing here prints it: `Dest` has no `Debug` that shows a secret.

use crate::managed::Secret;
use serde_json::{Value, json};

pub enum Dest {
    S3 { endpoint: String, bucket: String, prefix: Option<String>, region: Option<String>, key: String, secret: Secret, managed: bool },
    Sftp { host: String, port: u16, path: String, user: String, password: Secret, host_key: String },
    Webdav { url: String, user: String, password: Secret },
}

/// The kinds of destination, as Backups' sheet and the registry's systems name them, each with its preset.
pub const KINDS: [&str; 5] = ["here", "s3", "sftp", "storagebox", "webdav"];

fn no(code: &str, message: impl Into<String>, fix: impl Into<String>) -> Value {
    json!({ "error": code, "message": message.into(), "fix": fix.into() })
}

fn field<'a>(login: &'a Value, name: &str, label: &str) -> Result<&'a str, Value> {
    login[name].as_str().map(str::trim).filter(|s| !s.is_empty()).ok_or_else(|| no("missing_field", format!("{label} is empty."), format!("Fill in {label}.")))
}

fn optional<'a>(login: &'a Value, name: &str) -> Option<&'a str> {
    login[name].as_str().map(str::trim).filter(|s| !s.is_empty())
}

fn plain(text: &str, label: &str) -> Result<(), Value> {
    if text.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(no("bad_field", format!("{label} has spaces or characters it can't have."), format!("Give {label} as one word.")));
    }
    Ok(())
}

/// The folder part of a path, with no `..`, given as it's joined to the store.
fn folder(text: &str, label: &str) -> Result<String, Value> {
    let trimmed = text.trim().trim_matches('/');
    if trimmed.split('/').any(|p| p == ".." || p == ".") || trimmed.chars().any(|c| c.is_control() || c == '\\') {
        return Err(no("bad_field", format!("{label} isn't a plain folder."), format!("Give {label} as folders joined by /, such as volume1/sepia-backups.")));
    }
    Ok(trimmed.to_string())
}

/// An `https://` address with a host and nothing after it but a path, or `http://` to Sepia's own Garage.
fn address(text: &str, label: &str, http_ok: bool) -> Result<String, Value> {
    let text = text.trim().trim_end_matches('/');
    let fix = format!("Give {label} as its https address, such as https://s3.eu-central-1.amazonaws.com.");
    let rest = text.strip_prefix("https://").or_else(|| if http_ok { text.strip_prefix("http://") } else { None }).ok_or_else(|| no("bad_field", format!("{label} isn't an https address."), fix.clone()))?;
    if rest.is_empty() || rest.contains(['?', '#', '@', ' ', '\\']) {
        return Err(no("bad_field", format!("{label} isn't a plain address."), fix));
    }
    Ok(text.to_string())
}

impl Dest {
    /// Composes a destination from what a person typed for a kind, checking each field.
    pub fn compose(kind: &str, login: &Value) -> Result<Dest, Value> {
        match kind {
            "s3" => {
                let endpoint = address(field(login, "address", "Address")?, "Address", false)?;
                let bucket = field(login, "bucket", "Bucket")?;
                plain(bucket, "Bucket")?;
                let prefix = optional(login, "prefix").map(|p| folder(p, "Folder")).transpose()?.filter(|p| !p.is_empty());
                let region = optional(login, "region").map(str::to_string);
                if let Some(r) = &region {
                    plain(r, "Region")?;
                }
                let key = field(login, "key", "Access key")?;
                plain(key, "Access key")?;
                let secret = field(login, "secret", "Secret key")?;
                Ok(Dest::S3 { endpoint, bucket: bucket.to_string(), prefix, region, key: key.to_string(), secret: Secret::new(secret), managed: false })
            }
            "sftp" | "storagebox" => {
                let given = field(login, "host", "Host")?;
                let default = if kind == "storagebox" { 23 } else { 22 };
                let (host, port) = match given.rsplit_once(':') {
                    Some((h, p)) if !h.contains(':') => (h, p.parse::<u16>().ok().filter(|p| *p > 0).ok_or_else(|| no("bad_field", "Host has a port that isn't a number.", "Give the host, with :port if it isn't the usual one."))?),
                    _ => (given, default),
                };
                let port = login["port"].as_u64().and_then(|p| u16::try_from(p).ok()).filter(|p| *p > 0).unwrap_or(port);
                plain(host, "Host")?;
                let path = folder(optional(login, "prefix").unwrap_or(""), "Folder")?;
                let user = field(login, "user", "User")?;
                plain(user, "User")?;
                let password = field(login, "password", "Password")?;
                let host_key = field(login, "host_key", "Host key")?.trim_end_matches('=').to_string();
                let ok = host_key.strip_prefix("SHA256:").is_some_and(|k| k.len() == 43 && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '/'));
                if !ok {
                    return Err(no("bad_field", "Host key isn't a server's SHA256 fingerprint.", "Give it as SHA256:…, as ssh-keyscan and ssh-keygen -lf on the server give it, or as the NAS or Storage Box shows it."));
                }
                Ok(Dest::Sftp { host: host.to_ascii_lowercase(), port, path, user: user.to_string(), password: Secret::new(password), host_key })
            }
            "webdav" => {
                let url = address(field(login, "address", "Address")?, "Address", false)?;
                let user = field(login, "user", "User")?;
                let password = field(login, "password", "Password")?;
                Ok(Dest::Webdav { url, user: user.to_string(), password: Secret::new(password) })
            }
            _ => Err(no("bad_kind", format!("`{kind}` isn't a kind of destination."), format!("Use one of: {}.", KINDS.join(", ")))),
        }
    }

    /// The login as it's sealed.
    pub fn sealed_text(&self) -> String {
        match self {
            Dest::S3 { endpoint, bucket, prefix, region, key, secret, managed } => {
                json!({ "backend": "s3", "endpoint": endpoint, "bucket": bucket, "prefix": prefix, "region": region, "key": key, "secret": secret.expose(), "managed": managed }).to_string()
            }
            Dest::Sftp { host, port, path, user, password, host_key } => {
                json!({ "backend": "sftp", "host": host, "port": port, "path": path, "user": user, "password": password.expose(), "host_key": host_key }).to_string()
            }
            Dest::Webdav { url, user, password } => json!({ "backend": "webdav", "url": url, "user": user, "password": password.expose() }).to_string(),
        }
    }

    /// The login as it was sealed.
    pub fn from_sealed(text: &str) -> Option<Dest> {
        let v: Value = serde_json::from_str(text).ok()?;
        let s = |k: &str| v[k].as_str().map(str::to_string);
        Some(match v["backend"].as_str()? {
            "s3" => Dest::S3 { endpoint: s("endpoint")?, bucket: s("bucket")?, prefix: s("prefix"), region: s("region"), key: s("key")?, secret: Secret::new(s("secret")?), managed: v["managed"] == true },
            "sftp" => Dest::Sftp { host: s("host")?, port: u16::try_from(v["port"].as_u64()?).ok()?, path: s("path").unwrap_or_default(), user: s("user")?, password: Secret::new(s("password")?), host_key: s("host_key")? },
            "webdav" => Dest::Webdav { url: s("url")?, user: s("user")?, password: Secret::new(s("password")?) },
            _ => return None,
        })
    }

    /// A destination at Sepia's own Garage, from the bucket and key its provisioner made.
    pub fn managed(endpoint: &str, bucket: &str, key: &str, secret: &str) -> Dest {
        Dest::S3 { endpoint: endpoint.to_string(), bucket: bucket.to_string(), prefix: None, region: Some(crate::managed::garage::REGION.to_string()), key: key.to_string(), secret: Secret::new(secret), managed: true }
    }

    /// rclone's name for how it's reached.
    pub fn backend(&self) -> &'static str {
        match self {
            Dest::S3 { .. } => "s3",
            Dest::Sftp { .. } => "sftp",
            Dest::Webdav { .. } => "webdav",
        }
    }

    /// The one host and port its login goes to, which production checks against the source's pin.
    pub fn host_port(&self) -> (String, u16) {
        let from_url = |url: &str| {
            let (scheme, rest) = url.split_once("://").unwrap_or(("https", url));
            let authority = rest.split('/').next().unwrap_or_default();
            let default = if scheme == "http" { 80 } else { 443 };
            match authority.rsplit_once(':') {
                Some((h, p)) if !h.contains(']') || h.ends_with(']') => (h.trim_matches(['[', ']']).to_ascii_lowercase(), p.parse().unwrap_or(default)),
                _ => (authority.to_ascii_lowercase(), default),
            }
        };
        match self {
            Dest::S3 { endpoint, .. } => from_url(endpoint),
            Dest::Webdav { url, .. } => from_url(url),
            Dest::Sftp { host, port, .. } => (host.clone(), *port),
        }
    }

    /// What tells two destinations apart, with no secret in it.
    pub fn identity(&self) -> String {
        match self {
            Dest::S3 { endpoint, bucket, prefix, .. } => format!("s3 {endpoint} {bucket} {}", prefix.clone().unwrap_or_default()),
            Dest::Sftp { host, port, path, user, .. } => format!("sftp {user}@{host}:{port}/{path}"),
            Dest::Webdav { url, user, .. } => format!("webdav {user}@{url}"),
        }
    }

    /// How a screen says where it is, with no secret: "SFTP · 100.101.7.12".
    pub fn line(&self) -> String {
        match self {
            Dest::S3 { managed: true, .. } => "Run by Sepia".to_string(),
            Dest::S3 { endpoint, bucket, .. } => format!("S3 · {} · {bucket}", endpoint.trim_start_matches("https://")),
            Dest::Sftp { host, .. } => format!("SFTP · {host}"),
            Dest::Webdav { url, .. } => format!("WebDAV · {}", url.trim_start_matches("https://").split('/').next().unwrap_or_default()),
        }
    }
}

/// An SSH key's SHA256 fingerprint, as `ssh-keygen -l` writes it after `SHA256:`, from its base64 blob.
pub fn fingerprint(blob: &str) -> Option<String> {
    use base64::Engine as _;
    use sha2::Digest as _;
    let bytes = base64::engine::general_purpose::STANDARD.decode(blob.trim()).ok()?;
    let digest = sha2::Sha256::digest(&bytes);
    Some(format!("SHA256:{}", base64::engine::general_purpose::STANDARD_NO_PAD.encode(digest)))
}

/// Whether `text` is an age recipient: `age1` and 58 more letters of bech32's alphabet, with a checksum that holds,
/// for a 32-byte X25519 key. Only the recipient's shape is checked: what it opens is the person's own key file.
pub fn is_age_recipient(text: &str) -> bool {
    const ALPHABET: &str = "qpzry9x8gf2tvdw0s3jn54khce6mua7l";
    let text = text.trim();
    let Some(data) = text.strip_prefix("age1") else { return false };
    if text.len() != 62 || text.chars().any(|c| c.is_ascii_uppercase()) {
        return false;
    }
    let Some(values) = data.chars().map(|c| ALPHABET.find(c).map(|i| i as u32)).collect::<Option<Vec<u32>>>() else { return false };
    let polymod = |values: &[u32]| {
        let generator = [0x3b6a57b2u32, 0x26508e6d, 0x1ea119fa, 0x3d4233dd, 0x2a1462b3];
        let mut chk: u32 = 1;
        for v in values {
            let top = chk >> 25;
            chk = ((chk & 0x1ffffff) << 5) ^ v;
            for (i, g) in generator.iter().enumerate() {
                if (top >> i) & 1 == 1 {
                    chk ^= g;
                }
            }
        }
        chk
    };
    let mut all: Vec<u32> = "age".bytes().map(|b| u32::from(b >> 5)).collect();
    all.push(0);
    all.extend("age".bytes().map(|b| u32::from(b & 31)));
    all.extend(&values);
    polymod(&all) == 1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_age_recipient_is_checked_by_its_checksum() {
        // From age's own documentation.
        assert!(is_age_recipient("age1ql3z7hjy54pw3hyww5ayyfg7zqgvc7w3j2elw8zmrj2kg5sfn9aqmcac8p"));
        assert!(!is_age_recipient("age1ql3z7hjy54pw3hyww5ayyfg7zqgvc7w3j2elw8zmrj2kg5sfn9aqmcac8q"));
        assert!(!is_age_recipient("AGE-SECRET-KEY-1QQQ"));
        assert!(!is_age_recipient("age1short"));
    }

    #[test]
    fn a_destination_is_composed_from_its_fields_and_says_no_secret() {
        let nas = Dest::compose("sftp", &json!({ "host": "100.101.7.12", "prefix": "/volume1/sepia-backups", "user": "sepia", "password": "hunter2", "host_key": format!("SHA256:{}", "a".repeat(43)) })).ok().unwrap();
        assert_eq!(nas.host_port(), ("100.101.7.12".to_string(), 22));
        assert!(!nas.identity().contains("hunter2") && !nas.line().contains("hunter2") && !format!("{:?}", Secret::new("hunter2")).contains("hunter2"));
        let again = Dest::from_sealed(&nas.sealed_text()).unwrap();
        assert_eq!(again.identity(), nas.identity());
        let bx = Dest::compose("storagebox", &json!({ "host": "u381245.your-storagebox.de", "user": "u381245", "password": "x", "host_key": format!("SHA256:{}", "b".repeat(43)) })).ok().unwrap();
        assert_eq!(bx.host_port().1, 23);
        let s3 = Dest::compose("s3", &json!({ "address": "https://s3.eu-central-1.amazonaws.com", "bucket": "b", "key": "AKIA", "secret": "s" })).ok().unwrap();
        assert_eq!(s3.host_port(), ("s3.eu-central-1.amazonaws.com".to_string(), 443));
        assert!(Dest::compose("s3", &json!({ "address": "http://example.com", "bucket": "b", "key": "k", "secret": "s" })).is_err());
        assert!(Dest::compose("sftp", &json!({ "host": "h", "prefix": "../etc", "user": "u", "password": "p", "host_key": format!("SHA256:{}", "a".repeat(43)) })).is_err());
    }
}
