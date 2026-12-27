//! The programs a backup runs, behind one trait so a test can stand in for them: `pg_dump` and `pg_restore` for the
//! store, `tar` and `age` for the archive, `age-keygen` for the key a restore check opens the newest backup with,
//! `rclone` for a destination's own probe, and `restic`, through `rclone`, to send, read back and thin out backups.
//! deploy/prod/Dockerfile installs each in Sepia's image. [`Commands`] runs them; [`Fake`] keeps everything in memory.
//!
//! A destination's login never goes on a command line, where another process could read it: it goes in the program's
//! environment, as rclone's and restic's own variables, and a password rclone needs obscured is obscured through
//! stdin. Nothing a program says is passed on: a failure is said in Sepia's own words, with how to fix it.

use super::dest::Dest;
use crate::managed::{Problem, Secret};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Mutex;

/// What a backup keeps of the store's rows: `schema.table` to how many.
pub type Counts = BTreeMap<String, i64>;

pub trait Tools: Send + Sync {
    /// A fresh age key pair: its recipient (`age1…`) and its identity (`AGE-SECRET-KEY-1…`).
    fn keygen(&self) -> Result<(String, Secret), Problem>;
    /// The store as of `snapshot`, exported in the transaction that holds it, dumped to `out`.
    fn dump(&self, store: &postgres::Config, snapshot: &str, out: &Path) -> Result<(), Problem>;
    /// A dump restored into `scratch`, an empty database made for it.
    fn restore(&self, scratch: &postgres::Config, dump: &Path) -> Result<(), Problem>;
    /// A folder packed as a `.tar.gz`.
    fn pack(&self, dir: &Path, out: &Path) -> Result<(), Problem>;
    /// Files of `work` tarred and encrypted with age to every recipient.
    fn seal(&self, work: &Path, names: &[&str], recipients: &[String], out: &Path) -> Result<(), Problem>;
    /// An archive `seal` made, opened with an identity and unpacked into `into`.
    fn open(&self, archive: &Path, identity: &Secret, into: &Path) -> Result<(), Problem>;
    /// Whether a destination's host answers at all.
    fn reach(&self, dest: &Dest) -> Result<(), Problem>;
    /// Whether its login signs in and its folder can be listed.
    fn sign_in(&self, dest: &Dest) -> Result<(), Problem>;
    /// A small file put at `name` in its folder, read back, and deleted: each step on its own.
    fn put(&self, dest: &Dest, name: &str, bytes: &[u8]) -> Result<(), Problem>;
    fn get(&self, dest: &Dest, name: &str) -> Result<Vec<u8>, Problem>;
    fn delete(&self, dest: &Dest, name: &str) -> Result<(), Problem>;
    /// A backup sent to a destination's restic repository, made first if there's none. Gives restic's snapshot id.
    fn send(&self, dest: &Dest, password: &str, file: &Path, name: &str) -> Result<String, Problem>;
    /// A snapshot's file read back to `out`.
    fn fetch(&self, dest: &Dest, password: &str, snapshot: &str, name: &str, out: &Path) -> Result<(), Problem>;
    /// Older snapshots forgotten and pruned, keeping these many of each.
    fn forget(&self, dest: &Dest, password: &str, daily: i32, weekly: i32, monthly: i32) -> Result<(), Problem>;
    /// How much the repository holds, in bytes.
    fn used(&self, dest: &Dest, password: &str) -> Option<i64>;
}

fn failed(code: &'static str, message: impl Into<String>, fix: impl Into<String>) -> Problem {
    Problem::new(code, message, fix)
}

/// The real programs, from the PATH.
pub struct Commands;

fn missing(program: &str) -> Problem {
    failed("tool_missing", format!("{program} isn't installed where Sepia runs, so backups can't run."), "Use Sepia's own image from deploy/prod, which has pg_dump, age, restic and rclone, or install them.")
}

