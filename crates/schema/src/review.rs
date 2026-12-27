//! The parts a person reviews in a change to the model, shared by the worker that records approvals and the engine
//! that shows each part at its reader's clearance: what the types share, each type, and each action on it. An approval
//! holds for a hash of exactly what its part covers, so a change anywhere in that part asks for a new one, and the
//! rest keep theirs.

use serde_norway::Value as Yaml;
use sha2::{Digest, Sha256};

/// The part for what the types share: compartments, interfaces, document kinds and the sources. Types are named in
/// PascalCase, so no type can be called this.
pub const SHARED: &str = "shared";

/// The value at a path of keys, if it's there.
pub fn yaml_at<'y>(value: &'y Yaml, path: &[&str]) -> Option<&'y Yaml> {
    let mut at = value;
    for key in path {
        at = at.get(*key)?;
    }
    Some(at)
}

pub fn hash_of(parts: &[Option<&Yaml>]) -> String {
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update(part.map(|p| serde_norway::to_string(p).unwrap_or_default()).unwrap_or_default().as_bytes());
        hasher.update([0]);
    }
    hasher.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// Each part of a model, in order, with the hash an approval of it holds for.
pub fn parts_of(ontology: &str, bindings: &str) -> Result<Vec<(String, String)>, String> {
    let document: Yaml = serde_norway::from_str(ontology).map_err(|e| format!("The draft isn't YAML: {e}"))?;
    let bound: Yaml = serde_norway::from_str(bindings).unwrap_or(Yaml::Null);
    // What the types share goes first. Documents are in it, and they have levels of their own.
    let shared: Vec<Option<&Yaml>> = ["compartments", "interfaces", "documents"].iter().map(|key| document.get(*key)).chain([bound.get("sources")]).collect();
    let mut parts = vec![(SHARED.to_string(), hash_of(&shared))];
    for (name, definition) in document.get("object_types").and_then(Yaml::as_mapping).into_iter().flatten() {
        let Some(ty) = name.as_str() else { continue };
        let mut body = definition.clone();
        let actions = body.as_mapping_mut().and_then(|m| m.remove("actions"));
        if let Some(security) = body.get_mut("security").and_then(Yaml::as_mapping_mut) {
            security.remove("actions");
        }
        let its_bindings: Vec<Yaml> = bound.get("bindings").and_then(Yaml::as_sequence).into_iter().flatten().filter(|b| b.get("object_type").and_then(Yaml::as_str) == Some(ty)).cloned().collect();
        parts.push((ty.to_string(), hash_of(&[Some(&body), Some(&Yaml::Sequence(its_bindings))])));
        for (action, written) in actions.iter().filter_map(Yaml::as_mapping).flatten() {
            let Some(action) = action.as_str() else { continue };
            let hash = hash_of(&[Some(written), yaml_at(definition, &["security", "actions", action]), yaml_at(definition, &["security", "releases"])]);
            parts.push((format!("{ty}.{action}"), hash));
        }
    }
    Ok(parts)
}

/// A part of a model as it's written: its definition, and for a type, its bindings, as one piece of YAML. A type's
/// actions are parts of their own, so they're left out of it.
pub fn part_text(ontology: &str, bindings: &str, part: &str) -> Option<String> {
    let document: Yaml = serde_norway::from_str(ontology).ok()?;
    let bound: Yaml = serde_norway::from_str(bindings).unwrap_or(Yaml::Null);
    let mut out = serde_norway::Mapping::new();
    if part == SHARED {
        for key in ["compartments", "interfaces", "documents"] {
            if let Some(value) = document.get(key) {
                out.insert(Yaml::from(key), value.clone());
            }
        }
        if let Some(sources) = bound.get("sources") {
            out.insert(Yaml::from("sources"), sources.clone());
        }
    } else {
        match part.split_once('.') {
            None => {
                let mut body = yaml_at(&document, &["object_types", part])?.clone();
                if let Some(map) = body.as_mapping_mut() {
                    map.remove("actions");
                }
                if let Some(security) = body.get_mut("security").and_then(Yaml::as_mapping_mut) {
                    security.remove("actions");
                }
                out.insert(Yaml::from(part), body);
                let its: Vec<Yaml> = bound.get("bindings").and_then(Yaml::as_sequence).into_iter().flatten().filter(|b| b.get("object_type").and_then(Yaml::as_str) == Some(part)).cloned().collect();
                if !its.is_empty() {
                    out.insert(Yaml::from("bindings"), Yaml::Sequence(its));
                }
            }
            Some((ty, action)) => {
                out.insert(Yaml::from(action), yaml_at(&document, &["object_types", ty, "actions", action])?.clone());
                if let Some(security) = yaml_at(&document, &["object_types", ty, "security", "actions", action]) {
                    out.insert(Yaml::from("security"), security.clone());
                }
            }
        }
    }
    serde_norway::to_string(&Yaml::Mapping(out)).ok()
}

use sepia_ontology::check::{Checker, Need};

