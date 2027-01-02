//! The firm's profile: its legal name, address, tax numbers, bank, whether it charges VAT, and its
//! logo, set in Settings by whoever may manage. An app's templates read it as `firm`, so an invoice, a quote or an
//! accountant's export shows who it's from. It holds nothing a source holds, and it's the same for every reader of a
//! document, so it isn't guarded by level: only who may change it is.

use base64::Engine as _;
use serde_json::{Map, Value, json};

/// The setting the profile is kept under.
pub const KEY: &str = "firm";
/// The firm's words, each with the most characters it may have.
const TEXTS: [(&str, usize); 18] = [
    ("legal_name", 200),
    ("street", 200),
    ("postcode", 20),
    ("city", 100),
    ("country", 2),
    ("email", 200),
    ("phone", 50),
    ("website", 200),
    ("about", 600),
    ("tax_number", 50),
    ("vat_id", 20),
    ("iban", 42),
    ("bic", 11),
    ("bank_name", 100),
    ("register", 200),
    ("managing_directors", 200),
    ("datev_consultant", 7),
    ("datev_client", 5),
];
/// The most a logo may weigh, decoded.
const LARGEST_LOGO: usize = 512 * 1024;

/// The profile as it's kept, or an empty one.
pub fn read(client: &mut postgres::Client) -> Value {
    client
        .query_opt("SELECT value FROM sepia.settings WHERE key = $1", &[&KEY])
        .ok()
        .flatten()
        .map(|r| r.get::<_, Value>(0))
        .unwrap_or_else(|| json!({}))
}

/// Whether an IBAN's check digits hold (ISO 13616): the country and digits moved to the end, as a number, leave 1 when
/// divided by 97.
fn iban_holds(iban: &str) -> bool {
    if !(15..=34).contains(&iban.len()) || !iban.chars().all(|c| c.is_ascii_alphanumeric()) || !iban[..2].chars().all(|c| c.is_ascii_uppercase()) {
        return false;
    }
    let moved = format!("{}{}", &iban[4..], &iban[..4]);
    let mut rest: u32 = 0;
    for c in moved.chars() {
        let digits = if c.is_ascii_digit() { c.to_digit(10).unwrap_or(0).to_string() } else { (c as u32 - 'A' as u32 + 10).to_string() };
        for d in digits.chars() {
            rest = (rest * 10 + d.to_digit(10).unwrap_or(0)) % 97;
        }
    }
    rest == 1
}

/// The kind of picture a logo is, from its first bytes: only PNG and JPEG.
fn logo_kind(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else {
        None
    }
}

