//! Search by meaning. `embed` turns text into vectors with a model kept on this machine, so a firm's data
//! never leaves it, `index` keeps the search tables up to date with what's stored, and `passages` does the same for what
//! documents and email say. `rerank` sorts what a search found, `scan` reads the pages that are only a picture, `local` is
//! the models on this machine, and `scale` is how close a match has to be with a model Sepia doesn't know.

pub mod embed;
mod held;
pub mod index;
pub mod local;
pub mod passages;
pub mod rerank;
pub mod scale;
pub mod scan;

/// SQL that gives text as search compares it: without case, accents or full-width letters, so `Pena` finds `Peña`,
/// `Елкин` finds `Ёлкин` and `Strasse` finds `Straße`. Both sides are folded, and what's stored and shown isn't. Plain
/// Latin text only has its case dropped, which is all most text needs. `expr` is read twice, so it's a column, a
/// parameter or a literal.
pub fn folded(expr: &str) -> String {
    // The marks a letter is taken apart into: Latin's, Greek's and Cyrillic's accents, and Arabic's vowels and hamzas.
    const MARKS: &str = "\\0300\\0301\\0302\\0303\\0304\\0306\\0307\\0308\\0309\\030A\\030B\\030C\\0311\\031B\\0323\\0324\\0325\\0326\\0327\\0328\\0331\\064B\\064C\\064D\\064E\\064F\\0650\\0651\\0652\\0653\\0654\\0655";
    let apart = format!("normalize(replace(replace(replace(lower({expr}), 'ß', 'ss'), 'æ', 'ae'), 'œ', 'oe'), NFKD)");
    format!("(CASE WHEN octet_length({expr}) = length({expr}) THEN lower({expr}) ELSE translate({apart}, U&'ıłøđς{MARKS}', 'ilodσ') END)")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folded_fast_paths_ascii_and_normalizes_unicode() {
        let sql = folded("r.name");
        assert!(sql.contains("octet_length(r.name) = length(r.name)"));
        assert!(sql.contains("NFKD"));
        assert!(sql.contains("'ß', 'ss'"));
    }
}
