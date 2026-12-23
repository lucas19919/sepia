//! Evidence clearance per path: a rule's signal carries the path that explains it, and its clearance is
//! that path's, not the highest of everything its rule could read. So a vessel hit is visible to people who may see
//! vessels, while a hit through a person's stake is only for those who may read people.
//!
//! The path is found from the model alone, never from what a business is:
//! - **What the rule follows:** every link its condition reads, through the functions it reads, as the compiler sees it.
//! - **Where a path ends:** at a record of a type the rule reaches but follows no link from, such as a list entry.
//! - **The search:** outwards from the signal's record, along only those links, nearest first, up to `MOST_STEPS`
//!   links and `MOST_VISITED` records. The paths it finds are tried in order of the clearance they need, then length.
//! - **The proof:** a path explains the signal only if the rule still holds with nothing but the path's records
//!   ([`sepia_query::Mode::Only`]). A path that reaches a listed party but wouldn't make the rule true, such as a stake
//!   that was sold, never explains it.
//! - **Its clearance:** what the path's records need, each at its own level and its type's compartments, with what the
//!   rule reads of their properties and the links the path follows. Never more than the rule's own.
//!
//! Only a rule that reads something its record's readers may not is explained, since otherwise the path's clearance
//! can't be lower than the rule's. One whose signal has no path that explains it keeps the rule's clearance, and says so.

use postgres::GenericClient;
use sepia_ontology::Compiled;
use sepia_ontology::check::{Checker, Mem, Need};
use sepia_ontology::infer::{Read, Scope};
use sepia_query::{Mode, Translator, V, bool_sql, only_records};
use sepia_schema::table;
use serde_json::{Value, json};
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// The most links a path follows.
const MOST_STEPS: usize = 16;
/// The most records a search visits for one signal.
const MOST_VISITED: usize = 3000;
/// The most paths tried for one signal.
const MOST_TRIED: usize = 12;

/// One link a rule follows, from `owner`, as `name`, and how it's kept in `sepia.links`.
#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    pub owner: String,
    pub name: String,
    pub to: String,
    /// The type that declares the link, and its name there.
    pub from_type: String,
    pub link: String,
    pub forward: bool,
}

/// What a rule reads: the links it follows, and every member it reads, by type.
#[derive(Debug, Default)]
pub struct Reads {
    pub steps: Vec<Step>,
    pub members: BTreeSet<(String, String)>,
}

impl Reads {
    /// The types a path can end at: reached by a step, with no step of their own.
    pub fn ends(&self) -> BTreeSet<String> {
        let from: HashSet<&str> = self.steps.iter().map(|s| s.owner.as_str()).collect();
        self.steps.iter().filter(|s| !from.contains(s.to.as_str())).map(|s| s.to.clone()).collect()
    }
}

/// Everything a condition on `ty` reads, through the functions it reads.
pub fn rule_reads(compiled: &Compiled, checker: &Checker<'_>, ty: &str, when: &str) -> Reads {
    let ont = &compiled.ontology;
    let mut out = Reads::default();
    let mut due: Vec<(String, String)> = vec![(ty.to_string(), when.to_string())];
    let mut done: HashSet<(String, String)> = HashSet::new();
    while let Some((scope, text)) = due.pop() {
        if !done.insert((scope.clone(), text.clone())) {
            continue;
        }
        let Some((_, reads, _, _)) = checker.expression(&text, Scope { ty: Some(&scope), ..Default::default() }, "evidence") else { continue };
        for read in reads {
            let Read::Member { ty: owner, name } = read else { continue };
            out.members.insert((owner.clone(), name.clone()));
            match checker.member(&owner, &name) {
                Mem::One(to) | Mem::Many(to) => {
                    let step = if ont.object_types.get(&owner).is_some_and(|t| t.links.contains_key(&name)) {
                        Step { owner: owner.clone(), name: name.clone(), to: to.clone(), from_type: owner.clone(), link: name.clone(), forward: true }
                    } else {
                        let Some((declared_on, declared)) = ont.object_types.iter().find_map(|(d, t)| t.links.iter().find(|(_, l)| l.to == owner && l.inverse == name).map(|(n, _)| (d.clone(), n.clone()))) else {
                            continue;
                        };
                        Step { owner: owner.clone(), name: name.clone(), to: to.clone(), from_type: declared_on, link: declared, forward: false }
                    };
                    if !out.steps.contains(&step) {
                        out.steps.push(step);
                    }
                }
                Mem::Function(_, false) => {
                    if let Some(f) = ont.object_types.get(&owner).and_then(|t| t.functions.get(&name)) {
                        due.push((owner.clone(), f.expression.clone()));
                    }
                }
                _ => {}
            }
        }
    }
    out
}

