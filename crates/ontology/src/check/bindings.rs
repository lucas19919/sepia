//! Where a type's records come from, and what a source's profile says of it.

use super::*;
use crate::diag::name_fix;
use crate::model::*;

impl Checker<'_> {
    pub(super) fn bindings_rules(&self) {
        let Some(b) = self.bindings else { return };
        self.source_levels(b);
        for (i, binding) in b.bindings.iter().enumerate() {
            self.binding(b, binding, &format!("bindings.bindings[{i}]"));
            if self.ont.object_types.contains_key(&binding.object_type) {
                self.source_floors(b, binding, &format!("bindings.bindings[{i}]"));
            }
        }
        for (ty, t) in &self.ont.object_types {
            let bound: Vec<&Binding> = b.bindings.iter().filter(|x| &x.object_type == ty).collect();
            let creates = self.ont.object_types.values().any(|o| {
                o.actions.values().any(|a| {
                    a.effects.iter().chain(a.on_done.iter()).any(|e| matches!(e, Effect::Create { ty: c, .. } if c == ty))
                })
            });
            if bound.is_empty() && !creates {
                self.warn(
                    "type_unbound",
                    &format!("object_types.{ty}"),
                    format!("{ty} has no binding and no action that creates it, so it stays empty."),
                    "Add a binding, or an action with `create`.",
                );
            }
            for (name, p) in &t.properties {
                let in_binding = bound.iter().any(|x| x.columns.contains_key(name));
                let set_by_action = t.actions.values().any(|a| {
                    a.effects.iter().chain(a.on_done.iter()).any(|e| match e {
                        Effect::Set(s) => s.contains_key(name),
                        _ => false,
                    })
                }) || self.ont.object_types.values().any(|o| {
                    o.actions.values().any(|a| {
                        a.effects.iter().any(|e| matches!(e, Effect::Create { ty: c, set, .. } if c == ty && set.contains_key(name)))
                    })
                });
                if p.required && !in_binding && !set_by_action {
                    self.warn(
                        "required_unbound",
                        &format!("object_types.{ty}.properties.{name}"),
                        format!("`{name}` is required, but no binding or action sets it."),
                        "Bind it, or make it optional.",
                    );
                }
                let filling: Vec<i64> =
                    bound.iter().filter_map(|x| x.columns.get(name).map(|c| c.priority.unwrap_or(x.priority))).collect();
                let tied = filling.iter().enumerate().any(|(i, a)| filling[i + 1..].contains(a));
                if tied && !t.identity.is_empty() {
                    self.warn(
                        "priority_tie",
                        &format!("object_types.{ty}.properties.{name}"),
                        format!("Several bindings fill `{name}` with the same priority, so the one listed first wins."),
                        "Give the binding you trust most a lower `priority`, on the binding or on this column.",
                    );
                }
            }
            if !bound.is_empty() {
                for key in &t.identity {
                    if let Some(missing) = key.iter().find(|p| !bound.iter().any(|x| x.columns.contains_key(*p))) {
                        self.warn(
                            "identity_unbound",
                            &format!("object_types.{ty}.identity"),
                            format!("The key [{}] can never match, because no binding fills `{missing}`.", key.join(", ")),
                            "Bind it in at least one binding, or remove this key.",
                        );
                    }
                }
            }
        }
    }

    /// The source a binding reads from.
    fn source_of(binding: &Binding) -> &str {
        binding.source.as_deref().or_else(|| binding.from.as_deref().and_then(|f| f.split('.').next())).unwrap_or_default()
    }

    pub(super) fn binding(&self, b: &Bindings, binding: &Binding, at: &str) {
        let Some(t) = self.ont.object_types.get(&binding.object_type) else {
            self.error(
                "unknown_target",
                at,
                format!("`{}` isn't an object type.", binding.object_type),
                name_fix(&binding.object_type, self.ont.object_types.keys().map(String::as_str)),
            );
            return;
        };
        let unknown_source = |source: &str, path: &str| {
            if !b.sources.contains_key(source) {
                self.error("unknown_source", path, format!("`{source}` isn't a source."), name_fix(source, b.sources.keys().map(String::as_str)));
            }
        };
        let query_only = || {
            if binding.where_clause.is_some() {
                self.error("where_with_query", &format!("{at}.where"), "`where` only goes with `from`.", "Put the condition in the query.");
            }
            if binding.incremental.is_some() {
                self.error(
                    "incremental_with_query",
                    &format!("{at}.incremental"),
                    "`incremental` only goes with `from`, because a query can read several tables.",
                    "Bind the table with `from`, or read it whole.",
                );
            }
        };
        match (&binding.from, &binding.query, &binding.source, binding.sources.is_empty()) {
            (Some(from), None, None, true) => unknown_source(from.split('.').next().unwrap_or_default(), &format!("{at}.from")),
            (None, Some(_), Some(source), true) => {
                unknown_source(source, &format!("{at}.source"));
                query_only();
            }
            (None, Some(_), None, false) => {
                let sat = format!("{at}.sources");
                if binding.sources.len() < 2 {
                    self.error("one_source_joined", &sat, "`sources` names the sources a query joins, so it needs two or more.", "Use `source` for a query over one source.");
                }
                for (i, source) in binding.sources.iter().enumerate() {
                    unknown_source(source, &sat);
                    if binding.sources[..i].contains(source) {
                        self.error("bad_value", &sat, format!("`{source}` is listed twice."), "List each source once.");
                    }
                    // A record's ID starts with its sources' names joined by `+`, then `:`, so a name can't hold either.
                    if source.contains(['+', ':']) {
                        self.error("bad_value", &sat, format!("`{source}` can't be joined, because its name holds `+` or `:`."), "Rename the source without them.");
                    }
                }
                query_only();
            }
            _ => self.error(
                "bad_binding_source",
                at,
                "A binding needs either `from`, or `source` and `query`, or `sources` and `query`.",
                "Use `from: source.schema.table`, `source` with a `query`, or `sources: [a, b]` with a `query` that joins them.",
            ),
        }
        let joined = !binding.sources.is_empty();
        if !joined && !binding.row_keys.is_empty() {
            self.error("row_keys_without_sources", &format!("{at}.row_keys"), "`row_keys` is for a binding over several sources.", "Remove it, or list the sources the query joins in `sources`.");
        }
        for source in binding.row_keys.keys() {
            if joined && !binding.sources.contains(source) {
                self.error("unknown_source", &format!("{at}.row_keys.{source}"), format!("`{source}` isn't one of this binding's sources."), name_fix(source, binding.sources.iter().map(String::as_str)));
            }
        }
        let mut written: Vec<(String, &str)> = Vec::new();
        written.extend(binding.query.as_deref().map(|text| (format!("{at}.query"), text)));
        written.extend(binding.where_clause.as_deref().map(|text| (format!("{at}.where"), text)));
        written.extend(binding.columns.iter().filter_map(|(name, column)| column.sql.as_deref().map(|text| (format!("{at}.columns.{name}.sql"), text))));
        written.extend(binding.links.iter().filter_map(|(name, link)| link.sql.as_deref().map(|text| (format!("{at}.links.{name}.sql"), text))));
        for (path, text) in written {
            if holds_a_statement_end(text) {
                self.error("several_statements", &path, "This has to be one statement, so it can't hold a `;`.", "Take the `;` out, or put it inside quotes if it's part of a value.");
            }
        }
        if !["source", "sepia"].contains(&binding.authority.as_str()) {
            self.error("bad_value", &format!("{at}.authority"), format!("`authority: {}` isn't allowed.", binding.authority), "Use `source` or `sepia`.");
        }
        if binding.mode == "live" {
            self.error("live_not_supported", &format!("{at}.mode"), "`mode: live` isn't in this version.", "Use `mode: copied`.");
        } else if binding.mode != "copied" {
            self.error("bad_value", &format!("{at}.mode"), format!("`mode: {}` isn't allowed.", binding.mode), "Use `copied`.");
        }
        for (name, column) in &binding.columns {
            let cat = format!("{at}.columns.{name}");
            let Some(p) = t.properties.get(name) else {
                self.error(
                    "unknown_target",
                    &cat,
                    format!("{} has no property `{name}`.", binding.object_type),
                    name_fix(name, t.properties.keys().map(String::as_str)),
                );
                continue;
            };
            match (&column.from, &column.sql) {
                (Some(_), Some(_)) => self.error("bad_column", &cat, "A column has `from` or `sql`, not both.", "Remove one."),
                (None, None) => self.error("bad_column", &cat, "A column needs `from` or `sql`.", "Add the source column, or a SQL expression."),
                _ => {}
            }
            if !column.map.is_empty() {
                if p.ty != "enum" {
                    self.error("map_without_enum", &cat, "`map` is for enum properties.", "Remove `map`, or make the property an enum.");
                }
                for value in column.map.values() {
                    if !p.values.contains(value) {
                        self.error(
                            "unknown_enum_value",
                            &cat,
                            format!("`{value}` isn't one of `{name}`'s values."),
                            name_fix(value, p.values.iter().map(String::as_str)),
                        );
                    }
                }
            }
            if p.ty == "money" && column.currency.is_none() && column.currency_from.is_none() {
                self.error(
                    "missing_currency",
                    &cat,
                    format!("`{name}` is money, so it needs a currency."),
                    "Add `currency: EUR`, or `currency_from` naming the column that holds each row's currency.",
                );
            }
            if column.currency.is_some() && column.currency_from.is_some() {
                self.error("bad_column", &cat, "A column has `currency` or `currency_from`, not both.", "Remove one.");
            }
            if p.ty != "money" && (column.currency.is_some() || column.currency_from.is_some()) {
                self.error("bad_column", &cat, format!("`{name}` isn't money, so it has no currency."), "Remove it, or make the property money.");
            }
            if let Some(a) = &column.authority
                && !["source", "sepia"].contains(&a.as_str())
            {
                self.error("bad_value", &cat, format!("`authority: {a}` isn't allowed."), "Use `source` or `sepia`.");
            }
            if let Some(source) = &column.source {
                if !joined {
                    self.error("column_source_without_sources", &format!("{cat}.source"), "A column only names its source in a binding over several sources.", "Remove `source`: this binding reads one source.");
                } else if !binding.sources.contains(source) {
                    self.error("unknown_source", &format!("{cat}.source"), format!("`{source}` isn't one of this binding's sources."), name_fix(source, binding.sources.iter().map(String::as_str)));
                } else if !binding.row_keys.contains_key(source) {
                    self.error(
                        "missing_row_key",
                        &format!("{at}.row_keys"),
                        format!("`{name}` comes from `{source}`, but `row_keys` doesn't say which of the query's columns holds `{source}`'s key for the row."),
                        format!("Add `{source}: <column>` to `row_keys`, so the value can say which row it came from."),
                    );
                }
            }
        }
        for (name, link) in &binding.links {
            let lat = format!("{at}.links.{name}");
            let columns = &link.columns;
            match self.member(&binding.object_type, name) {
                Mem::One(target) | Mem::Many(target) => {
                    if let Some(on) = &link.on {
                        self.link_on(b, binding, name, &target, on, &lat);
                        continue;
                    }
                    if joined {
                        self.error(
                            "link_from_joined",
                            &lat,
                            "A row joined from several sources holds no one source's keys, so a link from it is matched on a property.",
                            format!("Add `on` naming the property of {target} this column holds."),
                        );
                        continue;
                    }
                    // A link's columns hold the key of the target's binding from the same source, in order.
                    let source = Self::source_of(binding);
                    let targets: Vec<&Binding> = b.bindings.iter().filter(|x| x.object_type == target).collect();
                    match targets.iter().find(|x| Self::source_of(x) == source) {
                        Some(tb) if tb.source_key.len() != columns.len() => self.error(
                            "link_key_mismatch",
                            &lat,
                            format!("This gives {} column(s), but {target}'s `source_key` has {}.", columns.len(), tb.source_key.len()),
                            "List one column per part of the target's `source_key`, in the same order.",
                        ),
                        None if !targets.is_empty() => self.error(
                            "link_other_source",
                            &lat,
                            format!("This link's column holds a key from `{source}`, but {target} has no binding from `{source}`."),
                            format!("Bind {target} from `{source}`, match the link `on` one of {target}'s properties, or bind it where {target}'s keys are held."),
                        ),
                        _ => {}
                    }
                }
                _ => self.error(
                    "unknown_target",
                    &lat,
                    format!("{} has no link `{name}`.", binding.object_type),
                    name_fix(name, self.member_names(&binding.object_type).iter().map(String::as_str)),
                ),
            }
        }
    }

    /// The target's properties a link is matched `on`, in any binding.
    pub(super) fn link_on_properties(&self, ty: &str, link: &str) -> Vec<String> {
        let Some(b) = self.bindings else { return Vec::new() };
        let mut on: Vec<String> = b
            .bindings
            .iter()
            .filter(|x| x.object_type == ty)
            .filter_map(|x| x.links.get(link).and_then(|l| l.on.clone()))
            .collect();
        on.sort();
        on.dedup();
        on
    }

    /// A link matched on a property of its target: a `one` link bound by its own name, on a property the target has,
    /// that some binding fills.
    fn link_on(&self, b: &Bindings, binding: &Binding, name: &str, target: &str, on: &str, lat: &str) {
        match self.ont.object_types.get(&binding.object_type).and_then(|t| t.links.get(name)) {
            None => {
                self.error(
                    "link_on_inverse",
                    lat,
                    format!("`{name}` is the other end of a link, and only a link bound by its own name can be matched `on` a property."),
                    format!("Bind it from {target}, by the link's own name, with `on` naming one of {}'s properties.", binding.object_type),
                );
                return;
            }
            Some(l) if l.cardinality != "one" => {
                self.error(
                    "link_on_many",
                    lat,
                    format!("`{name}` is a `many` link, and only a `one` link can be matched `on` a property."),
                    "Bind it from the other end, or make it a `one` link.",
                );
                return;
            }
            Some(_) => {}
        }
        let Some(property) = self.ont.object_types.get(target).and_then(|t| t.properties.get(on)) else {
            let names: Vec<String> = self.ont.object_types.get(target).map(|t| t.properties.keys().cloned().collect()).unwrap_or_default();
            self.error("unknown_property", &format!("{lat}.on"), format!("{target} has no property `{on}`."), name_fix(on, names.iter().map(String::as_str)));
            return;
        };
        if property.ty == "money" {
            self.error(
                "bad_link_binding",
                &format!("{lat}.on"),
                format!("`{on}` is money, and a link can't be matched on an amount."),
                "Match it on a property that identifies the record, such as a number or a code.",
            );
            return;
        }
        if !b.bindings.iter().any(|x| x.object_type == target && x.columns.contains_key(on)) {
            self.warn(
                "link_never_matches",
                &format!("{lat}.on"),
                format!("No binding fills {target}'s `{on}`, so this link never finds a record."),
                format!("Bind `{on}` in one of {target}'s bindings, or match on another property."),
            );
        }
    }

    pub(super) fn profiles_rules(&self) {
        for (system, p) in self.profiles {
            self.profile_meets(system, p);
            let at = format!("connectors.{system}");
            if !p.level.is_empty() && !self.ont.levels.contains(&p.level) {
                self.error(
                    "unknown_level",
                    &format!("{at}.security.level"),
                    format!("`{}` isn't a security level.", p.level),
                    name_fix(&p.level, self.ont.levels.iter().map(String::as_str)),
                );
            }
            for (name, op) in &p.operations {
                for (pname, param) in &op.params {
                    if !PRIMITIVES.contains(&param.ty.as_str()) {
                        self.error(
                            "unknown_type",
                            &format!("{at}.operations.{name}.params.{pname}"),
                            format!("`{}` isn't a parameter type.", param.ty),
                            name_fix(&param.ty, PRIMITIVES),
                        );
                    }
                }
            }
        }
    }
}
