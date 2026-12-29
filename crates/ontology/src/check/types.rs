//! What a type declares: its header, properties, links, functions and interfaces, and the names everything has.

use super::*;
use crate::diag::name_fix;
use crate::infer::{Read, Scope, Ty, assignable};
use crate::model::*;
use std::collections::{HashMap, HashSet};

impl Checker<'_> {
    pub(super) fn names(&self) {
        for name in self.ont.interfaces.keys().chain(self.ont.object_types.keys()) {
            if !is_pascal(name) {
                self.error("bad_name", &format!("object_types.{name}"), format!("`{name}` isn't in PascalCase."), "Name types and interfaces like `PurchaseOrder`.");
            }
        }
        if self.ont.object_types.contains_key("Document") {
            self.error("reserved_name", "object_types.Document", "`Document` is built in.", "Use another name, and link to `Document` if you need to.");
        }
        for name in self.ont.interfaces.keys() {
            if self.ont.object_types.contains_key(name) {
                self.error("name_clash", &format!("interfaces.{name}"), format!("`{name}` is both a type and an interface."), "Rename one of them.");
            }
        }
        for (ty, t) in &self.ont.object_types {
            let path = format!("object_types.{ty}");
            let mut seen: HashMap<&str, &str> = HashMap::new();
            let sections: [(&str, Vec<&str>); 5] = [
                ("property", t.properties.keys().map(String::as_str).collect()),
                ("link", t.links.keys().map(String::as_str).collect()),
                ("function", t.functions.keys().map(String::as_str).collect()),
                ("rule", t.rules.keys().map(String::as_str).collect()),
                ("action", t.actions.keys().map(String::as_str).collect()),
            ];
            for (kind, names) in &sections {
                for name in names {
                    if !is_snake(name) {
                        self.error("bad_name", &format!("{path}.{name}"), format!("`{name}` isn't in snake_case."), "Name members like `days_late`.");
                    }
                    if RESERVED.contains(name) {
                        self.error("reserved_name", &format!("{path}.{name}"), format!("`{name}` is reserved."), "Use another name.");
                    }
                    if let Some(other) = seen.insert(name, kind) {
                        self.error(
                            "name_clash",
                            &format!("{path}.{name}"),
                            format!("`{name}` is both a {other} and a {kind} on {ty}."),
                            "A type's members share one set of names, so rename one.",
                        );
                    }
                }
            }
        }
    }

    pub(super) fn properties(&self, ty: &str, t: &ObjectType, path: &str) {
        for (name, p) in &t.properties {
            let at = format!("{path}.properties.{name}");
            self.property_shape(p, &at);
            let _ = ty;
        }
    }

    fn property_shape(&self, p: &Property, at: &str) {
        if !p.ty.is_empty() && !PRIMITIVES.contains(&p.ty.as_str()) {
            self.error("unknown_type", at, format!("`{}` isn't a property type.", p.ty), name_fix(&p.ty, PRIMITIVES));
        }
        if p.ty == "enum" && p.values.is_empty() {
            self.error("enum_without_values", at, "An enum needs `values`.", "Add `values`: the allowed names.");
        }
        if p.ty != "enum" && !p.values.is_empty() {
            self.error("values_without_enum", at, "Only an enum has `values`.", "Set `type: enum`, or remove `values`.");
        }
        if p.ty == "list" && p.of.is_none() {
            self.error("list_without_of", at, "A list needs `of`.", "Add `of`: the type of each item.");
        }
        if !["none", "exact", "semantic"].contains(&p.search.as_str()) {
            self.error("bad_value", at, format!("`search: {}` isn't allowed.", p.search), "Use `none`, `exact` or `semantic`.");
        }
    }

    pub(super) fn links(&self, t: &ObjectType, path: &str) {
        for (name, l) in &t.links {
            let at = format!("{path}.links.{name}");
            if !self.type_exists(&l.to) {
                self.error(
                    "unknown_target",
                    &at,
                    format!("`{}` isn't an object type.", l.to),
                    name_fix(&l.to, self.ont.object_types.keys().map(String::as_str)),
                );
                continue;
            }
            for (field, value) in [("cardinality", &l.cardinality), ("inverse_cardinality", &l.inverse_cardinality)] {
                if !value.is_empty() && value != "one" && value != "many" {
                    self.error("bad_value", &at, format!("`{field}: {value}` isn't allowed."), "Use `one` or `many`.");
                }
            }
            if !l.inverse.is_empty() {
                if !is_snake(&l.inverse) {
                    self.error("bad_name", &at, format!("`{}` isn't in snake_case.", l.inverse), "Name it like `shipments`.");
                }
                if let Some(target) = self.ont.object_types.get(&l.to) {
                    let clash = target.properties.contains_key(&l.inverse)
                        || target.links.contains_key(&l.inverse)
                        || target.functions.contains_key(&l.inverse)
                        || target.rules.contains_key(&l.inverse)
                        || target.actions.contains_key(&l.inverse);
                    if clash {
                        self.error(
                            "inverse_clash",
                            &at,
                            format!("The inverse `{}` clashes with a member of {}.", l.inverse, l.to),
                            "Choose another inverse name.",
                        );
                    }
                }
            }
        }
        // Two links with the same inverse on the same target would overwrite each other.
        let mut seen: HashMap<(String, String), String> = HashMap::new();
        for (ty, t) in &self.ont.object_types {
            for (name, l) in &t.links {
                let key = (l.to.clone(), l.inverse.clone());
                let here = format!("{ty}.{name}");
                if let Some(other) = seen.get(&key) {
                    if other != &here && path.ends_with(ty.as_str()) {
                        self.error(
                            "inverse_clash",
                            &format!("object_types.{ty}.links.{name}"),
                            format!("`{}` is already the inverse of {other}.", l.inverse),
                            "Choose another inverse name.",
                        );
                    }
                } else {
                    seen.insert(key, here);
                }
            }
        }
    }

    pub(super) fn functions(&self, ty: &str, t: &ObjectType, path: &str) {
        for (name, f) in &t.functions {
            let at = format!("{path}.functions.{name}");
            let is_set = f.over == "set";
            if f.over != "set" && f.over != "record" {
                self.error("bad_value", &at, format!("`over: {}` isn't allowed.", f.over), "Use `record` or `set`.");
            }
            if !f.returns.is_empty() && !PRIMITIVES.contains(&f.returns.as_str()) && !self.type_exists(&f.returns) {
                self.error("unknown_type", &at, format!("`{}` isn't a type a function can return.", f.returns), name_fix(&f.returns, PRIMITIVES));
            }
            if f.returns == "enum" {
                self.error("unknown_type", &at, "A function can't return an enum, because it has no `values`.", "Return a string.");
            }
            if f.returns == "list" && f.of.is_none() {
                self.error("list_without_of", &at, "A function returning a list needs `of`.", "Add `of`: the type of each item.");
            }
            let scope = Scope { ty: Some(ty), records: is_set, ..Scope::default() };
            let Some((got, reads, used_records, used_text)) = self.expression(&f.expression, scope, &format!("{at}.expression")) else {
                continue;
            };
            self.reads.borrow_mut().insert(format!("{ty}.{name}"), reads);
            let want = self.declared_ty(&f.returns, f.of.as_deref(), &[]);
            if !assignable(&got, &want) {
                self.error(
                    "wrong_return",
                    &at,
                    format!("This says it returns {}, but its expression gives {}.", want.describe(), got.describe()),
                    "Change `returns`, or the expression.",
                );
            }
            if is_set && !used_records {
                self.error("set_without_records", &at, "A function with `over: set` must use `records`.", "Work from `records`, or remove `over: set`.");
            }
            if used_text {
                self.warn("text_in_logic", &at, "This uses a `text` property, which lets untrusted text affect logic.", "Use a structured property if you can.");
            }
        }
    }

    pub(super) fn function_cycles(&self) {
        let reads = self.reads.borrow();
        let is_function = |ty: &str, name: &str| {
            self.ont.object_types.get(ty).is_some_and(|t| t.functions.contains_key(name))
        };
        fn visit(
            key: &str,
            reads: &HashMap<String, Vec<Read>>,
            is_function: &dyn Fn(&str, &str) -> bool,
            stack: &mut Vec<String>,
            done: &mut HashSet<String>,
        ) -> Option<Vec<String>> {
            if let Some(start) = stack.iter().position(|k| k == key) {
                return Some(stack[start..].to_vec());
            }
            if !done.insert(key.to_string()) {
                return None;
            }
            stack.push(key.to_string());
            for read in reads.get(key).into_iter().flatten() {
                if let Read::Member { ty, name } = read
                    && is_function(ty, name)
                    && let Some(cycle) = visit(&format!("{ty}.{name}"), reads, is_function, stack, done)
                {
                    return Some(cycle);
                }
            }
            stack.pop();
            None
        }
        let mut done = HashSet::new();
        let mut keys: Vec<&String> = reads.keys().collect();
        keys.sort();
        for key in keys {
            let mut stack = Vec::new();
            if let Some(cycle) = visit(key, &reads, &is_function, &mut stack, &mut done) {
                let (ty, name) = cycle[0].split_once('.').unwrap_or((&cycle[0], ""));
                let bodies: Vec<String> = cycle
                    .iter()
                    .filter_map(|k| {
                        let (owner, function) = k.split_once('.')?;
                        let f = self.ont.object_types.get(owner)?.functions.get(function)?;
                        Some(format!("`{k}` is \"{}\"", f.expression))
                    })
                    .collect();
                self.error(
                    "function_cycle",
                    &format!("object_types.{ty}.functions.{name}"),
                    format!(
                        "These functions depend on each other: {} -> {}. {}.",
                        cycle.join(" -> "),
                        cycle[0],
                        bodies.join("; ")
                    ),
                    "Read each function's `meaning`, and remove the reference that doesn't belong there. A function can't depend on itself.",
                );
                return;
            }
        }
    }

    /// `shows_first` names parts of a record, other than its identity, which always comes first, and at most five record
    /// functions, each once.
    fn shows_first(&self, ty: &str, t: &ObjectType, path: &str) {
        let at = format!("{path}.shows_first");
        let mut seen: Vec<&str> = Vec::new();
        for part in &t.shows_first.parts {
            if !SHOWN_PARTS.contains(&part.as_str()) {
                self.error(
                    "unknown_part",
                    &format!("{at}.parts"),
                    format!("`{part}` isn't a part of a record that can come first."),
                    format!("Use some of: {}. Identity always comes first.", SHOWN_PARTS.join(", ")),
                );
            } else if seen.contains(&part.as_str()) {
                self.error("repeated", &format!("{at}.parts"), format!("`{part}` is listed twice."), "List each part once.");
            }
            seen.push(part);
        }
        if t.shows_first.measures.len() > 5 {
            self.error("too_many_measures", &format!("{at}.measures"), "There can be at most five measures shown first.", "Keep the five that matter most.");
        }
        let mut seen: Vec<&str> = Vec::new();
        for name in &t.shows_first.measures {
            let record_function = t.functions.get(name).is_some_and(|f| f.over != "set");
            if !record_function {
                let fix = if t.functions.get(name).is_some() {
                    format!("`{name}` is a metric, over many records. Name a record function instead, or add one.")
                } else if t.properties.contains_key(name) {
                    format!("`{name}` is a property. Values are shown already; name a record function, or add one.")
                } else {
                    name_fix(name, t.functions.iter().filter(|(_, f)| f.over != "set").map(|(n, _)| n.as_str()))
                };
                self.error("unknown_member", &format!("{at}.measures"), format!("`{name}` isn't a record function of {ty}."), fix);
            } else if seen.contains(&name.as_str()) {
                self.error("repeated", &format!("{at}.measures"), format!("`{name}` is listed twice."), "List each measure once.");
            }
            seen.push(name);
        }
    }

    /// `when` names a property or record function of the type that's a date or a timestamp, or two for a span.
    pub(super) fn when(&self, ty: &str, t: &ObjectType, path: &str) {
        let Some(when) = &t.when else { return };
        let at = format!("{path}.when");
        for name in when.members() {
            let ty_of = match (t.properties.get(name), t.functions.get(name)) {
                (Some(p), _) => Some(p.ty.as_str()),
                (None, Some(f)) if f.over != "set" => Some(f.returns.as_str()),
                _ => None,
            };
            match ty_of {
                None => self.error(
                    "unknown_member",
                    &at,
                    format!("`{name}` isn't a property or record function of {ty}."),
                    name_fix(name, t.properties.iter().filter(|(_, p)| matches!(p.ty.as_str(), "date" | "timestamp")).map(|(n, _)| n.as_str())),
                ),
                Some("date" | "timestamp") => {}
                Some(other) => self.error(
                    "type_error",
                    &at,
                    format!("`{name}` is {other}, so it can't say when a record happened."),
                    "Name a `date` or `timestamp` property, or a record function that returns one.",
                ),
            }
        }
        if let When::Span { from, to } = when
            && from == to
        {
            self.error("repeated", &at, format!("The span starts and ends with `{from}`."), "Name the time it starts in `from` and the time it ends in `to`, or write one name for a moment.");
        }
    }

    pub(super) fn header(&self, ty: &str, t: &ObjectType, path: &str) {
        let is_title = |name: &str| {
            t.properties.contains_key(name) || t.functions.get(name).is_some_and(|f| f.over != "set")
        };
        if !t.title.is_empty() && !is_title(&t.title) {
            self.error(
                "unknown_member",
                &format!("{path}.title"),
                format!("`{}` isn't a property or record function of {ty}.", t.title),
                name_fix(&t.title, t.properties.keys().map(String::as_str)),
            );
        }
        if t.key_properties.len() > 5 {
            self.error("too_many_key_properties", &format!("{path}.key_properties"), "There can be at most five key properties.", "Keep the five that matter most.");
        }
        for k in &t.key_properties {
            if !is_title(k) {
                self.error(
                    "unknown_member",
                    &format!("{path}.key_properties"),
                    format!("`{k}` isn't a property or record function of {ty}."),
                    name_fix(k, t.properties.keys().map(String::as_str)),
                );
            }
        }
        self.shows_first(ty, t, path);
        self.when(ty, t, path);
        for key in &t.identity {
            if key.is_empty() {
                self.error("wrong_shape", &format!("{path}.identity"), "An identity key is empty.", "List at least one property.");
            }
            for part in key {
                if !t.properties.contains_key(part) {
                    self.error(
                        "unknown_member",
                        &format!("{path}.identity"),
                        format!("`{part}` isn't a property of {ty}."),
                        name_fix(part, t.properties.keys().map(String::as_str)),
                    );
                }
            }
        }
    }

    pub(super) fn tests(&self, ty: &str, t: &ObjectType, path: &str) {
        for (i, test) in t.tests.iter().enumerate() {
            let at = format!("{path}.tests[{i}]");
            for used in &test.uses {
                let (owner, member) = used.split_once('.').unwrap_or((ty, used));
                if !self.known_member(owner, member) {
                    let hint = name_fix(member, self.member_names(owner).iter().map(String::as_str));
                    self.error("unknown_member", &at, format!("`{used}` doesn't exist."), hint);
                }
            }
        }
    }

    fn compatible(&self, have: &Ty, want: &Ty) -> bool {
        match (have, want) {
            (Ty::Enum(_), Ty::Enum(_)) => true,
            (a, b) => a == b || assignable(a, b),
        }
    }

    pub(super) fn implements(&self, t: &ObjectType, path: &str) {
        for imp in &t.implements {
            let at = format!("{path}.implements");
            let Some(interface) = self.interface_named(&imp.interface) else {
                let fix = if !self.ont.is_0_2() && crate::load::standard().0.contains_key(&imp.interface) {
                    format!("`{}` is a standard interface of language 0.2. Write `language: \"0.2\"` at the top to use it.", imp.interface)
                } else {
                    name_fix(&imp.interface, self.ont.interfaces.keys().map(String::as_str))
                };
                self.error("unknown_interface", &at, format!("`{}` isn't an interface.", imp.interface), fix);
                continue;
            };
            if self.ont.is_0_2() {
                self.implements_0_2(t, imp, interface, &at);
            }
            let mapped = |name: &str| imp.map.get(name).map(String::as_str).unwrap_or(name).to_string();
            for (name, p) in &interface.properties {
                let own = mapped(name);
                match t.properties.get(&own) {
                    Some(q) => {
                        let have = self.declared_ty(&q.ty, q.of.as_deref(), &q.values);
                        let want = self.declared_ty(&p.ty, p.of.as_deref(), &p.values);
                        if !self.compatible(&have, &want) {
                            self.error(
                                "interface_type_mismatch",
                                &at,
                                format!("`{own}` is {}, but `{}` wants {} for `{name}`.", have.describe(), imp.interface, want.describe()),
                                "Make the types match.",
                            );
                        }
                    }
                    None => self.error(
                        "interface_member_missing",
                        &at,
                        format!("`{}` needs a property `{name}`, and this type has no `{own}`.", imp.interface),
                        format!("Add it, or name your own property with `map: {{ {name}: your_property }}`."),
                    ),
                }
            }
            for name in interface.links.keys() {
                let own = mapped(name);
                if !t.links.contains_key(&own) {
                    self.error(
                        "interface_member_missing",
                        &at,
                        format!("`{}` needs a link `{name}`.", imp.interface),
                        format!("Add it, or name your own link with `map: {{ {name}: your_link }}`."),
                    );
                }
            }
            for (name, f) in &interface.functions {
                let own = mapped(name);
                match t.functions.get(&own) {
                    Some(g) => {
                        let have = self.declared_ty(&g.returns, g.of.as_deref(), &[]);
                        let want = self.declared_ty(&f.returns, f.of.as_deref(), &[]);
                        if !self.compatible(&have, &want) {
                            self.error(
                                "interface_type_mismatch",
                                &at,
                                format!("`{own}` returns {}, but `{}` wants {}.", have.describe(), imp.interface, want.describe()),
                                "Make the types match.",
                            );
                        }
                    }
                    None => self.error(
                        "interface_member_missing",
                        &at,
                        format!("`{}` needs a function `{name}`.", imp.interface),
                        format!("Add it, or name your own function with `map: {{ {name}: your_function }}`."),
                    ),
                }
            }
            for name in &interface.actions {
                let own = mapped(name);
                if !t.actions.contains_key(&own) {
                    self.error(
                        "interface_member_missing",
                        &at,
                        format!("`{}` needs an action `{name}`.", imp.interface),
                        format!("Add it, or name your own action with `map: {{ {name}: your_action }}`."),
                    );
                }
            }
        }
    }

    pub(super) fn aliases(&self) {
        // Metrics and object types share one pool across the ontology; anything else only clashes
        // with its own kind on its own type.
        let mut global: HashMap<String, String> = HashMap::new();
        let mut global_alias = |alias: &str, owner: String, at: &str| {
            let key = alias.to_lowercase();
            if let Some(other) = global.get(&key) {
                if other != &owner {
                    self.error(
                        "alias_clash",
                        at,
                        format!("The alias `{alias}` points at both {other} and {owner}."),
                        "The same word must mean one thing. Keep it on whichever it really means, and remove it from the other.",
                    );
                }
            } else {
                global.insert(key, owner);
            }
        };
        for (ty, t) in &self.ont.object_types {
            for alias in &t.aliases {
                global_alias(alias, ty.clone(), &format!("object_types.{ty}.aliases"));
            }
            for (name, f) in &t.functions {
                if f.over == "set" {
                    for alias in &f.aliases {
                        global_alias(alias, format!("{ty}.{name}"), &format!("object_types.{ty}.functions.{name}.aliases"));
                    }
                }
            }
        }
        for (ty, t) in &self.ont.object_types {
            let sections: [(&str, Vec<(&String, &Vec<String>)>); 5] = [
                ("properties", t.properties.iter().map(|(k, v)| (k, &v.aliases)).collect()),
                ("links", t.links.iter().map(|(k, v)| (k, &v.aliases)).collect()),
                ("functions", t.functions.iter().filter(|(_, v)| v.over != "set").map(|(k, v)| (k, &v.aliases)).collect()),
                ("rules", t.rules.iter().map(|(k, v)| (k, &v.aliases)).collect()),
                ("actions", t.actions.iter().map(|(k, v)| (k, &v.aliases)).collect()),
            ];
            for (section, items) in sections {
                let mut seen: HashMap<String, &String> = HashMap::new();
                for (name, aliases) in items {
                    for alias in aliases {
                        if let Some(other) = seen.insert(alias.to_lowercase(), name)
                            && other != name
                        {
                            self.error(
                                "alias_clash",
                                &format!("object_types.{ty}.{section}.{name}.aliases"),
                                format!("The alias `{alias}` points at both `{other}` and `{name}`."),
                                "The same word must mean one thing. Keep it on whichever it really means, and remove it from the other.",
                            );
                        }
                    }
                }
            }
        }
    }

    pub(super) fn interfaces_and_documents(&self) {
        for (name, i) in &self.ont.interfaces {
            for (pname, p) in &i.properties {
                self.property_shape(p, &format!("interfaces.{name}.properties.{pname}"));
            }
        }
        for (name, kind) in &self.ont.documents {
            self.requirement_names(&kind.read, &format!("documents.kinds.{name}.read"));
        }
    }
}
