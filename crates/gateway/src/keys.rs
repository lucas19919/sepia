//! Which environment variables Sepia may read as a key or a secret, for a model endpoint, a channel or sign-in.
//!
//! Settings in the app only ever name a variable, never its value. A person who may manage chooses the name, but the
//! operator, where Sepia runs, decides which variables there are to choose from: only names that start with
//! `SEPIA_KEY_`, such as `SEPIA_KEY_SLACK_BOT_TOKEN`. So the store's login (`SEPIA_STORE`), a source's
//! (`SEPIA_SOURCE_<SOURCE>_DSN`), Sepia's own settings and anything else set where it runs can't be named and sent
//! somewhere. The rule is checked where a value is read, not only where a name is saved, so a name stored before the
//! rule can't read one either.
//!
//! A key can also be pasted once in Settings and sealed, in `sepia.sealed_keys`,
//! under the key in `SEPIA_SECRETS_KEY`. It's kept in a slot named like the variable that would hold it, such as
//! `SEPIA_KEY_SLACK_BOT_TOKEN`, and the variable wins when it's set. A sealed key opens only for the one use it was
//! given for (`sealed::setup_key`), so another setting naming its slot reads nothing, and nothing here ever returns one
//! to be shown: it's only handed to the code that sends it to its own system.

use crate::sealed::{self, Key, Sealed};

/// What every variable Sepia reads as a key or a secret starts with.
pub const PREFIX: &str = "SEPIA_KEY_";

/// Whether a name has the shape of an environment variable: capitals, digits and underscores, not starting with a
/// digit.
pub fn is_variable(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && name.chars().next().is_some_and(|c| c.is_ascii_uppercase() || c == '_')
        && name.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

/// Whether Sepia may read this variable as a key or a secret. It never says what the variable holds, or whether it's
/// set.
pub fn may_read(name: &str) -> bool {
    is_variable(name) && name.len() > PREFIX.len() && name.starts_with(PREFIX)
}

/// Why a name can't be used, said without echoing it, in case it's the secret itself, pasted by mistake.
pub fn why_not(field: &str, example: &str) -> String {
    format!(
        "`{field}` is the name of an environment variable that starts with {PREFIX}, such as {example}, never its value. Set the key where Sepia runs, in a variable with that name. Other variables, such as SEPIA_STORE or a source's SEPIA_SOURCE_..._DSN, are never read as a key."
    )
}

/// The value of a key, read from the environment. `Err` if Sepia may not read this variable as a key, and `Ok(None)`
/// if it may but it isn't set, or is empty. The value is trimmed.
pub fn read(name: &str) -> Result<Option<String>, String> {
    if !may_read(name) {
        return Err(format!("Only variables that start with {PREFIX} are read as a key, so nothing was read or sent. Rename the variable where Sepia runs, and name it in settings."));
    }
    Ok(std::env::var(name).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty()))
}

/// The value of a key if Sepia may read it and it's set.
pub fn value(name: &str) -> Option<String> {
    read(name).ok().flatten()
}

/// A key's value for one use: its variable where Sepia runs, which wins, or the key sealed in its slot for that use.
pub fn secret<C: postgres::GenericClient>(client: &mut C, slot: &str, used_by: &str) -> Option<String> {
    value(slot).or_else(|| open_sealed(client, slot, used_by))
}

/// The key sealed in a slot, if it was given for this use and opens with `SEPIA_SECRETS_KEY`.
pub fn open_sealed<C: postgres::GenericClient>(client: &mut C, slot: &str, used_by: &str) -> Option<String> {
    if !may_read(slot) {
        return None;
    }
    let row = client.query_opt("SELECT used_by, key_id, nonce, sealed FROM sepia.sealed_keys WHERE slot = $1", &[&slot]).ok().flatten()?;
    if row.get::<_, String>(0) != used_by {
        return None;
    }
    let key = Key::from_env().ok()?;
    key.open(&sealed::setup_key(slot, used_by), &Sealed { key_id: row.get(1), nonce: row.get(2), sealed: row.get(3) })
}

