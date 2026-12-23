//! Logins sealed in Sepia. A login given in Build's Connect, a key or a password with its address, is
//! kept only sealed: encrypted and signed with ChaCha20-Poly1305 under the key in `SEPIA_SECRETS_KEY`, which only the
//! environment where Sepia runs holds, or a file it names in `SEPIA_SECRETS_KEY_FILE`, as the trial install does with
//! the key it makes. Each login is sealed with what it's for (its source and connector), so a sealed
//! login moved to another source's row doesn't open.
//!
//! The engine only ever seals. The worker opens a login when it starts a connector, and hands it over the way it hands
//! over `SEPIA_SOURCE_<SOURCE>_DSN`, which wins when it's set. Nothing here prints, formats or logs what it seals: a
//! `Key` has no `Debug`, and a failure says what went wrong without the login.

use ring::aead::{Aad, CHACHA20_POLY1305, LessSafeKey, NONCE_LEN, Nonce, UnboundKey};
use ring::rand::{SecureRandom, SystemRandom};
use sha2::{Digest, Sha256};

/// The variable that holds the key logins are sealed with.
pub const KEY_ENV: &str = "SEPIA_SECRETS_KEY";

/// The variable that names a file holding the key, read only when `KEY_ENV` isn't set. The trial install's image sets
/// it to the key `deploy/start.sh` makes, so a command run beside Sepia with `docker compose exec` finds the key too.
/// Production mode still won't start without the key itself in `KEY_ENV` (`production.rs` in the engine).
pub const KEY_FILE_ENV: &str = "SEPIA_SECRETS_KEY_FILE";

/// How to make a key, for the screen and for errors.
pub const HOW_TO_SET: &str = "Set SEPIA_SECRETS_KEY where Sepia runs to 64 hex digits, such as from `openssl rand -hex 32`, and restart Sepia.";

/// Why there's no key to seal or open with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoKey {
    /// `SEPIA_SECRETS_KEY` isn't set, or is empty, and `SEPIA_SECRETS_KEY_FILE` names no file with a key in it.
    NotSet,
    /// It's set, but isn't 64 hex digits.
    Unreadable,
}

impl NoKey {
    /// What to tell whoever looks after Sepia, never quoting the variable's value.
    pub fn message(self) -> &'static str {
        match self {
            NoKey::NotSet => "SEPIA_SECRETS_KEY isn't set where Sepia runs, so a login can't be sealed or opened.",
            NoKey::Unreadable => "SEPIA_SECRETS_KEY isn't 64 hex digits, or the key in the file SEPIA_SECRETS_KEY_FILE names isn't, so a login can't be sealed or opened.",
        }
    }
}

/// The key logins are sealed with, and a short name for it that says nothing about it, so a login sealed with an older
/// key can be told apart.
pub struct Key {
    key: LessSafeKey,
    id: String,
}

/// A sealed login, as the store keeps it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sealed {
    pub key_id: String,
    pub nonce: Vec<u8>,
    pub sealed: Vec<u8>,
}

/// What a key given in Settings is for: the slot it's kept in, which is also the name of the
/// variable that wins over it, and the one use it may be opened for, such as `slack` or a model's name and host. A key
/// moved to another slot, or asked for by another use, doesn't open.
pub fn setup_key(slot: &str, used_by: &str) -> String {
    format!("sepia setup key\u{0}{slot}\u{0}{used_by}")
}

/// What a sealed login is for: the same when it's sealed and opened.
pub fn source_login(source: &str, connector: &str) -> String {
    format!("sepia source login\u{0}{source}\u{0}{connector}")
}

fn hex(text: &str) -> Option<Vec<u8>> {
    if text.len() % 2 != 0 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).ok()).collect()
}

impl Key {
    /// The key from `SEPIA_SECRETS_KEY`, which wins when it's set, or from the file `SEPIA_SECRETS_KEY_FILE` names.
    pub fn from_env() -> Result<Key, NoKey> {
        Key::from_vars(&|name| std::env::var(name).ok())
    }

    /// The same, by an environment looked up with `env`.
    fn from_vars(env: &dyn Fn(&str) -> Option<String>) -> Result<Key, NoKey> {
        let set = |text: String| Some(text.trim().to_string()).filter(|t| !t.is_empty());
        let text = env(KEY_ENV).and_then(set).or_else(|| {
            let file = env(KEY_FILE_ENV).and_then(set)?;
            std::fs::read_to_string(file).ok().and_then(set)
        });
        Key::from_text(&text.ok_or(NoKey::NotSet)?)
    }

    /// A key from its 64 hex digits.
    pub fn from_text(text: &str) -> Result<Key, NoKey> {
        let bytes = hex(text).filter(|b| b.len() == 32).ok_or(NoKey::Unreadable)?;
        let key = UnboundKey::new(&CHACHA20_POLY1305, &bytes).map_err(|_| NoKey::Unreadable)?;
        let digest = Sha256::digest([b"sepia sealed key id\0".as_slice(), &bytes].concat());
        let id = digest.iter().take(8).map(|b| format!("{b:02x}")).collect();
        Ok(Key { key: LessSafeKey::new(key), id })
    }