/// Runs a program with an environment of its own and something on stdin, and says only whether it worked.
fn run(program: &str, args: &[&str], env: &[(String, String)], stdin: Option<&[u8]>, why: Problem) -> Result<Vec<u8>, Problem> {
    let mut command = Command::new(program);
    // None of these programs reads a setting of Sepia's, so none of its logins or keys goes to them.
    for (name, _) in std::env::vars_os().filter(|(name, _)| name.to_string_lossy().starts_with("SEPIA_")) {
        command.env_remove(name);
    }
    command.args(args).stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::piped());
    for (k, v) in env {
        command.env(k, v);
    }
    let mut child = command.spawn().map_err(|_| missing(program))?;
    if let (Some(bytes), Some(mut input)) = (stdin, child.stdin.take()) {
        let _ = input.write_all(bytes);
    }
    let out = child.wait_with_output().map_err(|_| why.clone())?;
    if out.status.success() { Ok(out.stdout) } else { Err(why) }
}

fn pg_env(config: &postgres::Config) -> Vec<(String, String)> {
    let mut env = Vec::new();
    if let Some(postgres::config::Host::Tcp(host)) = config.get_hosts().first() {
        env.push(("PGHOST".into(), host.clone()));
    }
    if let Some(port) = config.get_ports().first() {
        env.push(("PGPORT".into(), port.to_string()));
    }
    if let Some(user) = config.get_user() {
        env.push(("PGUSER".into(), user.to_string()));
    }
    if let Some(password) = config.get_password() {
        env.push(("PGPASSWORD".into(), String::from_utf8_lossy(password).to_string()));
    }
    if let Some(db) = config.get_dbname() {
        env.push(("PGDATABASE".into(), db.to_string()));
    }
    env
}

fn obscured(password: &str) -> Result<String, Problem> {
    let out = run("rclone", &["obscure", "-"], &[], Some(password.as_bytes()), failed("tool_failed", "rclone couldn't take the password.", "Check rclone is installed where Sepia runs."))?;
    Ok(String::from_utf8_lossy(&out).trim().to_string())
}

/// rclone's own variables for a destination, as the remote `sepia`, and the path in it.
fn remote(dest: &Dest, known_hosts: Option<&Path>) -> Result<(Vec<(String, String)>, String), Problem> {
    let mut env: Vec<(String, String)> = vec![("RCLONE_CONFIG_SEPIA_TYPE".into(), dest.backend().into())];
    let mut set = |k: &str, v: String| env.push((format!("RCLONE_CONFIG_SEPIA_{k}"), v));
    let path = match dest {
        Dest::S3 { endpoint, bucket, prefix, region, key, secret, .. } => {
            set("PROVIDER", "Other".into());
            set("ENDPOINT", endpoint.clone());
            set("REGION", region.clone().unwrap_or_else(|| "us-east-1".into()));
            set("ACCESS_KEY_ID", key.clone());
            set("SECRET_ACCESS_KEY", secret.expose().to_string());
            set("FORCE_PATH_STYLE", "true".into());
            match prefix {
                Some(p) => format!("{bucket}/{p}"),
                None => bucket.clone(),
            }
        }
        Dest::Sftp { host, port, path, user, password, .. } => {
            set("HOST", host.clone());
            set("PORT", port.to_string());
            set("USER", user.clone());
            set("PASS", obscured(password.expose())?);
            if let Some(file) = known_hosts {
                set("KNOWN_HOSTS_FILE", file.to_string_lossy().to_string());
            }
            path.clone()
        }
        Dest::Webdav { url, user, password } => {
            set("URL", url.clone());
            set("VENDOR", "other".into());
            set("USER", user.clone());
            set("PASS", obscured(password.expose())?);
            String::new()
        }
    };
    Ok((env, path))
}

/// The host key an SFTP server shows, written as a known_hosts line once its fingerprint is the one the person gave.
fn known_hosts(dest: &Dest, dir: &Path) -> Result<Option<std::path::PathBuf>, Problem> {
    let Dest::Sftp { host, port, host_key, .. } = dest else { return Ok(None) };
    let wrong = failed("host_key", "The server's host key isn't the one given.", "Check the fingerprint with the server's admin, such as `ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub` on it, and give it again.");
    let out = run("ssh-keyscan", &["-p", &port.to_string(), host], &[], None, failed("unreachable", "The server didn't show its host key.", "Check the address and port, and that SFTP is on."))?;
    for line in String::from_utf8_lossy(&out).lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() >= 3 && super::dest::fingerprint(parts[2]).as_deref() == Some(host_key.trim_end_matches('=')) {
            let file = dir.join("known_hosts");
            std::fs::write(&file, format!("{line}\n")).map_err(|_| wrong.clone())?;
            return Ok(Some(file));
        }
    }
    Err(wrong)
}

