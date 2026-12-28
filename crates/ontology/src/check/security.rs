//! Who may read and run what, and what a value read from others needs.

use super::*;
use crate::diag::name_fix;
use crate::infer::{Read, Scope};
use crate::model::*;
use indexmap::IndexMap;
use std::collections::BTreeSet;

impl Checker<'_> {
    pub(super) fn level_index(&self, level: &str) -> usize {
        self.ont.levels.iter().position(|l| l == level).unwrap_or(0)
    }

    pub fn need_of(&self, req: &Requirement) -> Need {
        Need { level: self.level_index(&req.level), compartments: req.compartments.clone() }
    }

    pub(super) fn security(&self, ty: &str, t: &ObjectType, path: &str) {
        let at = format!("{path}.security");
        let s = &t.security;
        if s.read.level.is_empty() && !s.read.compartments.is_empty() {
            self.error("missing_key", &format!("{at}.read.level"), "`read` needs a level.", "Add `level`.");
        }
        self.requirement_names(&s.read, &format!("{at}.read"));
        let read_level = self.level_index(&s.read.level);
        let parts: [(&str, &IndexMap<String, Requirement>); 4] =
            [("properties", &s.properties), ("links", &s.links), ("functions", &s.functions), ("rules", &s.rules)];
        for (section, map) in parts {
            for (name, req) in map {
                let pat = format!("{at}.{section}.{name}");
                self.requirement_names(req, &pat);
                let exists = match section {
                    "properties" => t.properties.contains_key(name),
                    "links" => t.links.contains_key(name),
                    "rules" => t.rules.contains_key(name),
                    _ => t.functions.contains_key(name),
                };
                if !exists {
                    self.error("unknown_member", &pat, format!("{ty} has no {section} entry `{name}`."), name_fix(name, self.member_names(ty).iter().map(String::as_str)));
                }
                if !req.level.is_empty() && self.level_index(&req.level) < read_level {
                    self.error(
                        "part_below_read",
                        &pat,
                        format!("`{name}` asks for {}, which is below this type's `read`.", req.level),
                        "A part can only add to `read`. Raise it, or lower `read`.",
                    );
                }
            }
        }
        for (name, entry) in &s.actions {
            let aat = format!("{at}.actions.{name}");
            if !t.actions.contains_key(name) {
                self.error("unknown_action", &aat, format!("{ty} has no action `{name}`."), name_fix(name, t.actions.keys().map(String::as_str)));
            }
            self.requirement_names(&entry.run, &format!("{aat}.run"));
            if !entry.run.level.is_empty() && self.level_index(&entry.run.level) < read_level {
                self.error(
                    "run_below_read",
                    &format!("{aat}.run"),
                    format!("`run` asks for {}, which is below this type's `read`.", entry.run.level),
                    "`run` can only add to `read`. Raise it, or lower `read`.",
                );
            }
            let run_level = if entry.run.level.is_empty() { s.read.level.clone() } else { entry.run.level.clone() };
            match &entry.eyes {
                Eyes::When(cases) => {
                    if cases.is_empty() {
                        self.error("empty_eyes", &format!("{aat}.eyes"), "This list of cases is empty.", "Give at least one case, and end with one that has no `when`.");
                    }
                    let action = t.actions.get(name);
                    let record = if action.is_some_and(|a| a.target == "none") { None } else { Some(ty) };
                    for (i, case) in cases.iter().enumerate() {
                        let cat = format!("{aat}.eyes[{i}]");
                        let last = i + 1 == cases.len();
                        match (&case.when, last) {
                            (Some(when), false) => {
                                let scope = Scope { ty: record, params: action.map(|a| &a.params), ..Scope::default() };
                                let reads = self.boolean(when, scope, &format!("{cat}.when"), "`when`");
                                let need = self.reads_need(ty, &reads, name);
                                if !self.run_need(ty, name).covers(&need) {
                                    self.warn(
                                        "eyes_probe",
                                        &format!("{cat}.when"),
                                        "This reads something the `run` clearance can't, so an actor could probe it by trying values and seeing how many eyes come back.",
                                        "Raise `run`, or base the case on something the actor can read.",
                                    );
                                }
                            }
                            (Some(_), true) => self.error(
                                "eyes_last_has_when",
                                &format!("{cat}.when"),
                                "The last case has a `when`, so some values would match no case.",
                                "Leave `when` off the last case, so it covers everything else.",
                            ),
                            (None, false) => self.error(
                                "eyes_case_without_when",
                                &cat,
                                "Only the last case can leave out `when`, so the cases after this one would never apply.",
                                "Add a `when`, or move this case to the end.",
                            ),
                            (None, true) => {}
                        }
                        self.plain_eyes(&case.eyes, &format!("{cat}.eyes"), &run_level);
                    }
                }
                plain => self.plain_eyes(plain, &format!("{aat}.eyes"), &run_level),
            }
        }
        for name in t.actions.keys() {
            if !s.actions.contains_key(name) {
                self.error(
                    "missing_action_security",
                    &format!("{path}.actions.{name}"),
                    format!("The action `{name}` has no entry in `security.actions`."),
                    format!(
                        "Add `{name}: {{ run: {{ level: ... }}, eyes: ... }}` under `security.actions`. Eyes is 0 (runs at once), 2 (one person approves) or 4 (two people approve), so only use 0 for an action that's safe to run with no review."
                    ),
                );
            }
        }
        for (i, raise) in s.raise.iter().enumerate() {
            let rat = format!("{at}.raise[{i}]");
            match raise {
                Raise::When { when, to } => self.raise_when(ty, t, when, to, read_level, &rat),
                Raise::From { link } => {
                    if !matches!(self.member(ty, link), Mem::One(_)) {
                        self.error(
                            "raise_from_not_one",
                            &rat,
                            format!("`from: {link}` must name a `one` link of {ty}."),
                            "A record can only follow one other record.",
                        );
                    }
                }
            }
        }
        for (i, release) in s.releases.iter().enumerate() {
            let rat = format!("{at}.releases[{i}]");
            let is_param = release.to.split_once('.').is_some_and(|(action, param)| t.actions.get(action).is_some_and(|a| a.params.contains_key(param)));
            // Another type's property, for a record an action creates or reaches through a link.
            let is_elsewhere = release.to.split_once('.').is_some_and(|(owner, prop)| self.ont.object_types.get(owner).is_some_and(|o| o.properties.contains_key(prop)));
            if !t.properties.contains_key(&release.to) && !self.profiles.contains_key(&release.to) && !is_param && !is_elsewhere {
                self.error(
                    "unknown_target",
                    &rat,
                    format!("`{}` isn't a system with a profile, a property of {ty} or written Type.property, or an action's parameter.", release.to),
                    "Name a system, a property of this type or of another written Type.property, or a parameter written action.param.",
                );
            }
        }
    }

    /// The clearance needed to read a member, including the type's `read`, any requirement on the
    /// part, and for a function, everything it reads.
    pub fn member_need(&self, ty: &str, name: &str) -> Need {
        let key = format!("{ty}.{name}");
        if let Some(n) = self.memo.borrow().get(&key) {
            return n.clone();
        }
        // A cycle is reported elsewhere. Storing the base first stops the recursion here.
        let mut need = self.read_need(ty);
        self.memo.borrow_mut().insert(key.clone(), need.clone());
        if let Some(t) = self.ont.object_types.get(ty) {
            if let Some(req) = t.security.properties.get(name) {
                need.join(&self.need_of(req));
            }
            if let Some(req) = t.security.links.get(name) {
                need.join(&self.need_of(req));
            }
            if let Some(req) = t.security.functions.get(name) {
                need.join(&self.need_of(req));
            }
            if let Some(req) = t.security.rules.get(name) {
                need.join(&self.need_of(req));
            }
            // Reading a link reveals the records at its far end, even if it's only counted.
            if let Mem::One(target) | Mem::Many(target) = self.member(ty, name) {
                need.join(&self.read_need(&target));
            }
            // A link matched `on` a property of its target tells whoever reads it which records hold the value the
            // owner names, so reading it needs what reading that property needs.
            for on in self.link_on_properties(ty, name) {
                if let Mem::One(target) | Mem::Many(target) = self.member(ty, name) {
                    need.join(&self.member_need(&target, &on));
                }
            }
            // An inverse is the same link, so it carries the requirement on the declared side.
            if let Some(inverse) = self.inverses.get(ty).and_then(|m| m.get(name))
                && let Some(owner) = self.ont.object_types.get(&inverse.source)
                && let Some((declared, _)) = owner.links.iter().find(|(_, l)| l.to == ty && l.inverse == name)
            {
                if let Some(req) = owner.security.links.get(declared) {
                    need.join(&self.need_of(req));
                }
                for on in self.link_on_properties(&inverse.source, declared) {
                    need.join(&self.member_need(ty, &on));
                }
            }
            if t.functions.contains_key(name) || t.rules.contains_key(name) {
                let reads = self.reads.borrow().get(&key).cloned().unwrap_or_default();
                for read in &reads {
                    if let Read::Member { ty: owner, name: member } = read {
                        let other = self.member_need(owner, member);
                        need.join(&other);
                    }
                }
            }
        }
        self.memo.borrow_mut().insert(key, need.clone());
        need
    }

    pub fn read_need(&self, ty: &str) -> Need {
        if ty == "Document" {
            let mut need = Need::default();
            for kind in self.ont.documents.values() {
                need.join(&self.need_of(&kind.read));
            }
            return need;
        }
        self.ont.object_types.get(ty).map(|t| self.need_of(&t.security.read)).unwrap_or_default()
    }

    pub fn run_need(&self, ty: &str, action: &str) -> Need {
        let mut need = self.read_need(ty);
        if let Some(entry) = self.ont.object_types.get(ty).and_then(|t| t.security.actions.get(action)) {
            need.join(&self.need_of(&entry.run));
        }
        need
    }

    fn param_need(&self, ty: &str, action: &str, param: &str) -> Need {
        let mut need = self.run_need(ty, action);
        if let Some(req) = self
            .ont
            .object_types
            .get(ty)
            .and_then(|t| t.actions.get(action))
            .and_then(|a| a.params.get(param))
            .and_then(|p| p.security.as_ref())
        {
            need.join(&self.need_of(req));
        }
        need
    }

    pub fn reads_need(&self, ty: &str, reads: &[Read], action: &str) -> Need {
        let mut need = Need::default();
        for read in reads {
            match read {
                Read::Member { ty: owner, name } => need.join(&self.member_need(owner, name)),
                Read::Param { name } => need.join(&self.param_need(ty, action, name)),
            }
        }
        need
    }

    fn describe_need(&self, need: &Need) -> String {
        let level = self.ont.levels.get(need.level).map(String::as_str).unwrap_or("no level");
        if need.compartments.is_empty() {
            format!("`{level}`")
        } else {
            let compartments: Vec<&str> = need.compartments.iter().map(String::as_str).collect();
            format!("`{level}` with {}", compartments.join(" and "))
        }
    }

    pub(super) fn write_down(&self) {
        for w in self.writes.borrow().iter() {
            let value_need = self.reads_need(&w.action_type, &w.reads, &w.action);
            // A property of another type, such as one on a record the action creates, is named with its type.
            let (target_need, target_name) = match &w.target {
                Target::Property(owner, prop) if *owner != w.action_type => (self.member_need(owner, prop), format!("{owner}.{prop}")),
                Target::Property(owner, prop) => (self.member_need(owner, prop), prop.clone()),
                Target::System(system) => {
                    let level = self.profiles.get(system).map(|p| self.level_index(&p.level)).unwrap_or(0);
                    (Need { level, compartments: BTreeSet::new() }, system.clone())
                }
                Target::Param(owner, action, param) => (self.param_need(owner, action, param), format!("{action}.{param}")),
            };
            if target_need.covers(&value_need) {
                continue;
            }
            let released = self
                .ont
                .object_types
                .get(&w.action_type)
                .is_some_and(|t| {
                    t.security.releases.iter().any(|r| {
                        // A bare name still covers a property reached through a link, as it always has.
                        let names = r.to == target_name || matches!(&w.target, Target::Property(_, prop) if r.to == *prop);
                        names && r.fields.iter().any(|f| f.trim() == w.value)
                    })
                });
            if !released {
                self.error(
                    "write_down",
                    &w.path,
                    format!(
                        "`{}` needs {}, but this moves it to `{target_name}`, which only needs {}.",
                        w.value,
                        self.describe_need(&value_need),
                        self.describe_need(&target_need)
                    ),
                    format!(
                        "Send something less sensitive, or protect the target more. If this data really should go there, add `- {{ to: {target_name}, fields: [{}] }}` under `security.releases`. A release is a security decision, so have a person confirm it.",
                        w.value
                    ),
                );
            }
        }
    }
}
