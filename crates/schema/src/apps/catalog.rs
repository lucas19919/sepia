//! What's listed and installable: the packs in a folder, the apps a published model has installed, whether a pack
//! installs into the live model, and the summaries a model drafts a pack against.

use super::{Installed, Pack, check_pack, check_views, install_transforms, install_with, read_pack};
use serde_json::{Value, json};
use serde_norway::Value as Yaml;
use std::path::Path;

/// Installs a pack into the live model without keeping anything, as a check: the install has to work out, the model it
/// makes has to compile, and every view has to fit it. Says what the install would do, or every problem found, each with
/// its fix. `needed` is what the install of each app it needs recorded.
pub fn dry_run(live: &sepia_ontology::Inputs, pack: &Pack, joins: &Value, needed: &[Value]) -> Result<Value, Vec<String>> {
    dry_run_with(live, None, pack, joins, needed)
}

/// The same, given the live model's `transforms.yaml`, which a pack's own steps are added to.
pub fn dry_run_with(live: &sepia_ontology::Inputs, live_transforms: Option<&str>, pack: &Pack, joins: &Value, needed: &[Value]) -> Result<Value, Vec<String>> {
    let live_bindings = live.bindings.clone().filter(|b| !b.trim().is_empty()).unwrap_or_else(|| "language: \"0.1\"\nsources: {}\nbindings: []\n".to_string());
    let shape = check_pack(pack);
    if !shape.is_empty() {
        return Err(shape);
    }
    let installed = install_with(&live.ontology, &live_bindings, &live.connectors, pack, joins, needed).map_err(|why| vec![why])?;
    let compiled = sepia_ontology::compile_full(&sepia_ontology::Inputs { ontology: installed.ontology.clone(), bindings: Some(installed.bindings.clone()), connectors: installed.connectors.clone() }).map_err(|outcome| {
        outcome.errors.iter().take(10).map(|d| format!("With the app installed, the model doesn't compile at {}: {} {}", d.path, d.message, d.fix)).collect::<Vec<_>>()
    })?;
    let mut problems = installed_problems(&installed, &compiled);
    let transforms = install_transforms(live_transforms, pack).map_err(|why| vec![why])?;
    problems.extend(floor_problems(&compiled, transforms.as_deref()));
    if !problems.is_empty() {
        return Err(problems);
    }
    Ok(json!({ "adds": installed.record["added"], "links": installed.record["links"], "taken_over": installed.record["taken_over"], "types": installed.record["types"] }))
}

/// What's wrong with an installed pack against the model it makes, each with its fix: its views, and what it means,
/// whether its app.yaml or the language says it: its documents, public pages, undo windows and grids.
pub fn installed_problems(installed: &Installed, compiled: &sepia_ontology::Compiled) -> Vec<String> {
    let record = crate::meaning::of_record(&installed.record, &compiled.ontology);
    let views = serde_norway::to_value(json!({ "name": record["name"], "icon": record["icon"], "entries": record["entries"], "agents": record["agents"] })).unwrap_or(Yaml::Null);
    let mut problems = check_views(&views, &compiled.ontology);
    problems.extend(crate::documents::check(&record, &compiled.ontology));
    problems.extend(crate::waits::check(&record, &compiled.ontology));
    problems.extend(crate::parts::check(&record, &compiled.ontology));
    problems
}

/// What a model's staged transforms fill that's less protected than the sources they read, as the language refuses for
/// a binding that reads a source directly, each with its fix. Empty without a `transforms.yaml`.
pub fn floor_problems(compiled: &sepia_ontology::Compiled, transforms: Option<&str>) -> Vec<String> {
    let (Some(text), Some(bindings)) = (transforms, compiled.bindings.as_ref()) else { return Vec::new() };
    let sources: Vec<String> = bindings.sources.keys().cloned().collect();
    match crate::transforms::parse(text, &sources) {
        Ok(steps) => crate::transforms::below_floor(&compiled.ontology, bindings, &steps),
        Err(found) => found.into_iter().map(|p| format!("transforms.yaml can't be read at `{}`: {} {}", p.path, p.message, p.fix)).collect(),
    }
}

/// Every pack in a folder, by name. A folder that isn't a pack is left out.
pub fn read_packs(dir: &Path) -> Vec<Result<Pack, String>> {
    let mut found: Vec<_> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.join("app.yaml").is_file()).collect();
    found.sort();
    found.iter().map(|p| read_pack(p)).collect()
}

/// The apps a published model has installed, from what its review kept.
pub fn installed(review: &Value) -> Vec<Value> {
    let mut apps = review["apps"].as_array().cloned().unwrap_or_default();
    for app in apps.iter_mut().filter(|a| a["entries"].is_array()) {
        super::mend_views(&mut app["entries"]);
    }
    apps
}
