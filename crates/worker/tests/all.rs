//! Every suite of the worker's tests, in one binary, so the crate's tests link once. Each suite is a module named
//! after its file, so one runs as `cargo test -p sepia-worker --test all sync::`. They need the containers from
//! `docker compose up` in `deploy/`, and Python with the connectors' packages. A new file in tests/ goes in the list.

/// Each suite is a module, and its source is kept beside its name, so a template made from an older version of the
/// suite is known to be stale.
macro_rules! suites {
    ($($suite:ident),* $(,)?) => {
        $(mod $suite;)*
        pub const SUITES: &[(&str, &str)] = &[$((stringify!($suite), include_str!(concat!(stringify!($suite), ".rs")))),*];
    };
}

suites!(apps, backups, billing, build_tools, calendars, connect, cursors, custom_apps, email, email_workspace, erasure, files, finalized, hubspot, import, jobs, joined, lake, mail, managed_mail, master, mentions, merge, messy, migrations, onboard, outbox, owned, part_grids, pdfs, projects, proof, public_links, says, screening, shop_and_work, showcase, sources, supply, sync, transforms, undo_windows, watch);

#[path = "../../../tests/fakes/http_server.rs"]
mod fake_http;
#[path = "../../../tests/fakes/model.rs"]
mod fake_model;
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
