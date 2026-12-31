//! Semantic AST diff between two compiled ontology versions (`live` vs `draft`).
//!
//! Compares object types, properties, links, functions, rules, actions, document kinds, and compartments using the
//! compiler's effective security needs (`Checker::from_compiled`), explicitly flagging security relaxations (lowered
//! clearance level, dropped compartments, or reduced approval `eyes`) and breaking schema changes.

use crate::Compiled;
use crate::check::{Checker, Need};
use crate::model::{Action, Function, Link, ObjectType, Property, Rule};
use serde::Serialize;
use std::collections::BTreeSet;

/// Effective clearance requirement as human-readable level name and sorted compartments.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NeedSpec {
    pub level: String,
    pub compartments: Vec<String>,
}

impl NeedSpec {
    fn from_need(levels: &[String], need: &Need) -> Self {
        let level = levels.get(need.level).cloned().unwrap_or_else(|| need.level.to_string());
        Self { level, compartments: need.compartments.iter().cloned().collect() }
    }
}

/// Direction of a security requirement change between two versions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SecurityDirection {
    Same,
    Tightened,
    Relaxed,
    Added,
    Removed,
}

/// Before/after security requirement with explicit relaxation/tightening classification.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SecurityDiff {
    pub before: Option<NeedSpec>,
    pub after: Option<NeedSpec>,
    pub direction: SecurityDirection,
}

impl SecurityDiff {
    fn compare(levels_before: &[String], before: Option<&Need>, levels_after: &[String], after: Option<&Need>) -> Self {
        match (before, after) {
            (None, None) => Self { before: None, after: None, direction: SecurityDirection::Same },
            (None, Some(a)) => Self { before: None, after: Some(NeedSpec::from_need(levels_after, a)), direction: SecurityDirection::Added },
            (Some(b), None) => Self { before: Some(NeedSpec::from_need(levels_before, b)), after: None, direction: SecurityDirection::Removed },
            (Some(b), Some(a)) => {
                let b_spec = NeedSpec::from_need(levels_before, b);
                let a_spec = NeedSpec::from_need(levels_after, a);
                // Map both level names onto the after-version scale when possible, falling back to numeric index.
                let b_rank = levels_after.iter().position(|l| l == &b_spec.level).unwrap_or(b.level);
                let a_rank = a.level;
                let dropped_compartment = b.compartments.iter().any(|c| !a.compartments.contains(c));
                let added_compartment = a.compartments.iter().any(|c| !b.compartments.contains(c));
                let direction = if a_rank < b_rank || dropped_compartment {
                    // Conservative: any drop in level OR any dropped compartment is a relaxation that demands review.
                    SecurityDirection::Relaxed
                } else if a_rank > b_rank || added_compartment {
                    SecurityDirection::Tightened
                } else {
                    SecurityDirection::Same
                };
                Self { before: Some(b_spec), after: Some(a_spec), direction }
            }
        }
    }

    pub fn is_relaxed(&self) -> bool {
        self.direction == SecurityDirection::Relaxed
    }

    pub fn is_tightened(&self) -> bool {
        self.direction == SecurityDirection::Tightened
    }

