//! Carrying a draft over to the live model as it is now. A draft holds the model it started from and its own changes, so
//! once someone else publishes, three versions are compared: the model it started from, the live one and the draft. What
//! only one of them changed is kept, and where both changed the same thing the live one stays, since a person has
//! already published that.

use crate::apps::update::{keep_security, merged, merged_maps};
use crate::review::{SHARED, parts_of};
use serde_norway::{Mapping, Value as Yaml};

/// A model's two files.
#[derive(Clone, Copy)]
pub struct Texts<'t> {
    pub ontology: &'t str,
    pub bindings: &'t str,
}

#[derive(Debug)]
pub struct Carried {
    pub ontology: String,
    pub bindings: String,
    /// The parts the live model and the draft both changed, each its own way. Nobody has seen them as they are now.
    pub both: Vec<String>,
    /// Whether what the types share holds what both added to it, such as a source each, with nothing they disagreed on.
    pub shared_joined: bool,
}

/// Whether two versions of one thing changed it without touching the same place.
fn agree(base: Option<&Yaml>, live: Option<&Yaml>, new: Option<&Yaml>) -> bool {
    if live == new || base == live || base == new {
        return true;
    }
    match (live, new) {
        (Some(Yaml::Mapping(l)), Some(Yaml::Mapping(n))) => l.keys().chain(n.keys()).all(|key| agree(base.and_then(|b| b.get(key)), l.get(key), n.get(key))),
        (Some(Yaml::Sequence(l)), Some(Yaml::Sequence(n))) => l.iter().chain(n).all(Yaml::is_string),
        _ => false,
    }
}

fn read(text: &str, what: &str) -> Result<Yaml, String> {
    if text.trim().is_empty() {
        return Ok(Yaml::Mapping(Mapping::new()));
    }
    serde_norway::from_str(text).map_err(|e| format!("The {what} isn't YAML: {e}"))
}

fn map(doc: &Yaml, key: &str) -> Mapping {
    doc.get(key).and_then(Yaml::as_mapping).cloned().unwrap_or_default()
}

/// The bindings, each named by the type it fills, what it reads and its key, so two versions of one are compared with
/// each other. A second of the same name gets a number.
fn named(doc: &Yaml) -> Vec<(String, Yaml)> {
    let mut out: Vec<(String, Yaml)> = Vec::new();
    for binding in doc.get("bindings").and_then(Yaml::as_sequence).into_iter().flatten() {
        let said = |key: &str| binding.get(key).map(|v| serde_norway::to_string(v).unwrap_or_default()).unwrap_or_default();
        let name = ["object_type", "from", "source", "sources", "source_key"].map(said).join("|");
        let same = out.iter().filter(|(n, _)| n.split('#').next() == Some(name.as_str())).count();
        out.push((if same == 0 { name } else { format!("{name}#{same}") }, binding.clone()));
    }
    out
}

fn hash_in<'p>(parts: &'p [(String, String)], part: &str) -> Option<&'p String> {
    parts.iter().find(|(p, _)| p == part).map(|(_, hash)| hash)
}

/// A merged file, as one of the two wrote it where it says the same as theirs, comments and all.
fn written(document: Yaml, live: (&Yaml, &str), draft: (&Yaml, &str)) -> Result<String, String> {
    for (theirs, text) in [live, draft] {
        if document == *theirs {
            return Ok(text.to_string());
        }
    }
    serde_norway::to_string(&document).map_err(|e| format!("The draft can't be written: {e}"))
}