/// What reading every bit of a part needs in one model, or `None` if the model hasn't got it: for a type, its own read
/// and that of each value, link, measure and rule it declares, which are what its part holds; for an action, running
/// it; and for what the types share, every kind of document. A link another type declares to it is in that type's part.
/// Someone sees a part of a change only if they're cleared for this in the live model and the draft both, so they
/// never review what they couldn't read.
pub fn part_need(checker: &Checker<'_>, part: &str) -> Option<Need> {
    let ont = checker.ont;
    if part == SHARED {
        let mut need = Need::default();
        for kind in ont.documents.values() {
            need.join(&checker.need_of(&kind.read));
        }
        return Some(need);
    }
    match part.split_once('.') {
        None => {
            let t = ont.object_types.get(part)?;
            let mut need = checker.read_need(part);
            for member in t.properties.keys().chain(t.links.keys()).chain(t.functions.keys()).chain(t.rules.keys()) {
                need.join(&checker.member_need(part, member));
            }
            Some(need)
        }
        Some((ty, action)) => {
            ont.object_types.get(ty)?.actions.get(action)?;
            Some(checker.run_need(ty, action))
        }
    }
}

/// Whether someone could read `to` without being cleared for `from`: whether `to` is lower in level, or needs fewer
/// compartments.
fn lower(to: &Need, from: &Need) -> bool {
    !to.covers(from)
}

/// Whether a part, as `to` has it, lets anyone see or do more of what the live model `from` already holds: it, one of its
/// members or an action needs less than it did, or a condition that raised records is gone. What's new isn't counted,
/// as it isn't when an app that only adds is installed.
pub fn lowers(from: &Checker<'_>, to: &Checker<'_>, part: &str) -> bool {
    match part.split_once('.') {
        _ if part == SHARED => to.ont.documents.iter().any(|(name, kind)| from.ont.documents.get(name).is_some_and(|was| lower(&to.need_of(&kind.read), &from.need_of(&was.read)))),
        None => {
            let (Some(now), Some(was)) = (to.ont.object_types.get(part), from.ont.object_types.get(part)) else { return false };
            let members = from.member_names(part);
            let raises = |t: &sepia_ontology::model::ObjectType| t.security.raise.iter().map(|r| format!("{r:?}")).collect::<Vec<_>>();
            let kept = raises(now);
            lower(&to.read_need(part), &from.read_need(part))
                || to.member_names(part).iter().any(|m| members.contains(m) && lower(&to.member_need(part, m), &from.member_need(part, m)))
                || raises(was).iter().any(|r| !kept.contains(r))
        }
        Some((ty, action)) => {
            let has = |c: &Checker<'_>| c.ont.object_types.get(ty).is_some_and(|t| t.actions.contains_key(action));
            has(from) && has(to) && lower(&to.run_need(ty, action), &from.run_need(ty, action))
        }
    }
}

/// Whether bringing a part back as `to` has it lets anyone see or do more than the live model `from` does: it's new to
/// the live model, it or a member of it needs less, a member is new, a condition that raised records is gone, or for
/// an action, anything about it differs, since an older action may send or show more. What the types share widens
/// with a source or a kind of document that's new, or a kind that needs less.
pub fn widens(from: &Checker<'_>, to: &Checker<'_>, part: &str) -> bool {
    if part == SHARED {
        let sources = |c: &Checker<'_>| c.bindings.map(|b| b.sources.keys().cloned().collect::<Vec<_>>()).unwrap_or_default();
        let had = sources(from);
        if sources(to).iter().any(|s| !had.contains(s)) {
            return true;
        }
        return to.ont.documents.iter().any(|(name, kind)| match from.ont.documents.get(name) {
            None => true,
            Some(was) => lower(&to.need_of(&kind.read), &from.need_of(&was.read)),
        });
    }
    match part.split_once('.') {
        None => {
            let (Some(now), Some(was)) = (to.ont.object_types.get(part), from.ont.object_types.get(part)) else { return to.ont.object_types.contains_key(part) };
            if lower(&to.read_need(part), &from.read_need(part)) {
                return true;
            }
            let members = from.member_names(part);
            for member in to.member_names(part) {
                if !members.contains(&member) || lower(&to.member_need(part, &member), &from.member_need(part, &member)) {
                    return true;
                }
            }
            let raises = |t: &sepia_ontology::model::ObjectType| t.security.raise.iter().map(|r| format!("{r:?}")).collect::<Vec<_>>();
            let kept = raises(now);
            raises(was).iter().any(|r| !kept.contains(r))
        }
        Some((ty, action)) => {
            let now = to.ont.object_types.get(ty).and_then(|t| t.actions.get(action));
            let was = from.ont.object_types.get(ty).and_then(|t| t.actions.get(action));
            match (now, was) {
                (Some(now), Some(was)) => {
                    format!("{now:?}") != format!("{was:?}")
                        || format!("{:?}", to.ont.object_types[ty].security.actions.get(action)) != format!("{:?}", from.ont.object_types[ty].security.actions.get(action))
                        || lower(&to.run_need(ty, action), &from.run_need(ty, action))
                }
                (Some(_), None) => true,
                _ => false,
            }
        }
    }
}