fn scratch() -> Result<tempdir::Dir, Problem> {
    tempdir::Dir::new().map_err(|_| failed("no_room", "Sepia couldn't make a folder to work in.", "Check there's room where SEPIA_BACKUP_WORK points, or in the server's temporary folder."))
}

/// A folder of its own under the temporary folder, emptied and removed when it's dropped.
/// A folder a backup or a check works in, removed when it's done: under `SEPIA_BACKUP_WORK`, which deploy/prod sets to
/// a volume of its own since a backup is made whole there before it's sent, or else the system's temporary folder.
pub mod tempdir {
    pub const WORK_ENV: &str = "SEPIA_BACKUP_WORK";

    pub struct Dir(pub std::path::PathBuf);

    impl Dir {
        pub fn new() -> std::io::Result<Dir> {
            let mut bytes = [0u8; 8];
            let _ = getrandom::fill(&mut bytes);
            let name: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
            let base = std::env::var(WORK_ENV).ok().filter(|d| !d.trim().is_empty()).map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir);
            let path = base.join(format!("sepia-backup-{name}"));
            std::fs::create_dir_all(&path)?;
            Ok(Dir(path))
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

fn restic_env(dest: &Dest, password: &str, dir: &Path) -> Result<Vec<(String, String)>, Problem> {
    let hosts = known_hosts(dest, dir)?;
    let (mut env, path) = remote(dest, hosts.as_deref())?;
    env.push(("RESTIC_REPOSITORY".into(), format!("rclone:sepia:{path}")));
    env.push(("RESTIC_PASSWORD".into(), password.to_string()));
    env.push(("RESTIC_CACHE_DIR".into(), dir.join("cache").to_string_lossy().to_string()));
    Ok(env)
}

fn unreachable_dest() -> Problem {
    failed("unreachable", "The destination didn't answer.", "Check its address and port, and that this server may reach it.")
}

impl Tools for Commands {
    fn keygen(&self) -> Result<(String, Secret), Problem> {
        let out = run("age-keygen", &[], &[], None, failed("tool_failed", "age-keygen didn't make a key.", "Check age is installed where Sepia runs."))?;
        let text = String::from_utf8_lossy(&out).to_string();
        let identity = text.lines().find(|l| l.starts_with("AGE-SECRET-KEY-")).map(str::trim).map(str::to_string);
        let recipient = text.lines().find_map(|l| l.strip_prefix("# public key: ")).map(str::trim).map(str::to_string);
        match (recipient, identity) {
            (Some(r), Some(i)) => Ok((r, Secret::new(i))),
            _ => Err(failed("tool_failed", "age-keygen's key couldn't be read.", "Check age is the version deploy/prod/Dockerfile installs.")),
        }
    }

    fn dump(&self, store: &postgres::Config, snapshot: &str, out: &Path) -> Result<(), Problem> {
        let file = out.to_string_lossy().to_string();
        run("pg_dump", &["--format=custom", &format!("--snapshot={snapshot}"), &format!("--file={file}")], &pg_env(store), None, failed("dump_failed", "The store couldn't be dumped.", "Check pg_dump is version 17, as the store is, and look at Sepia's log."))
            .map(|_| ())
    }

    fn restore(&self, scratch: &postgres::Config, dump: &Path) -> Result<(), Problem> {
        let file = dump.to_string_lossy().to_string();
        run("pg_restore", &["--exit-on-error", "--no-owner", "-d", scratch.get_dbname().unwrap_or_default(), &file], &pg_env(scratch), None, failed("restore_failed", "The backup's store didn't restore into the scratch database.", "Check pg_restore is version 17, then check again. If it fails again, the backup is damaged: an older one may restore."))
            .map(|_| ())
    }

    fn pack(&self, dir: &Path, out: &Path) -> Result<(), Problem> {
        let (dir, out) = (dir.to_string_lossy().to_string(), out.to_string_lossy().to_string());
        run("tar", &["-C", &dir, "--exclude=./.restoring", "-czf", &out, "."], &[], None, failed("pack_failed", format!("{dir} couldn't be read whole."), "Check Sepia may read it.")).map(|_| ())
    }