/// Whether a rule's signals are worth explaining: it reads something its record's readers may not.
pub fn worth_explaining(checker: &Checker<'_>, ty: &str, rule: &str, reads: &Reads) -> bool {
    !reads.steps.is_empty() && !reads.ends().is_empty() && !checker.read_need(ty).covers(&checker.member_need(ty, rule))
}

type Node = (String, String);

/// The path that explains a signal on `ty`/`id`, with its clearance, as the evidence the signal keeps, or nothing if no
/// path within reach explains it.
pub fn explain<C: GenericClient>(client: &mut C, compiled: &Compiled, checker: &Checker<'_>, ty: &str, rule: &str, when: &str, reads: &Reads, id: &str) -> Result<Option<(Need, Value)>, String> {
    let ends = reads.ends();
    let root: Node = (ty.to_string(), id.to_string());
    let mut nodes: Vec<Node> = vec![root.clone()];
    let mut levels: HashMap<Node, i32> = HashMap::new();
    let mut parent: HashMap<usize, (usize, String)> = HashMap::new();
    let mut seen: HashMap<Node, usize> = HashMap::new();
    let level_of = |client: &mut C, ty: &str, ids: &[String]| -> Result<HashMap<String, i32>, String> {
        let rows = client.query(&format!("SELECT _id, _level FROM {} WHERE _id = ANY($1) AND NOT _source_missing", table(ty)), &[&ids]).map_err(|e| e.to_string())?;
        Ok(rows.iter().map(|r| (r.get(0), r.get(1))).collect())
    };
    let first = level_of(client, ty, &[id.to_string()])?;
    let Some(&root_level) = first.get(id) else { return Ok(None) };
    levels.insert(root.clone(), root_level);
    seen.insert(root.clone(), 0);
    let mut frontier = vec![0usize];
    let mut found: Vec<usize> = Vec::new();
    for _ in 0..MOST_STEPS {
        if frontier.is_empty() || nodes.len() >= MOST_VISITED || found.len() >= MOST_TRIED * 2 {
            break;
        }
        let mut next = Vec::new();
        let mut by_type: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for &i in &frontier {
            by_type.entry(nodes[i].0.clone()).or_default().push(i);
        }
        for (owner, members) in &by_type {
            let ids: Vec<String> = members.iter().map(|&i| nodes[i].1.clone()).collect();
            let index: HashMap<String, usize> = members.iter().map(|&i| (nodes[i].1.clone(), i)).collect();
            for step in reads.steps.iter().filter(|s| &s.owner == owner) {
                let rows = if step.forward {
                    client.query("SELECT from_id, to_id FROM sepia.links WHERE from_type = $1 AND link = $2 AND from_id = ANY($3) ORDER BY 1, 2", &[&step.from_type, &step.link, &ids])
                } else {
                    client.query("SELECT to_id, from_id FROM sepia.links WHERE from_type = $1 AND link = $2 AND to_type = $3 AND to_id = ANY($4) ORDER BY 1, 2", &[&step.from_type, &step.link, owner, &ids])
                }
                .map_err(|e| e.to_string())?;
                let mut fresh: Vec<(usize, String)> = Vec::new();
                for r in rows {
                    let (near, far): (String, String) = (r.get(0), r.get(1));
                    let node: Node = (step.to.clone(), far.clone());
                    if seen.contains_key(&node) || fresh.iter().any(|(_, f)| *f == far) {
                        continue;
                    }
                    if let Some(&from) = index.get(&near) {
                        fresh.push((from, far));
                    }
                }
                if fresh.is_empty() {
                    continue;
                }
                let far_ids: Vec<String> = fresh.iter().map(|(_, f)| f.clone()).collect();
                let present = level_of(client, &step.to, &far_ids)?;
                for (from, far) in fresh {
                    let Some(&level) = present.get(&far) else { continue };
                    let node: Node = (step.to.clone(), far);
                    if seen.contains_key(&node) {
                        continue;
                    }
                    let at = nodes.len();
                    nodes.push(node.clone());
                    seen.insert(node.clone(), at);
                    levels.insert(node.clone(), level);
                    parent.insert(at, (from, step.name.clone()));
                    if ends.contains(&step.to) {
                        found.push(at);
                    } else {
                        next.push(at);
                    }
                }
            }
        }
        frontier = next;
    }
    // Each path, from the signal's record to where it ends.
    let mut paths: Vec<(i32, Vec<(usize, Option<String>)>)> = found
        .iter()
        .map(|&end| {
            let mut chain = vec![(end, None)];
            let mut at = end;
            while let Some((from, via)) = parent.get(&at) {
                chain.last_mut().expect("never empty").1 = Some(via.clone());
                chain.push((*from, None));
                at = *from;
            }
            chain.reverse();
            let level = chain.iter().map(|(i, _)| levels[&nodes[*i]]).max().unwrap_or(0);
            (level, chain)
        })
        .collect();
    paths.sort_by(|a, b| (a.0, a.1.len()).cmp(&(b.0, b.1.len())));
    let rule_need = checker.member_need(ty, rule);
    let next = Cell::new(0);
    for (_, chain) in paths.iter().take(MOST_TRIED) {
        let records = only_records(chain.iter().map(|(i, _)| (nodes[*i].0.as_str(), nodes[*i].1.as_str())));
        let root_v = V::Rec { ty: ty.to_string(), id: "r._id".to_string(), alias: Some("r".to_string()) };
        let condition = Translator::new(&compiled.ontology, Mode::Only(&records), Some(root_v), &next).translate(when).and_then(|v| bool_sql(&v))?;
        let holds: bool = client
            .query_one(&format!("SELECT COALESCE(({condition}), FALSE) FROM {} r WHERE r._id = $1", table(ty)), &[&id])
            .map_err(|e| e.to_string())?
            .get(0);
        if !holds {
            continue;
        }
        // What the path needs: its records, what the rule reads of them, and the links it follows.
        let types: BTreeSet<&str> = chain.iter().map(|(i, _)| nodes[*i].0.as_str()).collect();
        let mut need = checker.read_need(ty);
        if let Some(req) = compiled.ontology.object_types.get(ty).and_then(|t| t.security.rules.get(rule)) {
            need.join(&checker.need_of(req));
        }
        for (i, _) in chain {
            need.join(&checker.read_need(&nodes[*i].0));
            need.level = need.level.max(levels[&nodes[*i]] as usize);
        }
        for (owner, name) in &reads.members {
            if types.contains(owner.as_str()) && matches!(checker.member(owner, name), Mem::Property(_)) {
                need.join(&checker.member_need(owner, name));
            }
        }
        for w in chain.windows(2) {
            let (owner, via) = (&nodes[w[0].0].0, w[0].1.as_deref().unwrap_or_default());
            need.join(&checker.member_need(owner, via));
        }
        // Never above what the rule itself needs.
        let need = if rule_need.covers(&need) { need } else { rule_need.clone() };
        let mut ids: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for (i, _) in chain {
            ids.entry(nodes[*i].0.as_str()).or_default().push(nodes[*i].1.as_str());
        }
        let path: Vec<Value> = chain
            .iter()
            .map(|(i, via)| {
                let mut step = json!({ "object": format!("{}/{}", nodes[*i].0, nodes[*i].1) });
                if let Some(via) = via {
                    step["then"] = json!(via);
                }
                step
            })
            .collect();
        return Ok(Some((need, json!({ "path": path, "ids": ids }))));
    }
    Ok(None)
}