/// The draft with what's live now beneath it. `base` is the model the draft started from, or nothing for a draft that
/// started before anything was live.
pub fn carry(base: Option<Texts<'_>>, live: Texts<'_>, draft: Texts<'_>) -> Result<Carried, String> {
    let nothing = Texts { ontology: "", bindings: "" };
    let started = base.unwrap_or(nothing);
    let (was, now, new) = (read(started.ontology, "model it started from")?, read(live.ontology, "live model")?, read(draft.ontology, "draft")?);
    let mut shared_agrees = ["compartments", "interfaces", "documents"].iter().all(|key| agree(was.get(*key), now.get(*key), new.get(*key)));
    // What only the draft changed stays as it was written, comments and all.
    let ontology = if was == now {
        draft.ontology.to_string()
    } else {
        let empty = Mapping::new();
        let (base_doc, live_doc, new_doc) = (was.as_mapping().unwrap_or(&empty), now.as_mapping().unwrap_or(&empty), new.as_mapping().unwrap_or(&empty));
        let mut document = merged_maps(Some(base_doc), live_doc, new_doc, 3);
        let (live_types, new_types) = (map(&now, "object_types"), map(&new, "object_types"));
        if let Some(types) = document.get_mut("object_types").and_then(Yaml::as_mapping_mut) {
            for (name, ty) in types.iter_mut() {
                // A member one side took out and the other kept, since it had changed it, keeps who may read it.
                if let (Some(live), Some(new)) = (live_types.get(name), new_types.get(name))
                    && ty != live
                    && ty != new
                {
                    keep_security(ty, Some(live), new);
                }
            }
        }
        written(Yaml::Mapping(document), (&now, live.ontology), (&new, draft.ontology))?
    };

    let (was, now, new) = (read(started.bindings, "bindings it started from")?, read(live.bindings, "live bindings")?, read(draft.bindings, "draft's bindings")?);
    shared_agrees &= agree(was.get("sources"), now.get("sources"), new.get("sources"));
    let bindings = if was == now {
        draft.bindings.to_string()
    } else {
        let sources = merged_maps(Some(&map(&was, "sources")), &map(&now, "sources"), &map(&new, "sources"), 1);
        let (base_list, live_list, new_list) = (named(&was), named(&now), named(&new));
        let find = |list: &[(String, Yaml)], name: &str| list.iter().find(|(n, _)| n == name).map(|(_, b)| b.clone());
        let mut filled = Vec::new();
        for (name, binding) in &live_list {
            filled.extend(merged(find(&base_list, name).as_ref(), Some(binding), find(&new_list, name).as_ref(), 2));
        }
        for (name, binding) in &new_list {
            if find(&live_list, name).is_none() && find(&base_list, name).is_none() {
                filled.push(binding.clone());
            }
        }
        let mut top = new.as_mapping().cloned().ok_or("The draft's bindings aren't a map.")?;
        if let Some(language) = now.get("language") {
            top.insert(Yaml::from("language"), language.clone());
        }
        top.insert(Yaml::from("sources"), Yaml::Mapping(sources));
        top.insert(Yaml::from("bindings"), Yaml::Sequence(filled));
        written(Yaml::Mapping(top), (&now, live.bindings), (&new, draft.bindings))?
    };

    let (was, now, drafted) = (parts_of(started.ontology, started.bindings).unwrap_or_default(), parts_of(live.ontology, live.bindings)?, parts_of(draft.ontology, draft.bindings)?);
    let mut both: Vec<String> = parts_of(&ontology, &bindings)?
        .into_iter()
        .filter(|(part, hash)| {
            let (live, draft) = (hash_in(&now, part), hash_in(&drafted, part));
            // As one of the two has it, somebody has seen it, unless the two disagreed about it.
            Some(hash) != live && Some(hash) != draft || (live.is_some() && draft.is_some() && live != draft && hash_in(&was, part) != live && hash_in(&was, part) != draft)
        })
        .map(|(part, _)| part)
        .collect();
    let shared_joined = shared_agrees && both.iter().any(|part| part == SHARED);
    if shared_joined {
        both.retain(|part| part != SHARED);
    }
    Ok(Carried { ontology, bindings, both, shared_joined })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ONTOLOGY: &str = r#"
language: "0.1"
levels: [public, internal, confidential]
object_types:
  Customer:
    meaning: "A firm that buys from us."
    title: name
    properties:
      name: { type: string, required: true, meaning: "Its name." }
      salary_grade: { type: string, meaning: "Its grade." }
    security:
      read: { level: internal }
      properties:
        salary_grade: { level: confidential }
"#;
    const BINDINGS: &str = r#"
language: "0.1"
sources:
  erp: { connector: postgres, timezone: UTC }
bindings:
  - object_type: Customer
    from: erp.public.kd_st
    source_key: kdnr
    columns: { name: nm1, salary_grade: grd }
"#;

    fn texts<'t>(ontology: &'t str, bindings: &'t str) -> Texts<'t> {
        Texts { ontology, bindings }
    }

    /// The model with a type of its own, read from a source of its own.
    fn with_type(ontology: &str, bindings: &str, ty: &str, source: &str) -> (String, String) {
        let ontology = format!("{ontology}  {ty}:\n    meaning: \"One {ty}.\"\n    title: name\n    properties:\n      name: {{ type: string, required: true, meaning: \"Its name.\" }}\n    security:\n      read: {{ level: internal }}\n");
        let bindings = bindings.replace("bindings:\n", &format!("  {source}: {{ connector: postgres, timezone: UTC }}\nbindings:\n")) + &format!("  - object_type: {ty}\n    from: {source}.public.things\n    source_key: id\n    columns: {{ name: name }}\n");
        (ontology, bindings)
    }

    fn types(text: &str) -> Vec<String> {
        map(&serde_norway::from_str(text).unwrap(), "object_types").keys().filter_map(|k| k.as_str().map(str::to_string)).collect()
    }

    #[test]
    fn two_drafts_that_each_added_a_source_are_both_kept_as_they_were_reviewed() {
        let (live_ontology, live_bindings) = with_type(ONTOLOGY, BINDINGS, "Deal", "crm");
        let (draft_ontology, draft_bindings) = with_type(ONTOLOGY, BINDINGS, "Ticket", "desk");
        let carried = carry(Some(texts(ONTOLOGY, BINDINGS)), texts(&live_ontology, &live_bindings), texts(&draft_ontology, &draft_bindings)).unwrap();
        assert_eq!(types(&carried.ontology), ["Customer", "Deal", "Ticket"]);
        // Each type is exactly what somebody saw, so its approval holds. Only what they share is new to everybody.
        let (now, live, draft) = (parts_of(&carried.ontology, &carried.bindings).unwrap(), parts_of(&live_ontology, &live_bindings).unwrap(), parts_of(&draft_ontology, &draft_bindings).unwrap());
        assert_eq!(hash_in(&now, "Deal"), hash_in(&live, "Deal"));
        assert_eq!(hash_in(&now, "Ticket"), hash_in(&draft, "Ticket"));
        assert_eq!(hash_in(&now, "Customer"), hash_in(&live, "Customer"));
        assert!(carried.both.is_empty() && carried.shared_joined, "{:?}", carried.both);
        // A source both gave the same name isn't one thing with two halves: somebody has to look.
        let (other_ontology, other_bindings) = with_type(ONTOLOGY, BINDINGS, "Ticket", "crm");
        let other = carry(Some(texts(ONTOLOGY, BINDINGS)), texts(&live_ontology, &live_bindings), texts(&other_ontology, &other_bindings.replace("crm: { connector: postgres", "crm: { connector: mysql"))).unwrap();
        assert_eq!(other.both, ["shared"]);
    }

    #[test]
    fn what_both_changed_stays_as_its_live_and_is_named() {
        let live = ONTOLOGY.replace("A firm that buys from us.", "Whoever pays us.").replace("read: { level: internal }", "read: { level: confidential }");
        let draft = ONTOLOGY.replace("A firm that buys from us.", "A client.").replace("      salary_grade: { type", "      city: { type: string, meaning: \"Where it is.\" }\n      salary_grade: { type");
        let carried = carry(Some(texts(ONTOLOGY, BINDINGS)), texts(&live, BINDINGS), texts(&draft, BINDINGS)).unwrap();
        assert!(carried.ontology.contains("Whoever pays us.") && !carried.ontology.contains("A client."), "{}", carried.ontology);
        assert!(carried.ontology.contains("city"), "what only the draft added comes too");
        // The live model closed the type, and an older draft can't open it again.
        let read: Yaml = serde_norway::from_str(&carried.ontology).unwrap();
        assert_eq!(read["object_types"]["Customer"]["security"]["read"]["level"], Yaml::from("confidential"));
        assert_eq!(carried.both, ["Customer"]);
    }

    #[test]
    fn a_property_the_draft_took_out_and_the_live_model_changed_keeps_who_may_read_it() {
        let live = ONTOLOGY.replace("Its grade.", "Its pay grade.");
        let draft = ONTOLOGY.replace("      salary_grade: { type: string, meaning: \"Its grade.\" }\n", "").replace("      properties:\n        salary_grade: { level: confidential }\n", "");
        let carried = carry(Some(texts(ONTOLOGY, BINDINGS)), texts(&live, BINDINGS), texts(&draft, &BINDINGS.replace(", salary_grade: grd", ""))).unwrap();
        let read: Yaml = serde_norway::from_str(&carried.ontology).unwrap();
        let customer = &read["object_types"]["Customer"];
        assert!(customer["properties"].get("salary_grade").is_some(), "{}", carried.ontology);
        assert_eq!(customer["security"]["properties"]["salary_grade"]["level"], Yaml::from("confidential"), "{}", carried.ontology);
    }

    #[test]
    fn a_draft_from_before_anything_was_live_joins_what_is() {
        let (live_ontology, _) = with_type(ONTOLOGY, BINDINGS, "Task", "none");
        let live_ontology = live_ontology.replace(&ONTOLOGY[ONTOLOGY.find("  Customer:").unwrap()..], "");
        let carried = carry(None, texts(&live_ontology, "language: \"0.1\"\nsources: {}\nbindings: []\n"), texts(ONTOLOGY, BINDINGS)).unwrap();
        assert_eq!(types(&carried.ontology), ["Task", "Customer"]);
        assert!(carried.both.is_empty(), "{:?}", carried.both);
        assert!(carried.bindings.contains("kd_st"));
    }

    #[test]
    fn a_draft_whose_live_model_never_moved_is_left_as_written() {
        let draft = ONTOLOGY.replace("A firm that buys from us.", "A client. # said so");
        let carried = carry(Some(texts(ONTOLOGY, BINDINGS)), texts(ONTOLOGY, BINDINGS), texts(&draft, BINDINGS)).unwrap();
        assert_eq!((carried.ontology.as_str(), carried.bindings.as_str()), (draft.as_str(), BINDINGS));
        assert!(carried.both.is_empty());
    }
}
