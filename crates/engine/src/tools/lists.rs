//! Lists of records and the numbers over them: `query` and `metric`, with their filters and order.

use super::*;

/// Only the records `ids` names, by the id in each one's address after its type, as a set someone picked is opened.
/// The guard still decides which of them come back, so naming a hidden record shows and counts nothing.
fn ids_sql(args: &Value) -> Result<Option<String>, Refusal> {
    let Some(ids) = args.get("ids").filter(|v| !v.is_null()) else { return Ok(None) };
    let Some(ids) = ids.as_array().filter(|ids| ids.iter().all(Value::is_string)) else {
        return Err(Refusal::new("bad_ids", "`ids` is a list of record ids.", "Give `ids` as a list of ids, such as [\"erp:1492\"]."));
    };
    if ids.len() > MOST_IDS {
        return Err(Refusal::new("too_many_ids", format!("A query can name at most {MOST_IDS} records by id."), "Name fewer records, or use a filter."));
    }
    if let Some(long) = ids.iter().filter_map(Value::as_str).map(|id| id.chars().count()).find(|n| *n > LONGEST_ID) {
        return Err(Refusal::new(
            "id_too_long",
            format!("A record's id is at most {LONGEST_ID} characters, and one in `ids` is {long}."),
            "Give each id as the record's address shows it after the type, such as erp:1492 for Supplier/erp:1492.",
        ));
    }
    let listed: Vec<String> = ids.iter().filter_map(Value::as_str).map(text).collect();
    Ok(Some(if listed.is_empty() { "FALSE".to_string() } else { format!("r._id IN ({})", listed.join(", ")) }))
}

/// Signals `s` in order of what they say is wrong, the worst first.
pub(super) const WORST: &str = "array_position(ARRAY['high', 'medium', 'low'], s.severity)";

/// The records one step of a set's links leads to, worked out once before the next step uses them. Left to plan the
/// steps together, Postgres can visit each step again for every record of the one after, and three steps from a
/// signal take longer than a query may.
fn hop_sql(ids: &str) -> String {
    format!("r._id IN (WITH hop AS MATERIALIZED ({ids}) SELECT * FROM hop)")
}

pub(super) fn query_definition() -> Value {
    json!({
        "name": "query",
        "description": "Returns records of a type that match a CEL filter, with `total` saying how many match. Filters, `sort` and `fields` can all use a type's functions, named without brackets, as in filter `is_open && days_late > 0` with sort `days_late`, so ask for what you want here rather than opening records one by one. `fields` are CEL expressions on each record, such as `order.supplier.name` or `count(lines)`, and default to its key properties. A record you can't read doesn't come back, and a value you can't read comes back as {\"withheld\": true}, which is not the same as empty. A list of over 100 items comes back as {\"first\": [...], \"more\": true}, so use `count` or `linked` for the rest.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "type": { "type": "string" },
                "filter": { "type": "string", "description": "CEL, as in status == 'pending' && placed_on >= date(\"2026-07-01\") && supplier == record(\"Supplier/erp:1492\")" },
                "fields": { "type": "array", "items": { "type": "string" }, "description": "Defaults to the type's key properties. An empty list gives only each record's title." },
                "sort": { "type": "string", "description": "A CEL expression to sort by. Empty values come last." },
                "descending": { "type": "boolean" },
                "limit": { "type": "integer", "description": "At most 200. Defaults to 50. 0 gives only the total." },
                "offset": { "type": "integer" },
                "via": {
                    "type": "object",
                    "description": "Only the records a link leads to from a set of others: `type`, `filter` and `ids` pick that set, and `link` is followed from each of them, as in {\"type\": \"PortCall\", \"filter\": \"arrived_on >= date(\\\"2026-01-01\\\")\", \"link\": \"vessel\"} to get those calls' vessels. The link `Document.about` leads from any records to the documents filed on them, and `Document.mentions` to those that name them, both with type `Document`. `via` can hold another `via`, up to six links in all.",
                    "properties": {
                        "type": { "type": "string" },
                        "filter": { "type": "string" },
                        "link": { "type": "string" },
                        "flagged": { "type": "string" },
                        "ids": { "type": "array", "items": { "type": "string" } },
                        "text": { "type": "string" },
                        "via": { "type": "object" }
                    },
                    "required": ["type", "link"]
                },
                "flagged": { "type": "string", "description": "Only records a flag rule of this type is open on, named as in the catalog, such as `overdue`." },
                "signals": { "type": "boolean", "description": "Also give each record's open signals, the worst first." },
                "text": { "type": "string", "description": "Only records whose title, key properties or identifiers contain this text, ignoring case, such as part of a name or a number." },
                "ids": { "type": "array", "items": { "type": "string" }, "description": "Only these records, by the id in their address after the type, such as [\"erp:1492\"] for Supplier/erp:1492. One you can't read is left out, like any other." }
            },
            "required": ["type"]
        }
    })
}

