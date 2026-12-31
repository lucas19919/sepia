//! Compiles the Sepia ontology language: checks one ontology against spec section 15, works out its
//! security requirements, and produces a versioned model for the engine to run.

pub mod cel;
pub mod check;
pub mod diag;
pub mod diff;
pub mod infer;
pub mod load;
pub mod model;
pub mod output;
pub mod sql;

use diag::{Diagnostic, Diags};
use indexmap::IndexMap;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::path::Path;

/// The language's spec, so whatever writes an ontology reads the rules this compiler checks.
pub const SPEC: &str = include_str!("../SPEC.md");

/// The standard interfaces and capabilities of language 0.2, written in the language (spec sections 10 and 14).
pub const STANDARD: &str = include_str!("standard.yaml");

/// The text of an ontology and the files beside it.
#[derive(Debug, Default, Clone)]
pub struct Inputs {
    pub ontology: String,
    pub bindings: Option<String>,
    /// System name and profile text.
    pub connectors: Vec<(String, String)>,
}

#[derive(Debug, Serialize)]
pub struct Outcome {
    pub ok: bool,
    /// A hash of the inputs, present once the ontology compiles.
    pub version: Option<String>,
    pub errors: Vec<Diagnostic>,
    pub warnings: Vec<Diagnostic>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<serde_json::Value>,
}

/// A compiled ontology, for the code that runs it.
#[derive(Debug)]
pub struct Compiled {
    pub ontology: model::Ontology,
    pub bindings: Option<model::Bindings>,
    pub profiles: IndexMap<String, model::Profile>,
    pub version: String,
    pub model: serde_json::Value,
    pub warnings: Vec<Diagnostic>,
    /// Precomputed inverse links, expression reads, and inferred security needs from `compile_full`.
    pub checked: check::Prechecked,
}

pub fn compile(inputs: &Inputs) -> Outcome {
    match compile_full(inputs) {
        Ok(c) => Outcome { ok: true, version: Some(c.version), errors: Vec::new(), warnings: c.warnings, model: Some(c.model) },
        Err(outcome) => outcome,
    }
}

/// Like `compile`, but also hands back the parsed ontology, or the errors if it doesn't compile.
pub fn compile_full(inputs: &Inputs) -> Result<Compiled, Outcome> {
    let mut d = Diags::default();
    let Some(raw) = load::parse_yaml(&inputs.ontology, "ontology.yaml", &mut d) else {
        return Err(finish(d));
    };
    let ontology = load::ontology(&raw, &mut d);
    let bindings = inputs.bindings.as_ref().and_then(|text| {
        load::parse_yaml(text, "bindings.yaml", &mut d).map(|v| load::bindings(&v, &mut d))
    });
    let mut profiles: IndexMap<String, model::Profile> = IndexMap::new();
    for (system, text) in &inputs.connectors {
        let file = format!("connectors.{system}");
        if let Some(v) = load::parse_yaml(text, &file, &mut d) {
            profiles.insert(system.clone(), load::profile(&v, &file, &mut d));
        }
    }
    let version = version_of(inputs);
    let (model, checked) = {
        let checker = check::Checker::new(&ontology, bindings.as_ref(), &profiles);
        checker.run();
        let found = checker.diags.borrow().clone();
        d.errors.extend(found.errors);
        d.warnings.extend(found.warnings);
        if !d.errors.is_empty() {
            return Err(finish(d));
        }
        let model = output::model(&checker, &version);
        (model, checker.into_prechecked())
    };
    Ok(Compiled { ontology, bindings, profiles, version, model, warnings: d.warnings, checked })
}

fn finish(d: Diags) -> Outcome {
    Outcome { ok: d.errors.is_empty(), version: None, errors: d.errors, warnings: d.warnings, model: None }
}

fn version_of(inputs: &Inputs) -> String {
    let mut hash = Sha256::new();
    hash.update(inputs.ontology.as_bytes());
    if let Some(b) = &inputs.bindings {
        hash.update(b.as_bytes());
    }
    for (name, text) in &inputs.connectors {
        hash.update(name.as_bytes());
        hash.update(text.as_bytes());
    }
    hash.finalize().iter().take(8).map(|b| format!("{b:02x}")).collect()
}

/// Reads `ontology.yaml`, and `bindings.yaml` and `connectors/*.yaml` if they're there.
pub fn read_dir(dir: &Path) -> std::io::Result<Inputs> {
    let mut inputs = Inputs { ontology: std::fs::read_to_string(dir.join("ontology.yaml"))?, ..Inputs::default() };
    let bindings = dir.join("bindings.yaml");
    if bindings.exists() {
        inputs.bindings = Some(std::fs::read_to_string(bindings)?);
    }
    let connectors = dir.join("connectors");
    if connectors.is_dir() {
        let mut files: Vec<_> = std::fs::read_dir(connectors)?.collect::<Result<_, _>>()?;
        files.sort_by_key(|f| f.file_name());
        for file in files {
            let path = file.path();
            if path.extension().is_some_and(|e| e == "yaml" || e == "yml")
                && let Some(stem) = path.file_stem().and_then(|s| s.to_str())
            {
                inputs.connectors.push((stem.to_string(), std::fs::read_to_string(&path)?));
            }
        }
    }
    Ok(inputs)
}