    fn seal(&self, work: &Path, names: &[&str], recipients: &[String], out: &Path) -> Result<(), Problem> {
        let tar = work.join("archive.tar");
        let (w, t) = (work.to_string_lossy().to_string(), tar.to_string_lossy().to_string());
        let mut args = vec!["-C", &w, "-cf", &t];
        args.extend(names.iter().copied());
        run("tar", &args, &[], None, failed("pack_failed", "The backup couldn't be put together.", "Check there's room where SEPIA_BACKUP_WORK points, or in the server's temporary folder."))?;
        let o = out.to_string_lossy().to_string();
        let mut age: Vec<&str> = Vec::new();
        for r in recipients {
            age.push("-r");
            age.push(r);
        }
        age.extend(["-o", &o, &t]);
        let done = run("age", &age, &[], None, failed("encrypt_failed", "The backup couldn't be encrypted.", "Check age is installed where Sepia runs."));
        let _ = std::fs::remove_file(&tar);
        done.map(|_| ())
    }

    fn open(&self, archive: &Path, identity: &Secret, into: &Path) -> Result<(), Problem> {
        let key = into.join(".identity");
        std::fs::write(&key, identity.expose()).map_err(|_| failed("no_room", "Sepia couldn't work on the backup.", "Check there's room where SEPIA_BACKUP_WORK points, or in the server's temporary folder."))?;
        let (a, k, i) = (archive.to_string_lossy().to_string(), key.to_string_lossy().to_string(), into.to_string_lossy().to_string());
        let tar = into.join("archive.tar");
        let t = tar.to_string_lossy().to_string();
        let opened = run("age", &["-d", "-i", &k, "-o", &t, &a], &[], None, failed("decrypt_failed", "The backup couldn't be opened with its check key.", "The backup is damaged, or not the one its record says. Check an older one."));
        let _ = std::fs::remove_file(&key);
        opened?;
        let done = run("tar", &["-C", &i, "-xf", &t], &[], None, failed("unpack_failed", "The backup couldn't be unpacked.", "The backup is damaged. Check an older one."));
        let _ = std::fs::remove_file(&tar);
        done.map(|_| ())
    }

    fn reach(&self, dest: &Dest) -> Result<(), Problem> {
        let (host, port) = dest.host_port();
        let address = std::net::ToSocketAddrs::to_socket_addrs(&(host.as_str(), port)).map_err(|_| unreachable_dest())?.next().ok_or_else(unreachable_dest)?;
        std::net::TcpStream::connect_timeout(&address, std::time::Duration::from_secs(10)).map(|_| ()).map_err(|_| unreachable_dest())
    }

    fn sign_in(&self, dest: &Dest) -> Result<(), Problem> {
        let dir = scratch()?;
        let hosts = known_hosts(dest, &dir.0)?;
        let (env, path) = remote(dest, hosts.as_deref())?;
        run("rclone", &["lsf", "--max-depth", "1", &format!("sepia:{path}")], &env, None, failed("sign_in", "The destination refused the login, or has no such folder.", "Check the user, password or key, and the folder or bucket.")).map(|_| ())
    }

    fn put(&self, dest: &Dest, name: &str, bytes: &[u8]) -> Result<(), Problem> {
        let dir = scratch()?;
        let hosts = known_hosts(dest, &dir.0)?;
        let (env, path) = remote(dest, hosts.as_deref())?;
        run("rclone", &["rcat", &format!("sepia:{path}/{name}")], &env, Some(bytes), failed("write", "Sepia can sign in but can't write there.", "Give Sepia's user write access to the folder or bucket.")).map(|_| ())
    }

    fn get(&self, dest: &Dest, name: &str) -> Result<Vec<u8>, Problem> {
        let dir = scratch()?;
        let hosts = known_hosts(dest, &dir.0)?;
        let (env, path) = remote(dest, hosts.as_deref())?;
        run("rclone", &["cat", &format!("sepia:{path}/{name}")], &env, None, failed("read", "What Sepia wrote couldn't be read back.", "Give Sepia's user read access to the folder or bucket."))
    }