    pub fn changed(&self) -> bool {
        self.direction != SecurityDirection::Same
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeKind {
    Added,
    Removed,
    Changed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Pair<T> {
    pub before: T,
    pub after: T,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CompartmentDelta {
    pub name: String,
    pub change: ChangeKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DocumentDiff {
    pub name: String,
    pub change: ChangeKind,
    pub security: SecurityDiff,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PropertySpec {
    pub ty: String,
    pub required: bool,
    pub personal: bool,
    pub unit: Option<String>,
    pub values: Vec<String>,
}

impl PropertySpec {
    fn of(p: &Property) -> Self {
        Self { ty: p.ty.clone(), required: p.required, personal: p.personal, unit: p.unit.clone(), values: p.values.clone() }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PropertyDiff {
    pub name: String,
    pub change: ChangeKind,
    pub before: Option<PropertySpec>,
    pub after: Option<PropertySpec>,
    pub security: SecurityDiff,
    pub breaking: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LinkSpec {
    pub to: String,
    pub cardinality: String,
    pub required: bool,
}

impl LinkSpec {
    fn of(l: &Link) -> Self {
        Self { to: l.to.clone(), cardinality: l.cardinality.clone(), required: l.required }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LinkDiff {
    pub name: String,
    pub change: ChangeKind,
    pub before: Option<LinkSpec>,
    pub after: Option<LinkSpec>,
    pub security: SecurityDiff,
    pub breaking: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FunctionSpec {
    pub returns: String,
    pub over: String,
    pub expression: String,
    pub unit: Option<String>,
}

impl FunctionSpec {
    fn of(f: &Function) -> Self {
        Self { returns: f.returns.clone(), over: f.over.clone(), expression: f.expression.clone(), unit: f.unit.clone() }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FunctionDiff {
    pub name: String,
    pub change: ChangeKind,
    pub before: Option<FunctionSpec>,
    pub after: Option<FunctionSpec>,
    pub security: SecurityDiff,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RuleSpec {
    pub kind: String,
    pub severity: Option<String>,
    pub condition: Option<String>,
}

impl RuleSpec {
    fn of(r: &Rule) -> Self {
        let condition = r.must.clone().or_else(|| r.when.clone()).or_else(|| r.measure.clone());
        Self { kind: r.kind.clone(), severity: r.severity.clone(), condition }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RuleDiff {
    pub name: String,
    pub change: ChangeKind,
    pub before: Option<RuleSpec>,
    pub after: Option<RuleSpec>,
    pub security: SecurityDiff,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ActionSpec {
    pub target: String,
    pub params: Vec<String>,
    pub eyes: i64,
}

impl ActionSpec {
    fn of(a: &Action, eyes: i64) -> Self {
        Self { target: a.target.clone(), params: a.params.keys().cloned().collect(), eyes }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ActionDiff {
    pub name: String,
    pub change: ChangeKind,
    pub before: Option<ActionSpec>,
    pub after: Option<ActionSpec>,
    pub run_security: SecurityDiff,
    pub eyes_relaxed: bool,
    pub eyes_tightened: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TypeDiff {
    pub name: String,
    pub change: ChangeKind,
    pub meaning: Option<Pair<String>>,
    pub read_security: SecurityDiff,
    pub properties: Vec<PropertyDiff>,
    pub links: Vec<LinkDiff>,
    pub functions: Vec<FunctionDiff>,
    pub rules: Vec<RuleDiff>,
    pub actions: Vec<ActionDiff>,
    pub has_security_relaxation: bool,
    pub has_breaking_change: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct DiffSummary {
    pub types_added: usize,
    pub types_removed: usize,
    pub types_changed: usize,
    pub security_relaxations: usize,
    pub security_tightenings: usize,
    pub breaking_changes: usize,
}

/// Complete semantic diff between two compiled ontology versions.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct OntologyDiff {
    pub summary: DiffSummary,
    pub levels: Vec<String>,
    pub compartments: Vec<CompartmentDelta>,
    pub documents: Vec<DocumentDiff>,
    pub types: Vec<TypeDiff>,
}

impl OntologyDiff {
    /// Filters this diff to only parts the reader is cleared for and recomputes `summary` over the visible subset,
    /// ensuring hidden types, actions, or document kinds never leak even via summary counts.
    pub fn filter_visible(
        self,
        can_type: impl Fn(&str) -> bool,
        can_action: impl Fn(&str, &str) -> bool,
        can_shared: bool,
    ) -> Self {
        let compartments = if can_shared { self.compartments } else { Vec::new() };
        let documents = if can_shared { self.documents } else { Vec::new() };
        let mut types = Vec::new();
        for mut ty in self.types {
            if !can_type(&ty.name) {
                continue;
            }
            ty.actions.retain(|a| can_action(&ty.name, &a.name));
            ty.recompute_flags();
            types.push(ty);
        }
        let mut out = Self { summary: DiffSummary::default(), levels: self.levels, compartments, documents, types };
        out.recompute_summary();
        out
    }

    pub fn is_empty(&self) -> bool {
        self.types.is_empty() && self.documents.is_empty() && self.compartments.is_empty()
    }

    fn recompute_summary(&mut self) {
        let mut s = DiffSummary::default();
        for doc in &self.documents {
            if doc.security.is_relaxed() {
                s.security_relaxations += 1;
            } else if doc.security.is_tightened() {
                s.security_tightenings += 1;
            }
        }
        for ty in &self.types {
            match ty.change {
                ChangeKind::Added => s.types_added += 1,
                ChangeKind::Removed => {
                    s.types_removed += 1;
                    s.breaking_changes += 1;
                }
                ChangeKind::Changed => s.types_changed += 1,
            }
            if ty.read_security.is_relaxed() {
                s.security_relaxations += 1;
            } else if ty.read_security.is_tightened() {
                s.security_tightenings += 1;
            }
            for p in &ty.properties {
                if p.security.is_relaxed() {
                    s.security_relaxations += 1;
                } else if p.security.is_tightened() {
                    s.security_tightenings += 1;
                }
                if p.breaking {
                    s.breaking_changes += 1;
                }
            }
            for l in &ty.links {
                if l.security.is_relaxed() {
                    s.security_relaxations += 1;
                } else if l.security.is_tightened() {
                    s.security_tightenings += 1;
                }
                if l.breaking {
                    s.breaking_changes += 1;
                }
            }
            for f in &ty.functions {
                if f.security.is_relaxed() {
                    s.security_relaxations += 1;
                } else if f.security.is_tightened() {
                    s.security_tightenings += 1;
                }
            }
            for r in &ty.rules {
                if r.security.is_relaxed() {
                    s.security_relaxations += 1;
                } else if r.security.is_tightened() {
                    s.security_tightenings += 1;
                }
            }
            for a in &ty.actions {
                if a.run_security.is_relaxed() || a.eyes_relaxed {
                    s.security_relaxations += 1;
                } else if a.run_security.is_tightened() || a.eyes_tightened {
                    s.security_tightenings += 1;
                }
            }
        }
        self.summary = s;
    }
}

impl TypeDiff {
    fn recompute_flags(&mut self) {
        self.has_security_relaxation = self.read_security.is_relaxed()
            || self.properties.iter().any(|p| p.security.is_relaxed())
            || self.links.iter().any(|l| l.security.is_relaxed())
            || self.functions.iter().any(|f| f.security.is_relaxed())
            || self.rules.iter().any(|r| r.security.is_relaxed())
            || self.actions.iter().any(|a| a.run_security.is_relaxed() || a.eyes_relaxed);
        self.has_breaking_change = self.change == ChangeKind::Removed
            || self.properties.iter().any(|p| p.breaking)
            || self.links.iter().any(|l| l.breaking);
    }
}

fn action_eyes(ty: &ObjectType, action: &str) -> i64 {
    ty.security.actions.get(action).map(|s| s.eyes.most()).unwrap_or(2)
}

fn action_need(checker: &Checker<'_>, ty: &ObjectType, action: &str) -> Need {
    ty.security
        .actions
        .get(action)
        .map(|s| checker.need_of(&s.run))
        .unwrap_or_else(|| checker.read_need(&ty.title))
}

fn diff_type(
    name: &str,
    live: Option<(&Compiled, &Checker<'_>, &ObjectType)>,
    draft: Option<(&Compiled, &Checker<'_>, &ObjectType)>,
) -> Option<TypeDiff> {
    let lb: &[String] = live.map(|(c, _, _)| c.ontology.levels.as_slice()).unwrap_or(&[]);
    let la: &[String] = draft.map(|(c, _, _)| c.ontology.levels.as_slice()).unwrap_or(&[]);

    let change = match (live, draft) {
        (None, Some(_)) => ChangeKind::Added,
        (Some(_), None) => ChangeKind::Removed,
        (Some(_), Some(_)) => ChangeKind::Changed,
        (None, None) => return None,
    };

    let b_read = live.map(|(_, k, _)| k.read_need(name));
    let a_read = draft.map(|(_, k, _)| k.read_need(name));
    let read_security = SecurityDiff::compare(lb, b_read.as_ref(), la, a_read.as_ref());

    let meaning = match (live, draft) {
        (Some((_, _, lt)), Some((_, _, dt))) if lt.meaning != dt.meaning => Some(Pair { before: lt.meaning.clone(), after: dt.meaning.clone() }),
        _ => None,
    };

    // Properties
    let mut prop_names = BTreeSet::new();
    if let Some((_, _, lt)) = live {
        prop_names.extend(lt.properties.keys().cloned());
    }
    if let Some((_, _, dt)) = draft {
        prop_names.extend(dt.properties.keys().cloned());
    }
    let mut properties = Vec::new();
    for p in prop_names {
        let lp = live.and_then(|(_, k, t)| t.properties.get(&p).map(|prop| (PropertySpec::of(prop), k.member_need(name, &p))));
        let dp = draft.and_then(|(_, k, t)| t.properties.get(&p).map(|prop| (PropertySpec::of(prop), k.member_need(name, &p))));
        match (lp, dp) {
            (None, Some((after, a_need))) => properties.push(PropertyDiff {
                name: p,
                change: ChangeKind::Added,
                before: None,
                after: Some(after),
                security: SecurityDiff::compare(lb, None, la, Some(&a_need)),
                breaking: false,
            }),
            (Some((before, b_need)), None) => properties.push(PropertyDiff {
                name: p,
                change: ChangeKind::Removed,
                before: Some(before),
                after: None,
                security: SecurityDiff::compare(lb, Some(&b_need), la, None),
                breaking: change == ChangeKind::Changed,
            }),
            (Some((before, b_need)), Some((after, a_need))) => {
                let security = SecurityDiff::compare(lb, Some(&b_need), la, Some(&a_need));
                if before != after || security.changed() {
                    let breaking = before.ty != after.ty || (!before.required && after.required);
                    properties.push(PropertyDiff { name: p, change: ChangeKind::Changed, before: Some(before), after: Some(after), security, breaking });
                }
            }
            (None, None) => {}
        }
    }

    // Links
    let mut link_names = BTreeSet::new();
    if let Some((_, _, lt)) = live {
        link_names.extend(lt.links.keys().cloned());
    }
    if let Some((_, _, dt)) = draft {
        link_names.extend(dt.links.keys().cloned());
    }
    let mut links = Vec::new();
    for l in link_names {
        let ll = live.and_then(|(_, k, t)| t.links.get(&l).map(|lk| (LinkSpec::of(lk), k.member_need(name, &l))));
        let dl = draft.and_then(|(_, k, t)| t.links.get(&l).map(|lk| (LinkSpec::of(lk), k.member_need(name, &l))));
        match (ll, dl) {
            (None, Some((after, a_need))) => links.push(LinkDiff {
                name: l,
                change: ChangeKind::Added,
                before: None,
                after: Some(after),
                security: SecurityDiff::compare(lb, None, la, Some(&a_need)),
                breaking: false,
            }),
            (Some((before, b_need)), None) => links.push(LinkDiff {
                name: l,
                change: ChangeKind::Removed,
                before: Some(before),
                after: None,
                security: SecurityDiff::compare(lb, Some(&b_need), la, None),
                breaking: change == ChangeKind::Changed,
            }),
            (Some((before, b_need)), Some((after, a_need))) => {
                let security = SecurityDiff::compare(lb, Some(&b_need), la, Some(&a_need));
                if before != after || security.changed() {
                    let breaking = before.to != after.to || before.cardinality != after.cardinality;
                    links.push(LinkDiff { name: l, change: ChangeKind::Changed, before: Some(before), after: Some(after), security, breaking });
                }
            }
            (None, None) => {}
        }
    }

    // Functions
    let mut fn_names = BTreeSet::new();
    if let Some((_, _, lt)) = live {
        fn_names.extend(lt.functions.keys().cloned());
    }
    if let Some((_, _, dt)) = draft {
        fn_names.extend(dt.functions.keys().cloned());
    }
    let mut functions = Vec::new();
    for f in fn_names {
        let lf = live.and_then(|(_, k, t)| t.functions.get(&f).map(|func| (FunctionSpec::of(func), k.member_need(name, &f))));
        let df = draft.and_then(|(_, k, t)| t.functions.get(&f).map(|func| (FunctionSpec::of(func), k.member_need(name, &f))));
        match (lf, df) {
            (None, Some((after, a_need))) => functions.push(FunctionDiff {
                name: f,
                change: ChangeKind::Added,
                before: None,
                after: Some(after),
                security: SecurityDiff::compare(lb, None, la, Some(&a_need)),
            }),
            (Some((before, b_need)), None) => functions.push(FunctionDiff {
                name: f,
                change: ChangeKind::Removed,
                before: Some(before),
                after: None,
                security: SecurityDiff::compare(lb, Some(&b_need), la, None),
            }),
            (Some((before, b_need)), Some((after, a_need))) => {
                let security = SecurityDiff::compare(lb, Some(&b_need), la, Some(&a_need));
                if before != after || security.changed() {
                    functions.push(FunctionDiff { name: f, change: ChangeKind::Changed, before: Some(before), after: Some(after), security });
                }
            }
            (None, None) => {}
        }
    }

    // Rules
    let mut rule_names = BTreeSet::new();
    if let Some((_, _, lt)) = live {
        rule_names.extend(lt.rules.keys().cloned());
    }
    if let Some((_, _, dt)) = draft {
        rule_names.extend(dt.rules.keys().cloned());
    }
    let mut rules = Vec::new();
    for r in rule_names {
        let lr = live.and_then(|(_, k, t)| t.rules.get(&r).map(|rule| (RuleSpec::of(rule), k.member_need(name, &r))));
        let dr = draft.and_then(|(_, k, t)| t.rules.get(&r).map(|rule| (RuleSpec::of(rule), k.member_need(name, &r))));
        match (lr, dr) {
            (None, Some((after, a_need))) => rules.push(RuleDiff {
                name: r,
                change: ChangeKind::Added,
                before: None,
                after: Some(after),
                security: SecurityDiff::compare(lb, None, la, Some(&a_need)),
            }),
            (Some((before, b_need)), None) => rules.push(RuleDiff {
                name: r,
                change: ChangeKind::Removed,
                before: Some(before),
                after: None,
                security: SecurityDiff::compare(lb, Some(&b_need), la, None),
            }),
            (Some((before, b_need)), Some((after, a_need))) => {
                let security = SecurityDiff::compare(lb, Some(&b_need), la, Some(&a_need));
                if before != after || security.changed() {
                    rules.push(RuleDiff { name: r, change: ChangeKind::Changed, before: Some(before), after: Some(after), security });
                }
            }
            (None, None) => {}
        }
    }

    // Actions
    let mut action_names = BTreeSet::new();
    if let Some((_, _, lt)) = live {
        action_names.extend(lt.actions.keys().cloned());
    }
    if let Some((_, _, dt)) = draft {
        action_names.extend(dt.actions.keys().cloned());
    }
    let mut actions = Vec::new();
    for a in action_names {
        let la_spec = live.and_then(|(_, k, t)| t.actions.get(&a).map(|act| (ActionSpec::of(act, action_eyes(t, &a)), action_need(k, t, &a))));
        let da_spec = draft.and_then(|(_, k, t)| t.actions.get(&a).map(|act| (ActionSpec::of(act, action_eyes(t, &a)), action_need(k, t, &a))));
        match (la_spec, da_spec) {
            (None, Some((after, a_need))) => actions.push(ActionDiff {
                name: a,
                change: ChangeKind::Added,
                before: None,
                after: Some(after),
                run_security: SecurityDiff::compare(lb, None, la, Some(&a_need)),
                eyes_relaxed: false,
                eyes_tightened: false,
            }),
            (Some((before, b_need)), None) => actions.push(ActionDiff {
                name: a,
                change: ChangeKind::Removed,
                before: Some(before),
                after: None,
                run_security: SecurityDiff::compare(lb, Some(&b_need), la, None),
                eyes_relaxed: false,
                eyes_tightened: false,
            }),
            (Some((before, b_need)), Some((after, a_need))) => {
                let run_security = SecurityDiff::compare(lb, Some(&b_need), la, Some(&a_need));
                let eyes_relaxed = after.eyes < before.eyes;
                let eyes_tightened = after.eyes > before.eyes;
                if before != after || run_security.changed() {
                    actions.push(ActionDiff {
                        name: a,
                        change: ChangeKind::Changed,
                        before: Some(before),
                        after: Some(after),
                        run_security,
                        eyes_relaxed,
                        eyes_tightened,
                    });
                }
            }
            (None, None) => {}
        }
    }

    if change == ChangeKind::Changed
        && meaning.is_none()
        && !read_security.changed()
        && properties.is_empty()
        && links.is_empty()
        && functions.is_empty()
        && rules.is_empty()
        && actions.is_empty()
    {
        return None;
    }

    let mut out = TypeDiff {
        name: name.to_string(),
        change,
        meaning,
        read_security,
        properties,
        links,
        functions,
        rules,
        actions,
        has_security_relaxation: false,
        has_breaking_change: false,
    };
    out.recompute_flags();
    Some(out)
}

/// Computes a structured semantic diff between `live` (before) and `draft` (after).
pub fn diff(live: Option<&Compiled>, draft: Option<&Compiled>) -> OntologyDiff {
    let lk = live.map(Checker::from_compiled);
    let dk = draft.map(Checker::from_compiled);
    let lb: &[String] = live.map(|c| c.ontology.levels.as_slice()).unwrap_or(&[]);
    let la: &[String] = draft.map(|c| c.ontology.levels.as_slice()).unwrap_or(&[]);
    let levels = if !la.is_empty() { la.to_vec() } else { lb.to_vec() };

    let mut compartments = Vec::new();
    let lc: BTreeSet<&str> = live.map(|c| c.ontology.compartments.iter().map(String::as_str).collect()).unwrap_or_default();
    let dc: BTreeSet<&str> = draft.map(|c| c.ontology.compartments.iter().map(String::as_str).collect()).unwrap_or_default();
    for c in dc.difference(&lc) {
        compartments.push(CompartmentDelta { name: (*c).to_string(), change: ChangeKind::Added });
    }
    for c in lc.difference(&dc) {
        compartments.push(CompartmentDelta { name: (*c).to_string(), change: ChangeKind::Removed });
    }

    let mut doc_names = BTreeSet::new();
    if let Some(c) = live {
        doc_names.extend(c.ontology.documents.keys().cloned());
    }
    if let Some(c) = draft {
        doc_names.extend(c.ontology.documents.keys().cloned());
    }
    let mut documents = Vec::new();
    for name in doc_names {
        let ldoc = live.zip(lk.as_ref()).and_then(|(c, k)| c.ontology.documents.get(&name).map(|d| k.need_of(&d.read)));
        let ddoc = draft.zip(dk.as_ref()).and_then(|(c, k)| c.ontology.documents.get(&name).map(|d| k.need_of(&d.read)));
        match (ldoc, ddoc) {
            (None, Some(a)) => documents.push(DocumentDiff {
                name,
                change: ChangeKind::Added,
                security: SecurityDiff::compare(lb, None, la, Some(&a)),
            }),
            (Some(b), None) => documents.push(DocumentDiff {
                name,
                change: ChangeKind::Removed,
                security: SecurityDiff::compare(lb, Some(&b), la, None),
            }),
            (Some(b), Some(a)) => {
                let security = SecurityDiff::compare(lb, Some(&b), la, Some(&a));
                if security.changed() {
                    documents.push(DocumentDiff { name, change: ChangeKind::Changed, security });
                }
            }
            (None, None) => {}
        }
    }

    let mut type_names = BTreeSet::new();
    if let Some(c) = live {
        type_names.extend(c.ontology.object_types.keys().cloned());
    }
    if let Some(c) = draft {
        type_names.extend(c.ontology.object_types.keys().cloned());
    }
    let mut types = Vec::new();
    for name in type_names {
        let lt = live.zip(lk.as_ref()).and_then(|(c, k)| c.ontology.object_types.get(&name).map(|t| (c, k, t)));
        let dt = draft.zip(dk.as_ref()).and_then(|(c, k)| c.ontology.object_types.get(&name).map(|t| (c, k, t)));
        if let Some(td) = diff_type(&name, lt, dt) {
            types.push(td);
        }
    }

    let mut out = OntologyDiff { summary: DiffSummary::default(), levels, compartments, documents, types };
    out.recompute_summary();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Inputs, compile_full};

    fn compile_yaml(ontology: &str) -> Compiled {
        compile_full(&Inputs { ontology: ontology.to_string(), ..Default::default() })
            .unwrap_or_else(|e| panic!("ontology failed to compile: {:?}", e.errors))
    }

    const V1: &str = r#"
language: "0.1"
levels: [public, internal, confidential, restricted]
compartments: [finance, legal]
object_types:
  Customer:
    meaning: "A customer account"
    title: name
    key_properties: [id]
    properties:
      id: { type: string, required: true, meaning: "Customer id" }
      name: { type: string, required: true, meaning: "Customer name" }
    security:
      read: { level: internal }
  Invoice:
    meaning: "A customer invoice"
    title: number
    key_properties: [id]
    properties:
      id: { type: string, required: true, meaning: "Invoice id" }
      number: { type: string, required: true, meaning: "Invoice number" }
      amount: { type: decimal, required: false, meaning: "Invoice total" }
      margin: { type: decimal, meaning: "Internal margin" }
      legacy_code: { type: string, meaning: "Old ERP code" }
    links:
      customer: { to: Customer, cardinality: one, inverse: invoices, inverse_cardinality: many, meaning: "Billed customer" }
    actions:
      approve_credit:
        meaning: "Approve a credit note"
        use_when: "A customer disputes an invoice line"
        context: [amount]
        target: record
        undo: irreversible
        params:
          new_margin: { type: decimal, required: true, meaning: "Updated margin" }
        effects:
          - set: { margin: params.new_margin }
    security:
      read: { level: internal }
      properties:
        margin: { level: confidential, compartments: [finance] }
      actions:
        approve_credit: { run: { level: confidential, compartments: [finance] }, eyes: 4 }
"#;

    const V2: &str = r#"
language: "0.1"
levels: [public, internal, confidential, restricted]
compartments: [finance, legal, sales]
object_types:
  Customer:
    meaning: "A customer account"
    title: name
    key_properties: [id]
    properties:
      id: { type: string, required: true, meaning: "Customer id" }
      name: { type: string, required: true, meaning: "Customer name" }
    security:
      read: { level: internal }
  Invoice:
    meaning: "A customer invoice"
    title: number
    key_properties: [id]
    properties:
      id: { type: string, required: true, meaning: "Invoice id" }
      number: { type: string, required: true, meaning: "Invoice number" }
      amount: { type: string, required: true, meaning: "Invoice total" }
      margin: { type: decimal, meaning: "Internal margin" }
      due_date: { type: date, meaning: "Due date" }
    links:
      customer: { to: Customer, cardinality: one, inverse: invoices, inverse_cardinality: many, meaning: "Billed customer" }
    actions:
      approve_credit:
        meaning: "Approve a credit note"
        use_when: "A customer disputes an invoice line"
        context: [amount]
        target: record
        undo: irreversible
        params:
          new_margin: { type: decimal, required: true, meaning: "Updated margin" }
        effects:
          - set: { margin: params.new_margin }
    security:
      read: { level: internal }
      properties:
        margin: { level: internal }
      actions:
        approve_credit: { run: { level: confidential }, eyes: 2 }
      releases:
        - { to: margin, fields: [params.new_margin] }
  SecretDeal:
    meaning: "Restricted board deal"
    title: code
    key_properties: [id]
    properties:
      id: { type: string, required: true, meaning: "Deal id" }
      code: { type: string, required: true, meaning: "Deal code" }
    security:
      read: { level: restricted, compartments: [legal] }
"#;

    #[test]
    fn identical_models_produce_empty_diff() {
        let v1 = compile_yaml(V1);
        let d = diff(Some(&v1), Some(&v1));
        assert!(d.is_empty(), "{d:?}");
        assert_eq!(d.summary, DiffSummary::default());
    }

    #[test]
    fn detects_security_relaxations_breaking_changes_and_visibility_filtering() {
        let v1 = compile_yaml(V1);
        let v2 = compile_yaml(V2);
        let full = diff(Some(&v1), Some(&v2));

        assert_eq!(full.summary.types_added, 1);
        assert_eq!(full.summary.types_changed, 1);
        assert_eq!(full.summary.types_removed, 0);
        // Relaxations: Invoice.margin (confidential+finance -> internal) AND Invoice.approve_credit (dropped finance + eyes 4 -> 2)
        assert_eq!(full.summary.security_relaxations, 2);
        // Breaking: Invoice.amount (decimal -> string + required false -> true) AND Invoice.legacy_code removed
        assert_eq!(full.summary.breaking_changes, 2);
        assert_eq!(full.compartments, vec![CompartmentDelta { name: "sales".to_string(), change: ChangeKind::Added }]);

        let inv = full.types.iter().find(|t| t.name == "Invoice").unwrap();
        assert!(inv.has_security_relaxation);
        assert!(inv.has_breaking_change);
        let margin = inv.properties.iter().find(|p| p.name == "margin").unwrap();
        assert_eq!(margin.security.direction, SecurityDirection::Relaxed);
        let amount = inv.properties.iter().find(|p| p.name == "amount").unwrap();
        assert!(amount.breaking);
        let act = inv.actions.iter().find(|a| a.name == "approve_credit").unwrap();
        assert_eq!(act.run_security.direction, SecurityDirection::Relaxed);
        assert!(act.eyes_relaxed);

        // Filtering out SecretDeal and approve_credit must hide them from both types AND summary counts.
        let filtered = full.filter_visible(|ty| ty != "SecretDeal", |_, a| a != "approve_credit", false);
        assert_eq!(filtered.types.len(), 1);
        assert_eq!(filtered.summary.types_added, 0);
        assert_eq!(filtered.summary.security_relaxations, 1);
        assert!(filtered.compartments.is_empty());
    }
}