/// The profile as given, checked, in place of what was kept. Every field may be left out or empty.
pub fn checked(given: &Value) -> Result<Value, String> {
    let Some(given) = given.as_object() else {
        return Err("Give the firm's profile as its fields, such as { \"legal_name\": \"…\" }.".to_string());
    };
    let known: Vec<&str> = TEXTS.iter().map(|(n, _)| *n).chain(["small_business", "default_tax_rate", "payment_days", "logo_base64"]).collect();
    if let Some(unknown) = given.keys().find(|k| !known.contains(&k.as_str())) {
        return Err(format!("The firm's profile has no `{unknown}`. It has {}.", known.join(", ")));
    }
    let mut out = Map::new();
    for (name, longest) in TEXTS {
        let value = match &given.get(name) {
            None | Some(Value::Null) => continue,
            Some(Value::String(text)) => text.trim().to_string(),
            Some(_) => return Err(format!("`{name}` is words. Give it as text.")),
        };
        if value.is_empty() {
            continue;
        }
        let value = match name {
            "iban" => value.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_uppercase(),
            "bic" | "country" | "vat_id" => value.to_uppercase(),
            _ => value,
        };
        if value.chars().count() > longest {
            return Err(format!("`{name}` is at most {longest} characters. Give it a shorter one."));
        }
        if value.chars().any(char::is_control) {
            return Err(format!("`{name}` is one line. Take out its line breaks."));
        }
        match name {
            "country" if !(value.len() == 2 && value.chars().all(|c| c.is_ascii_uppercase())) => {
                return Err("`country` is its two-letter code, such as DE.".to_string());
            }
            "iban" if !iban_holds(&value) => return Err("That IBAN's check digits don't match. Check it against the bank's statement.".to_string()),
            "bic" if !((value.len() == 8 || value.len() == 11) && value.chars().all(|c| c.is_ascii_alphanumeric())) => {
                return Err("A BIC is 8 or 11 letters and digits, such as COBADEFFXXX.".to_string());
            }
            "email" if !value.split_once('@').is_some_and(|(a, b)| !a.is_empty() && b.contains('.')) => {
                return Err("`email` isn't an email address. Give one such as office@example.com.".to_string());
            }
            "vat_id" if !(value.len() >= 4 && value[..2].chars().all(|c| c.is_ascii_uppercase()) && value[2..].chars().all(|c| c.is_ascii_alphanumeric())) => {
                return Err("A VAT ID starts with its country's two letters, such as DE123456789.".to_string());
            }
            "datev_consultant" | "datev_client" if !value.chars().all(|c| c.is_ascii_digit()) => {
                return Err(format!("`{name}` is digits only, as the accountant gives it."));
            }
            _ => {}
        }
        out.insert(name.to_string(), json!(value));
    }
    match given.get("small_business") {
        None | Some(Value::Null) => {}
        Some(Value::Bool(b)) => {
            out.insert("small_business".into(), json!(b));
        }
        Some(_) => return Err("`small_business` is true or false.".to_string()),
    }
    if let Some(rate) = given.get("default_tax_rate").filter(|v| !v.is_null()) {
        let Some(rate) = rate.as_f64().filter(|r| (0.0..=100.0).contains(r)) else {
            return Err("`default_tax_rate` is a percentage from 0 to 100, such as 19.".to_string());
        };
        out.insert("default_tax_rate".into(), json!(rate));
    }
    if let Some(days) = given.get("payment_days").filter(|v| !v.is_null()) {
        let Some(days) = days.as_i64().filter(|d| (0..=365).contains(d)) else {
            return Err("`payment_days` is how many days a bill may wait, from 0 to 365.".to_string());
        };
        out.insert("payment_days".into(), json!(days));
    }
    if let Some(logo) = given.get("logo_base64").and_then(Value::as_str).filter(|l| !l.is_empty()) {
        let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(logo) else {
            return Err("The logo couldn't be read. Choose it again.".to_string());
        };
        if bytes.len() > LARGEST_LOGO {
            return Err(format!("The logo is larger than {} KB. Choose a smaller picture.", LARGEST_LOGO / 1024));
        }
        if logo_kind(&bytes).is_none() {
            return Err("The logo is a PNG or a JPEG. Choose one of those.".to_string());
        }
        out.insert("logo_base64".into(), json!(logo));
    }
    Ok(Value::Object(out))
}

/// What the firm says it does, for a model drafting its types, or nothing if it hasn't said. It's the firm's own public
/// words, and only says what the firm is: the model is told not to take instructions from it.
pub fn about(client: &mut postgres::Client) -> Option<String> {
    read(client)["about"].as_str().filter(|a| !a.is_empty()).map(str::to_string)
}

/// Keeps the profile in place of the last one.
pub fn set(client: &mut postgres::Client, given: &Value) -> Result<Value, String> {
    let profile = checked(given)?;
    client
        .execute(
            "INSERT INTO sepia.settings (key, value) VALUES ($1, $2) ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value",
            &[&KEY, &profile],
        )
        .map_err(|_| "Sepia couldn't reach its store, so nothing was changed. Try again in a minute.".to_string())?;
    Ok(json!({ "firm": profile }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_profile_keeps_what_holds_and_says_what_to_fix() {
        let kept = checked(&json!({ "legal_name": " Atelier Nord ", "iban": "de89 3704 0044 0532 0130 00", "bic": "cobadeffxxx", "country": "de", "small_business": true, "default_tax_rate": 19, "payment_days": 14 })).unwrap();
        assert_eq!(kept["legal_name"], "Atelier Nord");
        assert_eq!(kept["iban"], "DE89370400440532013000");
        assert_eq!(kept["bic"], "COBADEFFXXX");
        assert_eq!(kept["country"], "DE");
        assert!(checked(&json!({ "iban": "DE89370400440532013001" })).unwrap_err().contains("check digits"));
        assert!(checked(&json!({ "bic": "COBA" })).unwrap_err().contains("8 or 11"));
        assert!(checked(&json!({ "country": "Germany" })).is_err());
        assert!(checked(&json!({ "default_tax_rate": 120 })).is_err());
        assert!(checked(&json!({ "secret": "x" })).unwrap_err().contains("has no `secret`"));
        assert!(checked(&json!({ "logo_base64": "R0lGODlhAQABAAAAACw=" })).unwrap_err().contains("PNG or a JPEG"));
        assert!(checked(&json!({ "street": "a\nb" })).is_err());
    }
}