    fn delete(&self, dest: &Dest, name: &str) -> Result<(), Problem> {
        let dir = scratch()?;
        let hosts = known_hosts(dest, &dir.0)?;
        let (env, path) = remote(dest, hosts.as_deref())?;
        run("rclone", &["deletefile", &format!("sepia:{path}/{name}")], &env, None, failed("delete", "Sepia can't delete there, so it couldn't keep only the backups it should.", "Give Sepia's user delete access to the folder or bucket.")).map(|_| ())
    }

    fn send(&self, dest: &Dest, password: &str, file: &Path, name: &str) -> Result<String, Problem> {
        let dir = scratch()?;
        let env = restic_env(dest, password, &dir.0)?;
        let sent = failed("send_failed", "The backup couldn't be sent.", "Check the destination with Check in Backups, then back up again.");
        if run("restic", &["cat", "config"], &env, None, sent.clone()).is_err() {
            run("restic", &["init"], &env, None, failed("init_failed", "Sepia couldn't start a backup store at the destination.", "Check the folder or bucket is empty or Sepia's own, and writable."))?;
        }
        let bytes = std::fs::read(file).map_err(|_| sent.clone())?;
        let out = run("restic", &["backup", "--json", "--tag", "sepia", "--host", "sepia", "--stdin", "--stdin-filename", name], &env, Some(&bytes), sent.clone())?;
        String::from_utf8_lossy(&out)
            .lines()
            .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
            .find(|v| v["message_type"] == "summary")
            .and_then(|v| v["snapshot_id"].as_str().map(str::to_string))
            .ok_or(sent)
    }

    fn fetch(&self, dest: &Dest, password: &str, snapshot: &str, name: &str, out: &Path) -> Result<(), Problem> {
        let dir = scratch()?;
        let env = restic_env(dest, password, &dir.0)?;
        let bytes = run("restic", &["dump", snapshot, &format!("/{name}")], &env, None, failed("fetch_failed", "The backup couldn't be read back from the destination.", "Check the destination with Check in Backups."))?;
        std::fs::write(out, bytes).map_err(|_| failed("no_room", "Sepia couldn't keep the backup it read back.", "Check there's room where SEPIA_BACKUP_WORK points, or in the server's temporary folder."))
    }

    fn forget(&self, dest: &Dest, password: &str, daily: i32, weekly: i32, monthly: i32) -> Result<(), Problem> {
        let dir = scratch()?;
        let env = restic_env(dest, password, &dir.0)?;
        let (d, w, m) = (daily.to_string(), weekly.to_string(), monthly.to_string());
        run("restic", &["forget", "--tag", "sepia", "--keep-daily", &d, "--keep-weekly", &w, "--keep-monthly", &m, "--prune"], &env, None, failed("forget_failed", "Older backups couldn't be thinned out.", "Check Sepia may delete at the destination.")).map(|_| ())
    }

    fn used(&self, dest: &Dest, password: &str) -> Option<i64> {
        let dir = scratch().ok()?;
        let env = restic_env(dest, password, &dir.0).ok()?;
        let out = run("restic", &["stats", "--json", "--mode", "raw-data"], &env, None, unreachable_dest()).ok()?;
        serde_json::from_slice::<serde_json::Value>(&out).ok()?["total_size"].as_i64()
    }
}

/// Everything in memory, for tests: destinations are maps of files and snapshots, keyed by what reaches them; the
/// archive is the files as JSON behind the recipients' names, which only an identity naming one of them opens; and a
/// dump is every table's rows as the store counts them, which a restore makes again as tables of as many rows. A host
/// with `down` in its name doesn't answer, and one with `readonly` can't be written to. `short` takes rows off one
/// table in the next dump of a store's database, as a backup taken while the store was written could have.
#[derive(Default)]
pub struct Fake {
    places: Mutex<BTreeMap<String, Place>>,
    pub short: Mutex<BTreeMap<String, (String, i64)>>,
}

#[derive(Default, Clone)]
struct Place {
    files: BTreeMap<String, Vec<u8>>,
    snapshots: Vec<(String, String, Vec<u8>)>,
}

const FAKE_AGE: &str = "sepia fake age\n";

impl Fake {
    fn place(&self, dest: &Dest) -> Result<String, Problem> {
        let (host, _) = dest.host_port();
        if host.contains("down") {
            return Err(unreachable_dest());
        }
        Ok(dest.identity())
    }