pub(super) fn metric_definition() -> Value {
    json!({
        "name": "metric",
        "description": "Runs a metric named Type.function, such as OrderLine.lines_threatening_production. Every type also has Type.count, how many of its records there are. A filter narrows the records it covers, and group_by is a CEL expression, such as order.supplier, that gives one number per group. Groups come highest first, at most 100 of them, and `groups_total` says how many there are. Leave group_by out for a single total. A metric only counts records you may read, so mention that when you report the number.",
        "inputSchema": {
            "type": "object",
            "properties": { "name": { "type": "string" }, "filter": { "type": "string" }, "group_by": { "type": "string" } },
            "required": ["name"]
        }
    })
}

impl Engine<'_> {
    /// The fields asked for, which can be none, or the type's key properties when it isn't said.
    pub(super) fn fields_arg(args: &Value, t: &ObjectType) -> Vec<String> {
        match args.get("fields").and_then(Value::as_array) {
            Some(list) => list.iter().filter_map(Value::as_str).map(str::to_string).collect(),
            None => t.key_properties.clone(),
        }
    }

    pub(super) fn query(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let ty = string_arg(args, "type")?;
        self.readable_type(call, ty)?;
        let t = self.object_type(ty).expect("checked above");
        let (limit, offset) = Self::limits(args)?;
        let fields = Self::fields_arg(args, t);
        let wheres = self.set_wheres(call, ty, args)?;
        let mut found = self.list(
            call,
            Listing {
                ty,
                wheres,
                filter: optional_string(args, "filter"),
                fields,
                sort: optional_string(args, "sort"),
                descending: args.get("descending").and_then(Value::as_bool).unwrap_or(false),
                limit,
                offset,
            },
        )?;
        if args.get("signals").and_then(Value::as_bool).unwrap_or(false) {
            self.add_signals(call, ty, &mut found)?;
        }
        Ok(found)
    }

    /// Each listed record's open signals from its type's rules, the worst first: those the actor sees on the record
    /// itself, as the last refresh found them.
    fn add_signals(&mut self, call: &mut Call<'_>, ty: &str, found: &mut Value) -> Result<(), Refusal> {
        let signals = self.signals_sql(call, ty)?;
        let records = found["records"].as_array_mut().into_iter().flatten();
        let mut listed: HashMap<String, &mut Value> = records.filter_map(|r| Some((r["object"].as_str()?.split_once('/')?.1.to_string(), r))).collect();
        let ids: Vec<String> = listed.keys().cloned().collect();
        let rows = self.rows(
            &format!(
                "SELECT s.id, jsonb_agg(jsonb_build_object('rule', s.rule, 'severity', s.severity) ORDER BY {WORST}, s.rule)
                 FROM (SELECT DISTINCT r._id AS id, f.rule, f.severity {signals} AND r._id = ANY($1)) s GROUP BY s.id"
            ),
            &[&ids],
        )?;
        for row in &rows {
            if let Some(record) = listed.get_mut(row.get::<_, &str>(0)) {
                record["signals"] = row.get(1);
            }
        }
        Ok(())
    }

    /// The open signals of a type's rules that the actor sees, as the flag `f` and the record `r` it's on, for a question
    /// to go on from.
    pub(super) fn signals_sql(&mut self, call: &mut Call<'_>, ty: &str) -> Result<String, Refusal> {
        let (readable, hidden) = self.rule_reach(call, ty)?;
        let rules = &self.object_type(ty).expect("the caller checked").rules;
        let rules: Vec<String> = readable.iter().filter(|name| rules.get(*name).is_some_and(|r| r.kind == "flag")).map(|name| text(name)).collect();
        let held: Vec<String> = call.actor.clearance.compartments.iter().map(|c| text(c)).collect();
        Ok(format!(
            "FROM sepia.flags f
             LEFT JOIN sepia.merges m ON m.object_type = f.object_type AND m.from_id = f.object_id
             JOIN {target} r ON r._id = COALESCE(m.into_id, f.object_id)
             WHERE f.closed_at IS NULL AND f.kind = 'rule' AND f.object_type = {ty_text} AND r._level <= {level} AND f.level <= {level}
               AND f.compartments <@ ARRAY[{held}]::text[] AND f.rule = ANY(ARRAY[{rules}]::text[]){hidden}",
            target = table(ty),
            ty_text = text(ty),
            level = call.actor.clearance.level,
            held = held.join(", "),
            rules = rules.join(", "),
        ))
    }

    /// What picks a set's records out, apart from its filter: the link it was followed along, an open flag rule, words
    /// in its titles, and the records named by id. Every part reads only what the actor may, so a set carried from
    /// anywhere is read again here, at whoever holds it. `query`, `spread` and `export` all read a set this way.
    pub(crate) fn set_wheres(&mut self, call: &mut Call<'_>, ty: &str, args: &Value) -> Result<Vec<String>, Refusal> {
        let mut wheres = Vec::new();
        if let Some(via) = args.get("via").filter(|v| !v.is_null()) {
            let (to, ids) = self.via_ids(call, via, 1, ty)?;
            // An empty set of Sepia's own things leads nowhere, whatever type was asked for.
            if to != ty && !to.is_empty() {
                return Err(Refusal::new("wrong_type", format!("That link leads to {to}, not {ty}."), format!("Ask for type `{to}`.")));
            }
            wheres.push(hop_sql(&ids));
        }
        if let Some(rule) = optional_string(args, "flagged") {
            wheres.push(self.flagged_sql(call, ty, rule)?);
        }
        if let Some(text) = optional_string(args, "text").map(str::trim).filter(|s| !s.is_empty()) {
            wheres.push(self.text_sql(call, ty, text)?);
        }
        if let Some(ids) = ids_sql(args)? {
            wheres.push(ids);
        }
        Ok(wheres)
    }

    /// The records of a type an agent's trigger would give it: those that match its filter, and if `ids` is given,
    /// only those among them. Only records the actor may read, by a filter it may use, the same as `query`.
    pub(super) fn agent_candidates(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let ty = string_arg(args, "type")?;
        self.readable_type(call, ty)?;
        let (limit, offset) = Self::limits(args)?;
        let wheres = ids_sql(args)?.into_iter().collect();
        self.list(call, Listing { ty, wheres, filter: optional_string(args, "filter"), fields: Vec::new(), sort: None, descending: false, limit, offset })
    }

    /// The ids a link leads to from every record of a set, and the type they're of. Only records the actor may
    /// read make up the set, so a hidden record leads nowhere. A set can itself come from a link, as `via.via`. `wanted`
    /// is the type asked for, for a link that leads to records of several.
    pub(super) fn via_ids(&mut self, call: &mut Call<'_>, via: &Value, hop: usize, wanted: &str) -> Result<(String, String), Refusal> {
        if hop > MOST_HOPS {
            return Err(Refusal::new("too_many_hops", format!("A query can follow at most {MOST_HOPS} links."), "Follow fewer links."));
        }
        let from = string_arg(via, "type")?;
        let link = string_arg(via, "link")?;
        // A set of Sepia's own things, such as decisions, leads to the records they're about.
        if own_type(from).is_some() {
            let (to, ids) = self.own_via(call, &mut own::Owns::default(), via, hop, Some(wanted))?;
            let listed: Vec<String> = ids.iter().map(|id| text(id)).collect();
            let set = if listed.is_empty() { "SELECT NULL::text WHERE FALSE".to_string() } else { format!("SELECT unnest(ARRAY[{}]::text[])", listed.join(", ")) };
            return Ok((to, set));
        }
        self.readable_type(call, from)?;
        // Any record leads to the documents filed on it, or that mention it, by the name of the link from them.
        let to_documents = matches!(link, document_records::ABOUT | document_records::MENTIONS);
        let leads_to = match self.checker.member(from, link) {
            Mem::One(target) | Mem::Many(target) => target,
            _ if to_documents => "Document".to_string(),
            _ => return Err(Refusal::new("unknown_link", format!("{from} has no link `{link}`."), "Use a link from the type's catalog.")),
        };
        if leads_to == "Document" && !to_documents {
            return Err(Refusal::new(
                "unknown_link",
                format!("`{link}` leads to documents, which are followed by where they're filed."),
                format!("Follow `{}` for the documents filed on these records, or `{}` for the ones that mention them.", document_records::ABOUT, document_records::MENTIONS),
            ));
        }
        if !to_documents && !call.actor.clearance.covers(&self.checker.member_need(from, link)) {
            call.withheld.push(format!("{from}.{link}"));
            return Err(Refusal::new("withheld", format!("You can't follow `{link}` from {}.", from), "Follow a link you can read."));
        }
        let mut wheres = vec![format!("r._level <= {}", call.actor.clearance.level)];
        if let Some(filter) = optional_string(via, "filter") {
            wheres.push(self.filter_sql(call, from, filter)?);
        }
        if let Some(rule) = optional_string(via, "flagged") {
            wheres.push(self.flagged_sql(call, from, rule)?);
        }
        // A set can start from records named by id, such as the one record a dossier's count is on, or from words.
        if let Some(ids) = ids_sql(via)? {
            wheres.push(ids);
        }
        if let Some(text) = optional_string(via, "text").map(str::trim).filter(|s| !s.is_empty()) {
            wheres.push(self.text_sql(call, from, text)?);
        }
        if let Some(inner) = via.get("via").filter(|v| !v.is_null()) {
            let (to, ids) = self.via_ids(call, inner, hop + 1, from)?;
            if to != from && !to.is_empty() {
                return Err(Refusal::new("wrong_type", format!("The link before leads to {to}, not {from}."), format!("Start this step from `{to}`.")));
            }
            wheres.push(hop_sql(&ids));
        }
        let set = format!("SELECT r._id FROM {} r WHERE {}", table(from), wheres.join(" AND "));
        if let Some(documents) = Self::documents_of(link, from, &set) {
            return Ok(("Document".to_string(), documents));
        }
        let translator = Translator::new(&self.compiled.ontology, Mode::Guarded(call.actor.clearance.level), None, &self.next);
        translator.set_link_ids(from, link, &set).map_err(cant_translate)
    }

    /// A condition that holds where a flag rule is open. It's the rule's own `when`, read at the actor's clearance,
    /// so it finds the same records the flag list shows them. A rule they can't read is one that doesn't exist.
    fn flagged_sql(&self, call: &Call<'_>, ty: &str, rule: &str) -> Result<String, Refusal> {
        let unknown = || Refusal::new("unknown_rule", format!("{ty} has no flag rule `{rule}`."), "Use a rule from the type's catalog.");
        let when = self
            .object_type(ty)
            .and_then(|t| t.rules.get(rule))
            .filter(|r| r.kind == "flag")
            .and_then(|r| r.when.clone())
            .ok_or_else(unknown)?;
        if !call.actor.clearance.covers(&self.checker.member_need(ty, rule)) {
            return Err(unknown());
        }
        self.filter_sql(call, ty, &when)
    }

    /// A value to show for each record. A bare many link lists what the actor may read, and anything
    /// else that follows a link into a hidden record is withheld.
    pub(crate) fn field(&self, call: &Call<'_>, ty: &str, field: &str) -> Result<Column, Refusal> {
        let bare_link = self.is_many_link(ty, field);
        self.column(call, ty, "r", field, field, !bare_link)
    }

    /// A filter the actor sent, as a condition on the record `r`.
    pub(crate) fn filter_sql(&self, call: &Call<'_>, ty: &str, filter: &str) -> Result<String, Refusal> {
        self.condition(call, ty, filter, self.guarded(call, Some(Self::root(ty, "r"))))
    }

    /// As [`Self::filter_sql`], for a question that reads the whole set.
    pub(crate) fn joined_filter(&self, call: &Call<'_>, ty: &str, filter: &str, joins: &Joins) -> Result<String, Refusal> {
        self.condition(call, ty, filter, self.joined(call, ty, joins))
    }

    pub(super) fn condition(&self, call: &Call<'_>, ty: &str, filter: &str, translator: Translator<'_>) -> Result<String, Refusal> {
        let checked = self.usable(call, ty, filter, "filter")?;
        if !matches!(checked.ty, Ty::Bool | Ty::Null | Ty::Any) {
            return Err(Refusal::new("not_boolean", format!("A filter must be true or false, but this gives {}.", checked.ty.describe()), "Write a condition."));
        }
        let value = translator.translate(filter).map_err(cant_translate)?;
        Ok(format!("COALESCE({}, FALSE)", bool_sql(&value).map_err(cant_translate)?))
    }

    /// Records whose words a person would type to find one: the title, key properties and identifiers, where they're
    /// text the actor may read. A property they can't read is never searched, so a match can't give it away.
    fn text_sql(&self, call: &Call<'_>, ty: &str, text: &str) -> Result<String, Refusal> {
        let t = self.object_type(ty).expect("the caller checked");
        let mut names: Vec<&str> = Vec::new();
        for name in std::iter::once(t.title.as_str()).chain(t.key_properties.iter().map(String::as_str)).chain(t.identity.iter().flatten().map(String::as_str)) {
            let searchable = t.properties.get(name).is_some_and(|p| matches!(p.ty.as_str(), "string" | "enum"));
            if searchable && !names.contains(&name) && call.actor.clearance.covers(&self.checker.member_need(ty, name)) {
                names.push(name);
            }
        }
        if names.is_empty() {
            return Err(Refusal::new("cant_search", format!("{ty} has nothing you can search by text."), "Use a filter instead."));
        }
        // Their text is only ever compared, never a pattern, and it's escaped for the string it sits in.
        let asked = sepia_search::folded(&format!("'{}'", crate::text::clean(text).replace('\'', "''")));
        let mut matches = Vec::new();
        for name in names {
            let value = self.guarded(call, Some(Self::root(ty, "r"))).translate(name).map_err(cant_translate)?;
            let column = single_column(&value).map_err(cant_translate)?;
            matches.push(format!("position({asked} in {}) > 0", sepia_search::folded(&format!("({column})::text"))));
        }
        Ok(format!("({})", matches.join(" OR ")))
    }

    pub(super) fn list(&mut self, call: &mut Call<'_>, listing: Listing<'_>) -> Result<Value, Refusal> {
        let ty = listing.ty;
        let t = self.object_type(ty).expect("the caller checked");
        let joins = Joins::default();
        let guard = format!("r._level <= {}", call.actor.clearance.level);
        let mut wheres = vec![guard.clone()];
        wheres.extend(listing.wheres);
        if let Some(filter) = listing.filter {
            wheres.push(self.joined_filter(call, ty, filter, &joins)?);
        }
        let mut key = "NULL::text".to_string();
        let mut lead = "NULL::bigint";
        if let Some(sort) = listing.sort {
            let checked = self.usable(call, ty, sort, "sort")?;
            // Linked records are put in order by the titles they're shown by, as far as the actor may read them.
            let titled = match &checked.ty {
                Ty::Rec(linked) => self.object_type(linked).map(|to| format!("{sort}.{}", to.title)).filter(|path| self.usable(call, ty, path, "sort").is_ok()),
                _ => None,
            };
            let value = self.joined(call, ty, &joins).translate(titled.as_deref().unwrap_or(sort)).map_err(cant_translate)?;
            // Text that starts with a number goes by that number first, so 2 comes before 10.
            if matches!(value, V::Scalar { kind: Kind::Text, .. }) {
                lead = "substring((k)::text FROM '^[0-9]{1,18}')::bigint";
            }
            key = single_column(&value).map_err(cant_translate)?;
        }
        let mut columns = vec![self.column(call, ty, "r", "title", &t.title, true)?];
        // What several columns are made of is worked out once for each record of the page.
        let shared = Shared::default();
        for field in &listing.fields {
            let bare_link = self.is_many_link(ty, field);
            columns.push(self.column_beside(call, ty, field, field, !bare_link, &shared)?);
        }
        let shared = shared.sql();
        let select: String = Self::select_list(&columns).into_iter().map(|c| format!(", {c}")).collect();
        let target = table(ty);
        let wheres = wheres.join(" AND ");
        let from = format!("{target} r{}", joins.sql());
        let (limit, offset) = (listing.limit, listing.offset);
        // Telling which records a condition or an order picks means reading them all, so that's done once, for the page
        // and the count together. Without either, a page is the next few ids, and doesn't wait for the rest.
        let picking = listing.filter.is_some() || listing.sort.is_some();
        let rows = if limit == 0 {
            Vec::new()
        } else if picking {
            let (direction, unled) = if listing.descending { ("DESC", "FIRST") } else { ("ASC", "LAST") };
            // Records alike in what they're sorted by go by their ids, erp:2 before erp:10.
            self.rows(
                &format!(
                    "WITH picked AS MATERIALIZED (SELECT r._id, {key} AS k FROM {from} WHERE {wheres}),
                          page AS MATERIALIZED (SELECT _id, row_number() OVER (ORDER BY k IS NULL, {lead} {direction} NULLS {unled}, k {direction}, length(_id), _id) AS at
                                                FROM picked ORDER BY at LIMIT {limit} OFFSET {offset})
                     SELECT r._id, (SELECT count(*) FROM picked){select} FROM page JOIN {target} r ON r._id = page._id AND {guard}{shared}
                     ORDER BY page.at"
                ),
                &[],
            )?
        } else if shared.is_empty() {
            self.rows(&format!("SELECT r._id, NULL::bigint{select} FROM {from} WHERE {wheres} ORDER BY r._id LIMIT {limit} OFFSET {offset}"), &[])?
        } else {
            self.rows(
                &format!(
                    "SELECT r._id, NULL::bigint{select} FROM (SELECT r.* FROM {from} WHERE {wheres} ORDER BY r._id LIMIT {limit} OFFSET {offset}) r{shared}
                     ORDER BY r._id"
                ),
                &[],
            )?
        };
        let mut records = Vec::new();
        for row in &rows {
            let id: String = row.get(0);
            let object = format!("{ty}/{id}");
            let mut values = Self::read_columns(call, &object, &columns, row, 2)?;
            let title = values.remove("title").unwrap_or(Value::Null);
            call.records.push(object.clone());
            records.push(json!({ "object": object, "title": title, "fields": values }));
        }
        // A short page already says how many there are.
        let shown = records.len() as i64;
        let total = match rows.first().and_then(|row| row.get::<_, Option<i64>>(1)) {
            Some(total) => total,
            None if shown < limit && (shown > 0 || offset == 0) => offset + shown,
            None => self.rows(&format!("SELECT count(*) FROM {from} WHERE {wheres}"), &[])?[0].get(0),
        };
        Ok(json!({ "type": ty, "total": total, "returned": records.len(), "records": records }))
    }

    pub(super) fn metric(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let name = string_arg(args, "name")?;
        let unknown = || Refusal::new("unknown_metric", format!("There's no metric `{name}` that you can read."), "Name it as Type.function. Use `search_model` to find metrics.");
        let (ty, function) = name.split_once('.').ok_or_else(unknown)?;
        if !self.can_read_type(call.actor, ty) {
            return Err(unknown());
        }
        let t = self.object_type(ty).expect("checked above");
        // Every type can count its records, so a board can show how many of anything there are, by any group, without
        // the model naming a metric for it. A metric the model calls `count` is used instead.
        let counting;
        let f = match t.functions.get(function).filter(|f| f.over == "set") {
            Some(f) => {
                if !call.actor.clearance.covers(&self.checker.member_need(ty, function)) {
                    call.withheld.push(name.to_string());
                    return Ok(json!({ "metric": name, "value": withheld() }));
                }
                f
            }
            None if function == "count" && !t.functions.contains_key("count") => {
                counting = Function { returns: "integer".into(), expression: "count(records)".into(), over: "set".into(), meaning: "How many of these records there are.".into(), ..Default::default() };
                &counting
            }
            None => return Err(unknown()),
        };
        // Every record it covers is read, so the links it follows are joined.
        let joins = Joins::default();
        let mut wheres = vec![format!("r._level <= {}", call.actor.clearance.level)];
        if let Some(filter) = optional_string(args, "filter") {
            wheres.push(self.joined_filter(call, ty, filter, &joins)?);
        }
        let target = table(ty);
        let mut result = json!({ "metric": name, "meaning": f.meaning, "counts_only_what_you_may_read": true });
        if let Some(unit) = &f.unit {
            result["unit"] = json!(unit);
        }
        let Some(group_by) = optional_string(args, "group_by") else {
            let records = ListV { from: format!("{target} r{}", joins.sql()), wheres, item: Self::root(ty, "r") };
            let translator = Translator::new(&self.compiled.ontology, Mode::Guarded(call.actor.clearance.level), None, &self.next).over_records(records);
            let value = translator.translate(&f.expression).map_err(cant_translate)?;
            let row = self.rows(&format!("SELECT {}", json_sql(&value).map_err(cant_translate)?), &[])?;
            result["value"] = row.first().and_then(|r| r.get::<_, Option<Value>>(0)).unwrap_or(Value::Null);
            return Ok(result);
        };
        let wheres = wheres.join(" AND ");
        let group = self.usable(call, ty, group_by, "group")?;
        let key = self.joined(call, ty, &joins).translate(group_by).map_err(cant_translate)?;
        if matches!(key, V::List(_)) {
            return Err(Refusal::new("bad_group", format!("`{group_by}` gives a list, so it can't group."), "Group by one value for each record."));
        }
        let mut key_sql = json_sql(&key).map_err(cant_translate)?;
        // A record whose group is hidden goes in a group that says so, because that's not the same as having none.
        let level = call.actor.clearance.level;
        if let Some(hidden) = reach_sql(&self.compiled.ontology, level, &call.hidden, Self::root(ty, "r"), group_by, &self.next).map_err(cant_translate)? {
            key_sql = format!("(CASE WHEN {hidden} THEN '{{\"withheld\": true}}'::jsonb ELSE {key_sql} END)");
        }
        // A group that's a record is shown by its title too, if the actor can read it.
        let title = match &group.ty {
            Ty::Rec(group_ty) => self.object_type(group_ty).map(|g| format!("{group_by}.{}", g.title)),
            _ => None,
        };
        let (title_sql, title_untrusted) = title.and_then(|text| self.title_for_group(call, ty, &text, &joins)).unwrap_or_else(|| ("NULL::jsonb".to_string(), false));
        let key_untrusted = self.is_untrusted(&group);
        // Each group holds its records' ids, so the metric only visits its own. Comparing every record
        // with every group's key would take as long as the two counts multiplied.
        let records = ListV {
            from: format!("unnest(g.ids) AS u(_id) JOIN {target} rec ON rec._id = u._id"),
            wheres: Vec::new(),
            item: Self::root(ty, "rec"),
        };
        let translator = Translator::new(&self.compiled.ontology, Mode::Guarded(call.actor.clearance.level), None, &self.next).over_records(records);
        let value = translator.translate(&f.expression).map_err(cant_translate)?;
        let sql = format!(
            "WITH m AS MATERIALIZED (SELECT r._id, {key_sql} AS k, {title_sql} AS t FROM {target} r{joined} WHERE {wheres}),
                  g AS MATERIALIZED (SELECT k, MIN(t::text)::jsonb AS t, array_agg(_id) AS ids FROM m GROUP BY k)
             SELECT g.k, g.t, {value} AS v, (SELECT count(*) FROM g) FROM g ORDER BY v DESC NULLS LAST, g.k LIMIT {LONGEST_LIST}",
            joined = joins.sql(),
            value = json_sql(&value).map_err(cant_translate)?,
        );
        let mut groups = Vec::new();
        let mut total = 0i64;
        for row in self.rows(&sql, &[])? {
            total = row.get(3);
            let group = row.get::<_, Option<Value>>(0).unwrap_or(Value::Null);
            if let (V::Rec { .. }, Some(object)) = (&key, group.as_str()) {
                call.records.push(object.to_string());
            }
            // A group that's withheld isn't text, so it isn't marked.
            let shown = if key_untrusted && !group.is_object() { untrusted(group) } else { group };
            let mut entry = json!({ "group": shown, "value": row.get::<_, Option<Value>>(2) });
            if let Some(title) = row.get::<_, Option<Value>>(1) {
                entry["title"] = if title_untrusted { untrusted(title) } else { title };
            }
            groups.push(entry);
        }
        result["groups"] = json!(groups);
        result["groups_total"] = json!(total);
        Ok(result)
    }
}
