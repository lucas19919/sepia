//! `sepia-ontology compile DIR [--out FILE]` prints one line of JSON: `ok`, the `version`, and the
//! `errors` and `warnings`, each with its `path` and a `fix`. It exits 1 when there are errors.

use std::path::PathBuf;
use std::process::ExitCode;

fn usage() -> ExitCode {
    eprintln!("usage: sepia-ontology compile DIR [--out FILE]");
    ExitCode::from(2)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [command, dir, rest @ ..] = args.as_slice() else { return usage() };
    if command != "compile" {
        return usage();
    }
    let out = match rest {
        [] => None,
        [flag, file] if flag == "--out" => Some(PathBuf::from(file)),
        _ => return usage(),
    };
    let inputs = match sepia_ontology::read_dir(&PathBuf::from(dir)) {
        Ok(i) => i,
        Err(e) => {
            println!(
                "{}",
                serde_json::json!({
                    "ok": false,
                    "version": null,
                    "errors": [{
                        "code": "cannot_read",
                        "path": dir,
                        "message": format!("Can't read this folder: {e}"),
                        "fix": "Point at a folder holding ontology.yaml.",
                    }],
                    "warnings": [],
                })
            );
            return ExitCode::FAILURE;
        }
    };
    let mut outcome = sepia_ontology::compile(&inputs);
    if let (Some(file), Some(model)) = (&out, &outcome.model)
        && let Err(e) = std::fs::write(file, serde_json::to_string_pretty(model).unwrap_or_default())
    {
        eprintln!("can't write {}: {e}", file.display());
        return ExitCode::FAILURE;
    }
    // The model is large, so the verdict line leaves it out.
    outcome.model = None;
    println!("{}", serde_json::to_string(&outcome).unwrap_or_default());
    if outcome.ok { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}