/// Whether a slot holds a sealed key, never what it is.
pub fn is_sealed<C: postgres::GenericClient>(client: &mut C, slot: &str) -> bool {
    client.query_opt("SELECT 1 FROM sepia.sealed_keys WHERE slot = $1", &[&slot]).ok().flatten().is_some()
}

/// Where a key for one use comes from: `env` when its variable is set, which wins, `sealed` when it's sealed here for
/// this use and a key to open it is set, or nothing. Never what it is.
pub fn given<C: postgres::GenericClient>(client: &mut C, slot: &str, used_by: &str) -> Option<&'static str> {
    if value(slot).is_some() {
        Some("env")
    } else if open_sealed(client, slot, used_by).is_some() {
        Some("sealed")
    } else {
        None
    }
}

/// Seals a key in its slot for one use, replacing what was there. Refused without `SEPIA_SECRETS_KEY`, or for a slot
/// Sepia may not read as a key. The refusal never quotes the key.
pub fn seal<C: postgres::GenericClient>(client: &mut C, slot: &str, used_by: &str, plain: &str, given_by: &str) -> Result<(), String> {
    if !may_read(slot) {
        return Err(format!("A key is only kept in a slot starting {PREFIX}, so nothing was sealed."));
    }
    let key = Key::from_env().map_err(|why| format!("{} {}", why.message(), sealed::HOW_TO_SET))?;
    let sealed = key.seal(&sealed::setup_key(slot, used_by), plain)?;
    client
        .execute(
            "INSERT INTO sepia.sealed_keys (slot, used_by, key_id, nonce, sealed, given_by) VALUES ($1, $2, $3, $4, $5, $6)
             ON CONFLICT (slot) DO UPDATE SET used_by = EXCLUDED.used_by, key_id = EXCLUDED.key_id, nonce = EXCLUDED.nonce, sealed = EXCLUDED.sealed,
               given_by = EXCLUDED.given_by, given_at = now()",
            &[&slot, &used_by, &sealed.key_id, &sealed.nonce, &sealed.sealed, &given_by],
        )
        .map(|_| ())
        .map_err(|_| "The key couldn't be kept, so nothing changed. Try again in a minute.".to_string())
}

/// Deletes the keys sealed in these slots, as turning a setup off does.
pub fn forget<C: postgres::GenericClient>(client: &mut C, slots: &[&str]) -> Result<u64, String> {
    let slots: Vec<String> = slots.iter().map(|s| s.to_string()).collect();
    client.execute("DELETE FROM sepia.sealed_keys WHERE slot = ANY($1)", &[&slots]).map_err(|_| "The sealed keys couldn't be deleted. Try again in a minute.".to_string())
}

/// A key opened from its seal, carried to the one call that sends it. It never prints: its `Debug` says only that it's
/// there.
#[derive(Clone, PartialEq, Eq)]
pub struct Opened(pub String);

impl std::fmt::Debug for Opened {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Opened(sealed)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_names_with_the_prefix_may_be_read() {
        assert!(may_read("SEPIA_KEY_SLACK_BOT_TOKEN"));
        assert!(may_read("SEPIA_KEY_MODEL"));
        for name in ["SEPIA_STORE", "SEPIA_SOURCE_ERP_DSN", "SEPIA_TOKEN", "SEPIA_KEY_", "SEPIA_KEYS", "LANG", "PATH", "sepia_key_x", "SEPIA_KEY_X Y", ""] {
            assert!(!may_read(name), "{name}");
        }
    }

    #[test]
    fn a_name_that_may_not_be_read_reads_nothing() {
        // SEPIA_STORE is set wherever Sepia runs, and is never read as a key.
        assert!(read("SEPIA_STORE").is_err());
        assert!(read("SEPIA_SOURCE_X_DSN").is_err());
        assert!(read("PATH").is_err());
        assert_eq!(value("PATH"), None);
        assert_eq!(read("SEPIA_KEY_NOT_SET_ANYWHERE_FOR_THIS_TEST"), Ok(None));
    }

    #[test]
    fn an_opened_key_never_prints() {
        let opened = Opened("xoxb-hunter2".to_string());
        assert_eq!(format!("{opened:?}"), "Opened(sealed)");
        assert!(!format!("{:?}", Some(opened)).contains("hunter2"));
    }
}
