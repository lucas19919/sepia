//! What an action asks for, writes and undoes.

use super::*;
use crate::cel;
use crate::diag::name_fix;
use crate::infer::{Read, Scope, Ty, assignable};
use crate::model::*;
use indexmap::IndexMap;

impl Checker<'_> {
    pub(super) fn actions(&self, ty: &str, t: &ObjectType, path: &str) {
        for (name, a) in &t.actions {
            self.action(ty, t, name, a, &format!("{path}.actions.{name}"));
        }
    }

    pub(super) fn action(&self, ty: &str, t: &ObjectType, name: &str, a: &Action, at: &str) {
        if a.target != "record" && a.target != "none" {
            self.error("bad_value", at, format!("`target: {}` isn't allowed.", a.target), "Use `record` or `none`.");
        }
        let record = if a.target == "none" { None } else { Some(ty) };
        let scope = Scope { ty: record, params: Some(&a.params), ..Scope::default() };
        for (pname, p) in &a.params {
            let pat = format!("{at}.params.{pname}");
            if !p.ty.is_empty() && !PRIMITIVES.contains(&p.ty.as_str()) && !self.type_exists(&p.ty) {
                self.error("unknown_type", &pat, format!("`{}` isn't a parameter type.", p.ty), name_fix(&p.ty, PRIMITIVES));
            }
            if p.ty == "enum" && p.values.is_empty() {
                self.error("enum_without_values", &pat, "An enum needs `values`.", "Add `values`: the allowed names.");
            }
            if let Some(req) = &p.security {
                self.requirement_names(req, &pat);
            }
        }
        if let Some(cond) = &a.allowed_if {
            let reads = self.boolean(cond, scope.clone(), &format!("{at}.allowed_if"), "`allowed_if`");
            let need = self.reads_need(ty, &reads, name);
            let run = self.run_need(ty, name);
            if !run.covers(&need) {
                self.warn(
                    "allowed_if_probe",
                    &format!("{at}.allowed_if"),
                    "This reads something the `run` clearance can't, so an actor could probe it by trying values.",
                    "Raise `run`, or base the limit on something the actor can read.",
                );
            }
        }
        for (i, item) in a.context.iter().enumerate() {
            let cat = format!("{at}.context[{i}]");
            let Some((_, reads, _, _)) = self.expression(item, Scope { ty: record, ..Scope::default() }, &cat) else { continue };
            let need = self.reads_need(ty, &reads, name);
            let run = self.run_need(ty, name);
            if !run.covers(&need) {
                self.warn(
                    "context_needs_more",
                    &cat,
                    format!("`{item}` needs more clearance than `run`, so some actors will see it as withheld."),
                    "Raise `run`, or accept that it comes back withheld.",
                );
            }
        }
        if a.effects.is_empty() {
            self.error("no_effects", &format!("{at}.effects"), "This action does nothing.", "Add at least one effect.");
        }
        let calls = a.effects.iter().filter(|e| matches!(e, Effect::Call { .. })).count();
        if calls > 1 {
            self.error("too_many_calls", &format!("{at}.effects"), "An action can have only one `call`.", "Split this into separate actions.");
        }
        if calls >= 1 && a.effects.len() > 1 {
            self.error(
                "call_with_effects",
                &format!("{at}.effects"),
                "With a `call`, `effects` holds only that call.",
                "Move the local changes to `on_done`, so they apply only if the call succeeds.",
            );
        }
        if calls == 0 && !a.on_done.is_empty() {
            self.error(
                "on_done_without_call",
                &format!("{at}.on_done"),
                "`on_done` only applies with a `call`.",
                "Move these into `effects`, unless they're already there.",
            );
        }
        let mut result: Option<&IndexMap<String, String>> = None;
        for (i, e) in a.effects.iter().enumerate() {
            let eat = format!("{at}.effects[{i}]");
            if let Effect::Call { system, operation, .. } = e {
                result = self.profiles.get(system).and_then(|p| p.operations.get(operation)).map(|o| &o.returns);
            }
            self.effect(ty, name, e, scope.clone(), &eat);
        }
        let done_scope = Scope { result, ..scope.clone() };
        for (i, e) in a.on_done.iter().enumerate() {
            let eat = format!("{at}.on_done[{i}]");
            if matches!(e, Effect::Call { .. }) {
                self.error("call_in_on_done", &eat, "`on_done` can't hold a `call`.", "An action has one call, so make this a separate action.");
                continue;
            }
            self.effect(ty, name, e, done_scope.clone(), &eat);
        }
        if a.target == "none" && !a.effects.iter().any(|e| matches!(e, Effect::Create { .. })) {
            self.error("target_none_without_create", at, "An action with `target: none` must create a record.", "Add a `create` effect, or remove `target: none`.");
        }
        self.undo(ty, name, t, a, record, at);
    }

    fn undo(&self, ty: &str, name: &str, t: &ObjectType, a: &Action, record: Option<&str>, at: &str) {
        let Undo::Action { action, with } = &a.undo else { return };
        let uat = format!("{at}.undo");
        let Some(target) = t.actions.get(action) else {
            self.error(
                "unknown_action",
                &uat,
                format!("`{action}` isn't an action of this type."),
                name_fix(action, t.actions.keys().map(String::as_str)),
            );
            return;
        };
        for (pname, value) in with {
            let wat = format!("{uat}.with.{pname}");
            let Some(p) = target.params.get(pname) else {
                self.error(
                    "unknown_param",
                    &wat,
                    format!("`{action}` has no parameter `{pname}`."),
                    name_fix(pname, target.params.keys().map(String::as_str)),
                );
                continue;
            };
            let scope = Scope { ty: record, params: Some(&a.params), previous: true, ..Scope::default() };
            let want = self.declared_ty(&p.ty, p.of.as_deref(), &p.values);
            let reads = self.value(value, &want, scope, &wat);
            // Whoever can run the undo can read its parameters, so what fills them can't need more.
            self.writes.borrow_mut().push(Write {
                action_type: ty.to_string(),
                action: name.to_string(),
                value: value.trim().to_string(),
                reads,
                target: Target::Param(ty.to_string(), action.clone(), pname.clone()),
                path: wat.clone(),
            });
        }
        for (pname, p) in &target.params {
            if p.required && !with.contains_key(pname) {
                self.error(
                    "missing_parameter",
                    &uat,
                    format!("`{action}` needs the parameter `{pname}`."),
                    format!("Add `{pname}` under `with`. `previous(property)` gives the value before this action ran."),
                );
            }
        }
    }

    /// Checks a value going into a typed place. A bare enum name is allowed there.
    pub(super) fn value(&self, text: &str, want: &Ty, scope: Scope<'_>, path: &str) -> Vec<Read> {
        if let Ty::Enum(values) = want {
            if values.iter().any(|v| v == text.trim()) {
                return Vec::new();
            }
            if let Ok(cel::Expr::Str(s)) = cel::parse(text)
                && !values.contains(&s)
            {
                self.error("unknown_enum_value", path, format!("'{s}' isn't one of this enum's values."), name_fix(&s, values.iter().map(String::as_str)));
                return Vec::new();
            }
            if let Ok(cel::Expr::Ident(s)) = cel::parse(text)
                && scope.ty.is_none_or(|t| !self.known_member(t, &s))
            {
                self.error("unknown_enum_value", path, format!("`{s}` isn't one of this enum's values."), name_fix(&s, values.iter().map(String::as_str)));
                return Vec::new();
            }
        }
        let Some((got, reads, _, _)) = self.expression(text, scope, path) else { return Vec::new() };
        if !assignable(&got, want) {
            self.error(
                "wrong_value_type",
                path,
                format!("This needs {}, but the value gives {}.", want.describe(), got.describe()),
                "Change the value so its type fits.",
            );
        }
        reads
    }

    /// `creating` is a record the action makes. No source row stands behind it, so no sync overwrites what it sets.
    #[allow(clippy::too_many_arguments)]
    fn set_values(&self, action_type: &str, action: &str, owner: &str, set: &IndexMap<String, String>, scope: Scope<'_>, at: &str, creating: bool) {
        let Some(t) = self.ont.object_types.get(owner) else { return };
        for (prop, value) in set {
            let pat = format!("{at}.set.{prop}");
            let Some(p) = t.properties.get(prop) else {
                self.error(
                    "unknown_target",
                    &pat,
                    format!("{owner} has no property `{prop}` to set."),
                    name_fix(prop, t.properties.keys().map(String::as_str)),
                );
                continue;
            };
            if value.trim() == "null" && p.required {
                self.error("clear_required", &pat, format!("`{prop}` is required, so it can't be cleared."), "Set a value, or make the property optional.");
                continue;
            }
            let want = self.declared_ty(&p.ty, p.of.as_deref(), &p.values);
            let reads = self.value(value, &want, scope.clone(), &pat);
            self.writes.borrow_mut().push(Write {
                action_type: action_type.to_string(),
                action: action.to_string(),
                value: value.trim().to_string(),
                reads,
                target: Target::Property(owner.to_string(), prop.clone()),
                path: pat.clone(),
            });
            if !creating {
                self.check_source_owned(owner, prop, &pat);
            }
        }
    }

    fn check_source_owned(&self, owner: &str, prop: &str, at: &str) {
        let Some(b) = self.bindings else { return };
        for binding in b.bindings.iter().filter(|x| x.object_type == owner) {
            if let Some(c) = binding.columns.get(prop) {
                let authority = c.authority.as_deref().unwrap_or(&binding.authority);
                if authority == "source" {
                    self.warn(
                        "set_source_owned",
                        at,
                        format!("`{prop}` has `authority: source`, so the next sync will overwrite this."),
                        "Record the outcome in a property with no binding, or call the source.",
                    );
                    return;
                }
            }
        }
    }

    fn link_values(&self, owner: &str, links: &IndexMap<String, String>, scope: Scope<'_>, at: &str) {
        for (link, value) in links {
            let lat = format!("{at}.link.{link}");
            let target = match self.member(owner, link) {
                Mem::One(t) | Mem::Many(t) => t,
                _ => {
                    self.error(
                        "unknown_target",
                        &lat,
                        format!("{owner} has no link `{link}`."),
                        name_fix(link, self.member_names(owner).iter().map(String::as_str)),
                    );
                    continue;
                }
            };
            self.value(value, &Ty::Rec(target), scope.clone(), &lat);
        }
    }

    fn effect(&self, ty: &str, action: &str, e: &Effect, scope: Scope<'_>, at: &str) {
        match e {
            Effect::Set(set) => {
                if scope.ty.is_none() {
                    self.error("no_record", at, "This action has no target record to change.", "Use `create`, or give the action a target.");
                    return;
                }
                self.set_values(ty, action, ty, set, scope, at, false);
            }
            Effect::Link(links) | Effect::Unlink(links) => {
                if scope.ty.is_none() {
                    self.error("no_record", at, "This action has no target record to change.", "Use `create`, or give the action a target.");
                    return;
                }
                self.link_values(ty, links, scope, at);
            }
            Effect::Create { ty: created, set, link } => {
                let Some(t) = self.ont.object_types.get(created) else {
                    self.error(
                        "unknown_target",
                        at,
                        format!("`{created}` isn't an object type."),
                        name_fix(created, self.ont.object_types.keys().map(String::as_str)),
                    );
                    return;
                };
                self.set_values(ty, action, created, set, scope.clone(), at, true);
                self.link_values(created, link, scope, at);
                for (name, p) in &t.properties {
                    if p.required && !set.contains_key(name) {
                        self.error(
                            "create_missing_required",
                            at,
                            format!("{created} needs `{name}`, and this doesn't set it."),
                            format!("Add `{name}` under `set`."),
                        );
                    }
                }
                for (name, l) in &t.links {
                    if l.required && !link.contains_key(name) {
                        self.error(
                            "create_missing_required",
                            at,
                            format!("{created} needs the link `{name}`, and this doesn't set it."),
                            format!("Add `{name}` under `link`."),
                        );
                    }
                }
            }
            Effect::ForEach { path, set } => {
                let Some((got, _, _, _)) = self.expression(path, scope.clone(), &format!("{at}.for_each")) else { return };
                let owner = match got {
                    Ty::List(inner) => match *inner {
                        Ty::Rec(t) => t,
                        _ => String::new(),
                    },
                    _ => String::new(),
                };
                if owner.is_empty() {
                    self.error("for_each_not_records", &format!("{at}.for_each"), "`for_each` needs a list of records.", "Follow a `many` link.");
                    return;
                }
                let inner = Scope { ty: Some(&owner), ..scope };
                self.set_values(ty, action, &owner, set, inner, at, false);
            }
            Effect::Call { system, operation, with } => self.call(ty, action, system, operation, with, scope, at),
            Effect::Delete(value) => self.delete_effect(value, scope, at),
        }
    }

    fn call(&self, ty: &str, action: &str, system: &str, operation: &str, with: &IndexMap<String, String>, scope: Scope<'_>, at: &str) {
        let Some(profile) = self.profiles.get(system) else {
            self.error(
                "unknown_system",
                at,
                format!("There's no connector profile for `{system}`."),
                format!("Add `connectors/{system}.yaml`, or call a system that has one."),
            );
            return;
        };
        if operation.is_empty() {
            return;
        }
        let Some(op) = profile.operations.get(operation) else {
            self.error(
                "unknown_operation",
                at,
                format!("`{system}` has no operation `{operation}`."),
                name_fix(operation, profile.operations.keys().map(String::as_str)),
            );
            return;
        };
        for (pname, value) in with {
            let wat = format!("{at}.with.{pname}");
            let Some(p) = op.params.get(pname) else {
                self.error(
                    "unknown_parameter",
                    &wat,
                    format!("`{system}.{operation}` has no parameter `{pname}`."),
                    name_fix(pname, op.params.keys().map(String::as_str)),
                );
                continue;
            };
            let want = self.declared_ty(&p.ty, None, &[]);
            let reads = self.value(value, &want, scope.clone(), &wat);
            self.writes.borrow_mut().push(Write {
                action_type: ty.to_string(),
                action: action.to_string(),
                value: value.trim().to_string(),
                reads,
                target: Target::System(system.to_string()),
                path: wat.clone(),
            });
        }
        for (pname, p) in &op.params {
            if p.required && !with.contains_key(pname) {
                self.error(
                    "missing_parameter",
                    at,
                    format!("`{system}.{operation}` needs the parameter `{pname}`, of type {}.", p.ty),
                    format!("Add `{pname}: value` under `with`. The value is an expression, such as a property name or `params.x`."),
                );
            }
        }
    }

    pub(super) fn requirement_names(&self, req: &Requirement, path: &str) {
        if !req.level.is_empty() && !self.ont.levels.contains(&req.level) {
            self.error(
                "unknown_level",
                path,
                format!("`{}` isn't a security level.", req.level),
                name_fix(&req.level, self.ont.levels.iter().map(String::as_str)),
            );
        }
        for c in &req.compartments {
            if !self.ont.compartments.contains(c) {
                self.error(
                    "unknown_compartment",
                    path,
                    format!("`{c}` isn't a compartment."),
                    name_fix(c, self.ont.compartments.iter().map(String::as_str)),
                );
            }
        }
    }
}