    /// How many snapshots a destination holds.
    pub fn snapshots(&self, dest: &Dest) -> usize {
        self.places.lock().unwrap().get(&dest.identity()).map(|p| p.snapshots.len()).unwrap_or(0)
    }

    /// Every byte every destination holds, for a test to look for a secret in.
    pub fn everything(&self) -> Vec<u8> {
        let places = self.places.lock().unwrap();
        places.values().flat_map(|p| p.files.values().chain(p.snapshots.iter().map(|s| &s.2)).flatten().copied().collect::<Vec<u8>>()).collect()
    }
}

impl Tools for Fake {
    fn keygen(&self) -> Result<(String, Secret), Problem> {
        let mut bytes = [0u8; 8];
        let _ = getrandom::fill(&mut bytes);
        let id: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        Ok((format!("age1fake{id}"), Secret::new(format!("AGE-SECRET-KEY-FAKE{id}"))))
    }

    fn dump(&self, store: &postgres::Config, _snapshot: &str, out: &Path) -> Result<(), Problem> {
        let mut client = store.connect(postgres::NoTls).map_err(|_| failed("dump_failed", "The store couldn't be dumped.", "Check the store."))?;
        let mut counts = super::count(&mut client).map_err(|_| failed("dump_failed", "The store couldn't be dumped.", "Check the store."))?;
        let db = store.get_dbname().unwrap_or_default().to_string();
        if let Some((table, fewer)) = self.short.lock().unwrap().remove(&db)
            && let Some(n) = counts.get_mut(&table)
        {
            *n -= fewer;
        }
        std::fs::write(out, serde_json::to_vec(&counts).unwrap_or_default()).map_err(|_| failed("no_room", "No room.", "Make room."))
    }

    fn restore(&self, scratch: &postgres::Config, dump: &Path) -> Result<(), Problem> {
        let bad = || failed("restore_failed", "The backup's store didn't restore into the scratch database.", "Check an older one.");
        let counts: Counts = serde_json::from_slice(&std::fs::read(dump).map_err(|_| bad())?).map_err(|_| bad())?;
        let mut client = scratch.connect(postgres::NoTls).map_err(|_| bad())?;
        for (table, n) in counts {
            let (schema, name) = table.split_once('.').ok_or_else(bad)?;
            client
                .batch_execute(&format!("CREATE SCHEMA IF NOT EXISTS \"{schema}\"; CREATE TABLE \"{schema}\".\"{name}\" AS SELECT generate_series(1, {n}) AS n;"))
                .map_err(|_| bad())?;
        }
        Ok(())
    }

    fn pack(&self, dir: &Path, out: &Path) -> Result<(), Problem> {
        let mut files = BTreeMap::new();
        if let Ok(entries) = std::fs::read_dir(dir) {
            for e in entries.flatten() {
                if let Ok(bytes) = std::fs::read(e.path()) {
                    files.insert(e.file_name().to_string_lossy().to_string(), bytes.len());
                }
            }
        }
        std::fs::write(out, serde_json::to_vec(&files).unwrap_or_default()).map_err(|_| failed("no_room", "No room.", "Make room."))
    }

    fn seal(&self, work: &Path, names: &[&str], recipients: &[String], out: &Path) -> Result<(), Problem> {
        let mut files = serde_json::Map::new();
        for name in names {
            let bytes = std::fs::read(work.join(name)).map_err(|_| failed("pack_failed", "No file.", "Look."))?;
            files.insert(name.to_string(), serde_json::json!(bytes));
        }
        let text = format!("{FAKE_AGE}{}\n{}", recipients.join(" "), serde_json::Value::Object(files));
        std::fs::write(out, text).map_err(|_| failed("no_room", "No room.", "Make room."))
    }

