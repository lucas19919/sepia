//! The secrets of links for people outside. A signing link's secret and the codes that confirm it
//! are made where they're sent, by the outbox worker, and kept only as a SHA-256, each hashed with what it's for, so a
//! hash of one can't stand for another. Nothing here prints, formats or logs a secret or a code.

use ring::rand::{SecureRandom, SystemRandom};
use sha2::{Digest, Sha256};

/// How long a secret is, in hex digits: 32 random bytes.
const SECRET_DIGITS: usize = 64;

fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0u8; N];
    SystemRandom::new().fill(&mut bytes).expect("the system gives random bytes");
    bytes
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn sha256(parts: &[&str]) -> String {
    format!("{:x}", Sha256::digest(parts.join("\u{0}").as_bytes()))
}

/// A new link's secret: 32 random bytes, as 64 hex digits.
pub fn new_secret() -> String {
    hex(&random::<32>())
}

/// Whether text could be a link's secret, so nothing else is hashed and looked up.
pub fn is_a_secret(text: &str) -> bool {
    text.len() == SECRET_DIGITS && text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// What a link's secret is kept as.
pub fn secret_hash(secret: &str) -> String {
    sha256(&["sepia public link", secret])
}

/// A new six-digit code, each of the million as likely as the others.
pub fn new_code() -> String {
    // The largest multiple of a million below 2^32, so taking the remainder favours no code.
    const FAIR: u32 = 4_294_000_000;
    loop {
        let n = u32::from_le_bytes(random::<4>());
        if n < FAIR {
            return format!("{:06}", n % 1_000_000);
        }
    }
}

/// Whether text is six digits, as a code is.
pub fn is_a_code(text: &str) -> bool {
    text.len() == 6 && text.bytes().all(|b| b.is_ascii_digit())
}

/// What a link's code is kept as: hashed with the link it's for, so it confirms no other.
pub fn code_hash(link: i64, code: &str) -> String {
    sha256(&["sepia public link code", &link.to_string(), code])
}

/// What a network address is kept as in a signature's protocol: hashed with the link's secret, which Sepia doesn't keep.
/// There are few enough addresses to try them all against a hash of one alone, so nobody can read the address from this,
/// and whoever holds the link can still show it's theirs.
pub fn address_hash(secret: &str, address: &str) -> String {
    sha256(&["sepia signed from", secret, address])
}

/// A request form's address: 12 random bytes, as 24 hex digits. It isn't a secret, but it isn't guessed either.
pub fn new_slug() -> String {
    hex(&random::<12>())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_and_codes_are_random_and_hashed_with_what_they_are_for() {
        let (a, b) = (new_secret(), new_secret());
        assert_ne!(a, b);
        assert!(is_a_secret(&a) && !is_a_secret("not-a-secret") && !is_a_secret(&a.to_uppercase()));
        assert_ne!(secret_hash(&a), secret_hash(&b));
        let code = new_code();
        assert!(is_a_code(&code), "{code}");
        assert_ne!(code_hash(1, &code), code_hash(2, &code), "a code confirms only its own link");
        assert_eq!(address_hash(&a, "203.0.113.7"), address_hash(&a, "203.0.113.7"));
        assert_ne!(address_hash(&a, "203.0.113.7"), address_hash(&b, "203.0.113.7"), "an address can't be found by trying them all");
        assert_eq!(new_slug().len(), 24);
    }
}