    /// Whether a key is set and can be read, without reading what it is anywhere else.
    pub fn is_set() -> bool {
        Key::from_env().is_ok()
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    /// Seals `plain` for `what` (see `source_login`), with a nonce of its own.
    pub fn seal(&self, what: &str, plain: &str) -> Result<Sealed, String> {
        let mut nonce = [0u8; NONCE_LEN];
        SystemRandom::new().fill(&mut nonce).map_err(|_| "The system couldn't give Sepia random bytes, so nothing was sealed. Try again.".to_string())?;
        let mut sealed = plain.as_bytes().to_vec();
        self.key
            .seal_in_place_append_tag(Nonce::assume_unique_for_key(nonce), Aad::from(what.as_bytes()), &mut sealed)
            .map_err(|_| "The login couldn't be sealed. Try again.".to_string())?;
        Ok(Sealed { key_id: self.id.clone(), nonce: nonce.to_vec(), sealed })
    }

    /// Opens a login sealed for `what`. `None` if it was sealed with another key, for something else, or was changed.
    pub fn open(&self, what: &str, sealed: &Sealed) -> Option<String> {
        let nonce: [u8; NONCE_LEN] = sealed.nonce.as_slice().try_into().ok()?;
        let mut bytes = sealed.sealed.clone();
        let plain = self.key.open_in_place(Nonce::assume_unique_for_key(nonce), Aad::from(what.as_bytes()), &mut bytes).ok()?;
        String::from_utf8(plain.to_vec()).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
    const OTHER: &str = "ffeeddccbbaa99887766554433221100ffeeddccbbaa99887766554433221100";

    #[test]
    fn a_login_opens_only_with_its_key_and_for_what_it_was_sealed_for() {
        let key = Key::from_text(KEY).unwrap();
        let what = source_login("erp", "postgres");
        let sealed = key.seal(&what, "postgresql://rosa:hunter2pass@db/erp").unwrap();
        assert!(!String::from_utf8_lossy(&sealed.sealed).contains("hunter2pass"));
        assert_eq!(key.open(&what, &sealed).as_deref(), Some("postgresql://rosa:hunter2pass@db/erp"));
        // Another key, another source, another connector, or a changed byte: it doesn't open.
        assert_eq!(Key::from_text(OTHER).unwrap().open(&what, &sealed), None);
        assert_eq!(key.open(&source_login("crm", "postgres"), &sealed), None);
        assert_eq!(key.open(&source_login("erp", "rest"), &sealed), None);
        let mut changed = sealed.clone();
        changed.sealed[0] ^= 1;
        assert_eq!(key.open(&what, &changed), None);
        // A key given in Settings opens only for its own slot and use.
        let slack = key.seal(&setup_key("SEPIA_KEY_SLACK_BOT_TOKEN", "slack"), "xoxb-hunter2").unwrap();
        assert_eq!(key.open(&setup_key("SEPIA_KEY_SLACK_BOT_TOKEN", "slack"), &slack).as_deref(), Some("xoxb-hunter2"));
        assert_eq!(key.open(&setup_key("SEPIA_KEY_SLACK_BOT_TOKEN", "model:x:evil.example"), &slack), None);
        assert_eq!(key.open(&setup_key("SEPIA_KEY_MODEL_X", "slack"), &slack), None);
        assert_eq!(key.open(&source_login("SEPIA_KEY_SLACK_BOT_TOKEN", "slack"), &slack), None);
        // Each seal has its own nonce.
        assert_ne!(key.seal(&what, "x").unwrap().nonce, key.seal(&what, "x").unwrap().nonce);
        assert_ne!(key.id(), Key::from_text(OTHER).unwrap().id());
        assert!(!key.id().contains("0011"), "the key's name says nothing of it");
    }

    #[test]
    fn a_key_is_64_hex_digits() {
        assert!(Key::from_text(KEY).is_ok());
        for wrong in ["", "abc", &KEY[..62], &format!("{KEY}00"), &KEY.replace('a', "g")] {
            assert_eq!(Key::from_text(wrong).err(), Some(NoKey::Unreadable), "{wrong}");
        }
    }

    #[test]
    fn a_key_comes_from_its_variable_or_else_from_the_file_named() {
        let file = std::env::temp_dir().join(format!("sepia-secrets-key-{}", std::process::id()));
        let path = file.to_str().unwrap();
        let from = |pairs: &[(&str, &str)]| Key::from_vars(&|name| pairs.iter().find(|(n, _)| *n == name).map(|(_, v)| v.to_string()));
        let id = |key: &str| Key::from_text(key).unwrap().id().to_string();

        assert_eq!(from(&[]).err(), Some(NoKey::NotSet));
        assert_eq!(from(&[(KEY_FILE_ENV, path)]).err(), Some(NoKey::NotSet), "the file isn't there yet");
        std::fs::write(&file, "\n").unwrap();
        assert_eq!(from(&[(KEY_FILE_ENV, path)]).err(), Some(NoKey::NotSet), "the file is empty");

        std::fs::write(&file, format!("{KEY}\n")).unwrap();
        assert_eq!(from(&[(KEY_FILE_ENV, path)]).unwrap().id(), id(KEY));
        // Compose passes the variable empty when it isn't set, which is the same as not setting it.
        assert_eq!(from(&[(KEY_ENV, ""), (KEY_FILE_ENV, path)]).unwrap().id(), id(KEY));
        // The variable wins, and a wrong one is never passed over for the file.
        assert_eq!(from(&[(KEY_ENV, OTHER), (KEY_FILE_ENV, path)]).unwrap().id(), id(OTHER));
        assert_eq!(from(&[(KEY_ENV, "abc"), (KEY_FILE_ENV, path)]).err(), Some(NoKey::Unreadable));

        std::fs::write(&file, "hunter2").unwrap();
        let wrong = from(&[(KEY_FILE_ENV, path)]).err().unwrap();
        assert_eq!(wrong, NoKey::Unreadable);
        assert!(!wrong.message().contains("hunter2"), "what the file holds is never said");
        std::fs::remove_file(&file).unwrap();
    }
}
