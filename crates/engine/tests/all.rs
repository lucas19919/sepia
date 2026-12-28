//! Every suite of the engine's tests, in one binary, so the crate's tests link once. Each suite is a module named after
//! its file, so one runs as `cargo test -p sepia-engine --test all guard::`.
//!
//! A new file in tests/ goes in the list below, and `every_file_is_a_suite` fails until it does.

/// Each suite is a module, and its source is kept beside its name, so a template made from an older version of the
/// suite is known to be stale.
macro_rules! suites {
    ($($suite:ident),* $(,)?) => {
        $(mod $suite;)*
        pub const SUITES: &[(&str, &str)] = &[$((stringify!($suite), include_str!(concat!(stringify!($suite), ".rs")))),*];
    };
}

suites!(acting, agent_evals, analysis, attachments, batch, datasets, decided, decision, documents, duplicates, evals, explore, exports, facts, feedback, follows, gaps, health, home, impact, known, lineage, matches, meaning, model, notes, orient, own, past, paths, questions, queue, quotes, real, retrieval, security_audit, setups, sources, studio, toolkit, trust, undo, value, working);

#[path = "../../../tests/fakes/model.rs"]
mod fake_model;
#[path = "../../../tests/fakes/runner.rs"]
mod fake_runner;
#[path = "../../../tests/support/store.rs"]
mod store;

#[test]
fn every_file_is_a_suite() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_stem().unwrap().to_string_lossy().to_string();
        let suite = if path.is_dir() { path.join("main.rs").exists() } else { path.extension().is_some_and(|e| e == "rs") && name != "all" };
        assert!(
            !suite || SUITES.iter().any(|(s, _)| *s == name),
            "{} isn't run: cargo only runs tests/all.rs. Add `{name}` to the list of suites in tests/all.rs.",
            path.display()
        );
    }
}
