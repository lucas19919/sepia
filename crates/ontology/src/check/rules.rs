//! What raises a signal: a type's rules, its thresholds, and what one raises in turn.

use super::*;
use crate::diag::name_fix;
use crate::infer::{Read, Scope, Ty};
use crate::model::*;
use std::collections::HashSet;

impl Checker<'_> {
    pub(super) fn rules(&self, ty: &str, t: &ObjectType, path: &str) {
        for (name, r) in &t.rules {
            let at = format!("{path}.rules.{name}");
            let scope = Scope { ty: Some(ty), ..Scope::default() };
            if r.value.is_some() && r.kind != "flag" {
                self.error(
                    "wrong_rule_key",
                    &format!("{at}.value"),
                    "`value` is for flags: it says what's at stake on the record a flag is raised on.",
                    "Remove `value`, or use `kind: flag`.",
                );
            }
            match r.kind.as_str() {
                "invariant" | "flag" if r.measure.is_some() || r.by.is_some() || r.filter.is_some() || r.above.is_some() || r.below.is_some() => {
                    self.error(
                        "wrong_rule_key",
                        &at,
                        "`measure`, `by`, `where`, `above` and `below` are for thresholds.",
                        "Remove them, or use `kind: threshold`.",
                    );
                }
                "invariant" => {
                    if r.when.is_some() {
                        self.error("wrong_rule_key", &at, "An invariant uses `must`, not `when`.", "Rename `when` to `must`.");
                    }
                    if r.severity.is_some() || !r.suggests.is_empty() {
                        self.error("wrong_rule_key", &at, "`severity` and `suggests` are for flags.", "Remove them, or use `kind: flag`.");
                    }
                    match &r.must {
                        Some(e) => {
                            let reads = self.boolean(e, scope, &format!("{at}.must"), "`must`");
                            self.reads.borrow_mut().insert(format!("{ty}.{name}"), reads);
                        }
                        None => self.error("missing_key", &format!("{at}.must"), "An invariant needs `must`.", "Add `must`: what has to hold."),
                    }
                }
                "flag" => {
                    if r.must.is_some() {
                        self.error("wrong_rule_key", &at, "A flag uses `when`, not `must`.", "Rename `must` to `when`.");
                    }
                    match &r.when {
                        Some(e) => {
                            let reads = self.boolean(e, scope, &format!("{at}.when"), "`when`");
                            self.reads.borrow_mut().insert(format!("{ty}.{name}"), reads);
                        }
                        None => self.error("missing_key", &format!("{at}.when"), "A flag needs `when`.", "Add `when`: what raises it."),
                    }
                    if let Some(e) = &r.value {
                        self.rule_value(ty, name, e, &at);
                    }
                    match r.severity.as_deref() {
                        Some("low" | "medium" | "high") => {}
                        Some(other) => self.error("bad_value", &at, format!("`severity: {other}` isn't allowed."), "Use `low`, `medium` or `high`."),
                        None => self.error("missing_key", &format!("{at}.severity"), "A flag needs `severity`.", "Add `low`, `medium` or `high`."),
                    }
                    for s in &r.suggests {
                        if !t.actions.contains_key(s) {
                            self.error(
                                "unknown_action",
                                &format!("{at}.suggests"),
                                format!("`{s}` isn't an action of {ty}."),
                                name_fix(s, t.actions.keys().map(String::as_str)),
                            );
                        }
                    }
                }
                "threshold" => self.threshold(ty, t, name, r, &at),
                "" => {}
                other => self.error("bad_value", &at, format!("`kind: {other}` isn't allowed."), "Use `invariant`, `flag` or `threshold`."),
            }
        }
    }

    /// A flag's value is a number worked out on the record it's raised on, such as an invoice's outstanding amount.
    /// Its reads are kept apart from the rule's, so reading the flag doesn't need what reading its value needs.
    fn rule_value(&self, ty: &str, name: &str, text: &str, at: &str) {
        let path = format!("{at}.value");
        let scope = Scope { ty: Some(ty), ..Scope::default() };
        let Some((value_ty, reads, _, text_used)) = self.expression(text, scope, &path) else { return };
        if !matches!(value_ty, Ty::Int | Ty::Dec | Ty::Money | Ty::Any | Ty::Null) {
            self.error(
                "not_a_number",
                &path,
                format!("`value` must give a number, but this gives {}.", value_ty.describe()),
                "Write an expression that gives an integer, a decimal or money, such as `outstanding`.",
            );
        }
        if text_used {
            self.warn("text_in_logic", &path, "This uses a `text` property, which lets untrusted text affect logic.", "Use a structured property if you can.");
        }
        self.reads.borrow_mut().insert(value_key(ty, name), reads);
    }

    /// The clearance needed to read a flag's value: what the flag needs, and everything its value reads.
    pub fn value_need(&self, ty: &str, name: &str) -> Need {
        let mut need = self.member_need(ty, name);
        let reads = self.reads.borrow().get(&value_key(ty, name)).cloned().unwrap_or_default();
        need.join(&self.reads_need(ty, &reads, ""));
        need
    }

    /// A threshold watches one of the type's metrics: over the records `where` picks, in each group `by` makes, it
    /// raises a flag while the value is past its line.
    fn threshold(&self, ty: &str, t: &ObjectType, name: &str, r: &Rule, at: &str) {
        if r.must.is_some() || r.when.is_some() {
            self.error("wrong_rule_key", at, "A threshold uses `measure` with `above` or `below`, not `must` or `when`.", "Remove `must` and `when`, and say the line with `above` or `below`.");
        }
        if !r.suggests.is_empty() {
            self.error("wrong_rule_key", &format!("{at}.suggests"), "A threshold is about a group of records, not one, so it can't suggest an action.", "Remove `suggests`.");
        }
        match r.severity.as_deref() {
            Some("low" | "medium" | "high") => {}
            Some(other) => self.error("bad_value", at, format!("`severity: {other}` isn't allowed."), "Use `low`, `medium` or `high`."),
            None => self.error("missing_key", &format!("{at}.severity"), "A threshold needs `severity`.", "Add `low`, `medium` or `high`."),
        }
        match (r.above, r.below) {
            (Some(_), Some(_)) => self.error("wrong_rule_key", at, "A threshold has one line, so it takes `above` or `below`, not both.", "Keep one, and write a second rule for the other."),
            (None, None) => self.error("missing_key", &format!("{at}.above"), "A threshold needs a line to cross.", "Add `above` or `below`, with a number."),
            _ => {}
        }
        let mut reads = Vec::new();
        match r.measure.as_deref() {
            Some(measure) => match self.member(ty, measure) {
                Mem::Function(Ty::Int | Ty::Dec | Ty::Money | Ty::Any, true) => reads.push(Read::Member { ty: ty.to_string(), name: measure.to_string() }),
                Mem::Function(_, true) => self.error("not_a_number", &format!("{at}.measure"), format!("`{measure}` doesn't give a number, so it has no line to cross."), "Watch a metric that returns an integer, a decimal or money."),
                Mem::Missing => self.error(
                    "unknown_member",
                    &format!("{at}.measure"),
                    format!("{ty} has no metric `{measure}`."),
                    name_fix(measure, t.functions.iter().filter(|(_, f)| f.over == "set").map(|(n, _)| n.as_str())),
                ),
                _ => self.error("not_a_metric", &format!("{at}.measure"), format!("`{measure}` isn't a metric, so it doesn't work over a group of records."), "Name a function with `over: set`."),
            },
            None => self.error("missing_key", &format!("{at}.measure"), "A threshold needs `measure`.", format!("Add `measure`: a metric of {ty}.")),
        }
        if let Some(by) = r.by.as_deref() {
            let mut here = ty.to_string();
            let steps: Vec<&str> = by.split('.').collect();
            for (i, step) in steps.iter().enumerate() {
                let last = i + 1 == steps.len();
                match self.member(&here, step) {
                    Mem::One(target) => {
                        reads.push(Read::Member { ty: here.clone(), name: step.to_string() });
                        here = target;
                    }
                    Mem::Property(Ty::Text | Ty::List(_)) if last => {
                        self.error("bad_by", &format!("{at}.by"), format!("`{step}` holds free text or a list, so it can't group records."), "Group by a property with one structured value, or a `one` link.");
                        return;
                    }
                    Mem::Property(_) if last => reads.push(Read::Member { ty: here.clone(), name: step.to_string() }),
                    Mem::Missing => {
                        self.error("unknown_member", &format!("{at}.by"), format!("{here} has no `{step}`."), name_fix(step, self.member_names(&here).iter().map(String::as_str)));
                        return;
                    }
                    _ => {
                        self.error("bad_by", &format!("{at}.by"), format!("`{by}` isn't a property or a path of `one` links."), "Group by a property, such as `status`, or follow `one` links to one, such as `customer.segment`.");
                        return;
                    }
                }
            }
        }
        if let Some(filter) = r.filter.as_deref() {
            let scope = Scope { ty: Some(ty), ..Scope::default() };
            reads.extend(self.boolean(filter, scope, &format!("{at}.where"), "`where`"));
        }
        self.reads.borrow_mut().insert(format!("{ty}.{name}"), reads);
    }

    pub(super) fn raise_when(&self, ty: &str, t: &ObjectType, when: &str, to: &str, read_level: usize, at: &str) {
        if !self.ont.levels.iter().any(|l| l == to) {
            self.error("unknown_level", at, format!("`{to}` isn't a security level."), name_fix(to, self.ont.levels.iter().map(String::as_str)));
        } else if self.level_index(to) <= read_level {
            self.error("raise_not_above_read", at, format!("`to: {to}` isn't above this type's `read`."), "Raise to a higher level, or remove this.");
        }
        let reads = self.boolean(when, Scope { ty: Some(ty), ..Scope::default() }, &format!("{at}.when"), "A raise condition");
        let mut stack = reads;
        let mut seen = HashSet::new();
        while let Some(read) = stack.pop() {
            let Read::Member { ty: owner, name } = read else { continue };
            if !seen.insert((owner.clone(), name.clone())) {
                continue;
            }
            let follows_link = owner != ty || (!t.properties.contains_key(&name) && !t.functions.contains_key(&name));
            if follows_link {
                self.error(
                    "raise_follows_link",
                    &format!("{at}.when"),
                    format!("This reads `{owner}.{name}`, but a raise condition may only name properties on the same record."),
                    "Use a property on this record, or `from: link` to follow a linked record.",
                );
                return;
            }
            if let Some(more) = self.reads.borrow().get(&format!("{owner}.{name}")) {
                stack.extend(more.iter().cloned());
            }
        }
    }

    pub(super) fn raise_cycles(&self) {
        for (ty, t) in &self.ont.object_types {
            let mut seen = vec![ty.clone()];
            let mut current: Vec<&Raise> = t.security.raise.iter().collect();
            let mut owner = ty.clone();
            while let Some(Raise::From { link }) = current.iter().find(|r| matches!(r, Raise::From { .. })) {
                let Mem::One(next) = self.member(&owner, link) else { break };
                if seen.contains(&next) {
                    self.error(
                        "raise_from_cycle",
                        &format!("object_types.{ty}.security.raise"),
                        format!("`from` links form a loop: {} -> {next}.", seen.join(" -> ")),
                        "Remove one `from`, so a record's level has one direction to follow.",
                    );
                    return;
                }
                seen.push(next.clone());
                let Some(nt) = self.ont.object_types.get(&next) else { break };
                current = nt.security.raise.iter().collect();
                owner = next;
            }
        }
    }
}