    fn open(&self, archive: &Path, identity: &Secret, into: &Path) -> Result<(), Problem> {
        let bad = || failed("decrypt_failed", "The backup couldn't be opened with its check key.", "Check an older one.");
        let text = std::fs::read_to_string(archive).map_err(|_| bad())?;
        let rest = text.strip_prefix(FAKE_AGE).ok_or_else(bad)?;
        let (recipients, body) = rest.split_once('\n').ok_or_else(bad)?;
        let mine = identity.expose().strip_prefix("AGE-SECRET-KEY-FAKE").map(|id| format!("age1fake{id}"));
        if !recipients.split(' ').any(|r| Some(r.to_string()) == mine) {
            return Err(bad());
        }
        let files: serde_json::Map<String, serde_json::Value> = serde_json::from_str(body).map_err(|_| bad())?;
        for (name, bytes) in files {
            let bytes: Vec<u8> = serde_json::from_value(bytes).map_err(|_| bad())?;
            std::fs::write(into.join(name), bytes).map_err(|_| bad())?;
        }
        Ok(())
    }

    fn reach(&self, dest: &Dest) -> Result<(), Problem> {
        self.place(dest).map(|_| ())
    }

    fn sign_in(&self, dest: &Dest) -> Result<(), Problem> {
        self.place(dest).map(|_| ())
    }

    fn put(&self, dest: &Dest, name: &str, bytes: &[u8]) -> Result<(), Problem> {
        let key = self.place(dest)?;
        if dest.host_port().0.contains("readonly") {
            return Err(failed("write", "Sepia can sign in but can't write there.", "Give Sepia's user write access to the folder or bucket."));
        }
        self.places.lock().unwrap().entry(key).or_default().files.insert(name.to_string(), bytes.to_vec());
        Ok(())
    }

    fn get(&self, dest: &Dest, name: &str) -> Result<Vec<u8>, Problem> {
        let key = self.place(dest)?;
        self.places.lock().unwrap().get(&key).and_then(|p| p.files.get(name).cloned()).ok_or_else(|| failed("read", "What Sepia wrote couldn't be read back.", "Give Sepia's user read access."))
    }

    fn delete(&self, dest: &Dest, name: &str) -> Result<(), Problem> {
        let key = self.place(dest)?;
        self.places.lock().unwrap().entry(key).or_default().files.remove(name);
        Ok(())
    }

    fn send(&self, dest: &Dest, _password: &str, file: &Path, name: &str) -> Result<String, Problem> {
        let key = self.place(dest)?;
        if dest.host_port().0.contains("readonly") {
            return Err(failed("send_failed", "The backup couldn't be sent.", "Check the destination with Check in Backups."));
        }
        let bytes = std::fs::read(file).map_err(|_| failed("send_failed", "No file.", "Look."))?;
        let mut places = self.places.lock().unwrap();
        let place = places.entry(key).or_default();
        let id = format!("{:08x}", place.snapshots.len() + 1);
        place.snapshots.push((id.clone(), name.to_string(), bytes));
        Ok(id)
    }

    fn fetch(&self, dest: &Dest, _password: &str, snapshot: &str, _name: &str, out: &Path) -> Result<(), Problem> {
        let key = self.place(dest)?;
        let bytes = self.places.lock().unwrap().get(&key).and_then(|p| p.snapshots.iter().find(|s| s.0 == snapshot).map(|s| s.2.clone()));
        let bytes = bytes.ok_or_else(|| failed("fetch_failed", "The backup couldn't be read back from the destination.", "Check the destination."))?;
        std::fs::write(out, bytes).map_err(|_| failed("no_room", "No room.", "Make room."))
    }

    fn forget(&self, dest: &Dest, _password: &str, daily: i32, _weekly: i32, _monthly: i32) -> Result<(), Problem> {
        let key = self.place(dest)?;
        let mut places = self.places.lock().unwrap();
        let place = places.entry(key).or_default();
        let keep = usize::try_from(daily.max(1)).unwrap_or(1);
        if place.snapshots.len() > keep {
            let drop = place.snapshots.len() - keep;
            place.snapshots.drain(0..drop);
        }
        Ok(())
    }

    fn used(&self, dest: &Dest, _password: &str) -> Option<i64> {
        let places = self.places.lock().unwrap();
        places.get(&dest.identity()).map(|p| p.snapshots.iter().map(|s| s.2.len() as i64).sum())
    }
}

/// Lets a test hand in its own tools, kept for the rest of the process.
pub static OVERRIDE: std::sync::OnceLock<&'static dyn Tools> = std::sync::OnceLock::new();

/// The tools backups run: a test's, or the real programs.
pub fn tools() -> &'static dyn Tools {
    OVERRIDE.get().copied().unwrap_or(&Commands)
}
