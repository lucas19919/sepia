//! Errors and warnings. Each one names the place and the fix, because an AI reads them and corrects
//! its own draft.

use serde::Serialize;

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Diagnostic {
    pub code: String,
    pub path: String,
    pub message: String,
    pub fix: String,
}

impl Diagnostic {
    pub fn new(code: &str, path: &str, message: impl Into<String>, fix: impl Into<String>) -> Self {
        Self { code: code.into(), path: path.into(), message: message.into(), fix: fix.into() }
    }
}

#[derive(Debug, Default, Clone)]
pub struct Diags {
    pub errors: Vec<Diagnostic>,
    pub warnings: Vec<Diagnostic>,
}

impl Diags {
    pub fn error(&mut self, code: &str, path: &str, message: impl Into<String>, fix: impl Into<String>) {
        self.errors.push(Diagnostic::new(code, path, message, fix));
    }

    pub fn warn(&mut self, code: &str, path: &str, message: impl Into<String>, fix: impl Into<String>) {
        self.warnings.push(Diagnostic::new(code, path, message, fix));
    }
}

/// The closest name to `wanted`, if one is close enough to be a likely typo.
pub fn did_you_mean<'a>(wanted: &str, options: impl IntoIterator<Item = &'a str>) -> Option<String> {
    let limit = (wanted.len() / 3).max(2);
    options
        .into_iter()
        .map(|o| (distance(wanted, o), o))
        .filter(|(d, _)| *d <= limit)
        .min_by_key(|(d, _)| *d)
        .map(|(_, o)| o.to_string())
}

fn distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut prev = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let cost = usize::from(ca != cb);
            let next = (row[j + 1] + 1).min(row[j] + 1).min(prev + cost);
            prev = row[j + 1];
            row[j + 1] = next;
        }
    }
    row[b.len()]
}

/// The fix for a name that doesn't exist: the likely typo if there is one, otherwise the options.
pub fn name_fix<'a>(wanted: &str, options: impl IntoIterator<Item = &'a str>) -> String {
    let options: Vec<&str> = options.into_iter().collect();
    match did_you_mean(wanted, options.iter().copied()) {
        Some(close) => format!("Did you mean `{close}`?"),
        None if options.is_empty() => "Declare it first.".to_string(),
        None => format!("Use one of: {}.", options.join(", ")),
    }
}
