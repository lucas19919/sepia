//! One record: opening it, its links, its history and working out one of its values.

use super::*;

pub(super) fn open_definition() -> Value {
    json!({
        "name": "open",
        "description": "Returns one record: its properties, links, open flags, what's in progress on it, and the actions you may run, saying whether each is allowed right now and how many eyes it needs. Before running one, use prepare_action.",
        "inputSchema": { "type": "object", "properties": { "object": record_param() }, "required": ["object"] }
    })
}

pub(super) fn linked_definition() -> Value {
    json!({
        "name": "linked",
        "description": "Follows a link from a record, or a function that gives a list of records, such as open_orders, and returns the records at the other end, optionally filtered with CEL.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "object": record_param(),
                "link": { "type": "string" },
                "filter": { "type": "string" },
                "fields": { "type": "array", "items": { "type": "string" } },
                "limit": { "type": "integer" },
                "offset": { "type": "integer" }
            },
            "required": ["object", "link"]
        }
    })
}

pub(super) fn history_definition() -> Value {
    json!({
        "name": "history",
        "description": "Returns a record's past values, newest first, optionally for one property or link. It returns at most 100, and `more_changes` says if there are older ones.",
        "inputSchema": { "type": "object", "properties": { "object": record_param(), "property": { "type": "string" } }, "required": ["object"] }
    })
}

pub(super) fn compute_definition() -> Value {
    json!({
        "name": "compute",
        "description": "Runs one function on one record. A function that follows a link into a record you can't read comes back as {\"withheld\": true}.",
        "inputSchema": { "type": "object", "properties": { "object": record_param(), "function": { "type": "string" } }, "required": ["object", "function"] }
    })
}

impl Engine<'_> {
    /// A record's title, as the actor may read it, so a list of runs or flags can say what each is about.
    pub(crate) fn title_of(&mut self, call: &mut Call<'_>, ty: &str, id: &str) -> Result<Value, Refusal> {
        let Some(t) = self.object_type(ty) else { return Ok(Value::Null) };
        let object = format!("{ty}/{id}");
        let column = self.column(call, ty, "r", "title", &t.title, true)?;
        let mut value = self.select_one(call, ty, id, &object, std::slice::from_ref(&column))?;
        Ok(value.remove("title").unwrap_or(Value::Null))
    }

    /// The titles of many records, by the `Type/id` each was asked for by, as `title_of` reads one, a trip for each type.
    /// A record merged into another is named by the one it's part of now. One the actor can't read isn't in it.
    pub(crate) fn titles_by_object(&mut self, call: &mut Call<'_>, objects: &[String]) -> Result<HashMap<String, Value>, Refusal> {
        let mut by_type: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        for (ty, id) in objects.iter().filter_map(|object| object.split_once('/')) {
            by_type.entry(ty).or_default().insert(id);
        }
        let level = call.actor.clearance.level as i32;
        let mut out = HashMap::new();
        for (ty, ids) in by_type {
            let Some(t) = self.object_type(ty).filter(|_| self.can_read_type(call.actor, ty)) else { continue };
            let columns = [self.column(call, ty, "r", "title", &t.title, true)?];
            let select: String = Self::select_list(&columns).into_iter().map(|c| format!(", {c}")).collect();
            let ids: Vec<&str> = ids.into_iter().collect();
            let rows = self.rows(
                &format!(
                    "SELECT x.id, r._id{select} FROM unnest($1::text[]) AS x(id) LEFT JOIN sepia.merges m ON m.object_type = $2 AND m.from_id = x.id
                     JOIN {} r ON r._id = COALESCE(m.into_id, x.id) AND r._level <= $3",
                    table(ty)
                ),
                &[&ids, &ty, &level],
            )?;
            for row in &rows {
                let mut read = Self::read_columns(call, &format!("{ty}/{}", row.get::<_, &str>(1)), &columns, row, 2)?;
                out.insert(format!("{ty}/{}", row.get::<_, &str>(0)), read.remove("title").unwrap_or(Value::Null));
            }
        }
        Ok(out)
    }

    pub(crate) fn select_one(&mut self, call: &mut Call<'_>, ty: &str, id: &str, object: &str, columns: &[Column]) -> Result<Map<String, Value>, Refusal> {
        let select = Self::select_list(columns);
        if select.is_empty() {
            return Self::read_nothing(call, object, columns);
        }
        let level = call.actor.clearance.level as i32;
        let sql = format!("SELECT {} FROM {} r WHERE r._id = $1 AND r._level <= $2", select.join(", "), table(ty));
        let rows = self.rows(&sql, &[&id, &level])?;
        let row = rows.first().ok_or_else(Refusal::not_found)?;
        Self::read_columns(call, object, columns, row, 0)
    }

    pub(super) fn read_nothing(call: &mut Call<'_>, object: &str, columns: &[Column]) -> Result<Map<String, Value>, Refusal> {
        let mut out = Map::new();
        for c in columns {
            call.withheld.push(format!("{object}.{}", c.name));
            out.insert(c.name.clone(), withheld());
        }
        Ok(out)
    }

    pub(super) fn open_record(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let (ty, id) = self.visible(call, string_arg(args, "object")?)?;
        let id = id.as_str();
        let object = format!("{ty}/{id}");
        let object = object.as_str();
        let t = self.object_type(ty).expect("visible checked");
        call.records.push(object.to_string());

        let mut properties = Vec::new();
        for name in t.properties.keys() {
            properties.push(self.column(call, ty, "r", name, name, true)?);
        }
        let mut functions = Vec::new();
        for name in &t.key_properties {
            if t.functions.contains_key(name) {
                functions.push(self.column(call, ty, "r", name, name, true)?);
            }
        }
        let title = self.column(call, ty, "r", "title", &t.title, true)?;
        let mut values = self.select_one(call, ty, id, object, std::slice::from_ref(&title))?;
        let title_value = values.remove("title").unwrap_or(Value::Null);
        let property_values = self.select_one(call, ty, id, object, &properties)?;
        let function_values = self.select_one(call, ty, id, object, &functions)?;
        let state = self.rows(&format!("SELECT _source_missing, _quarantined FROM {} WHERE _id = $1", table(ty)), &[&id])?;
        let (missing, quarantined): (bool, bool) = state.first().map(|r| (r.get(0), r.get(1))).unwrap_or((false, false));

        let links = self.open_links(call, ty, id, object)?;
        let flags = self.open_flags(call, ty, id)?;
        let actions = self.open_actions(call, ty, id)?;
        let proposals = self.proposals_on(call, ty, id)?;
        let mut out = json!({
            "object": object,
            "type": ty,
            "title": title_value,
            "source_missing": missing,
            "properties": property_values,
            "key_values": function_values,
            "links": links,
            "flags": flags,
            "proposals": proposals,
            "actions": actions,
            "other_functions": t.functions.iter()
                .filter(|(n, f)| f.over != "set" && !t.key_properties.contains(n) && call.actor.clearance.covers(&self.checker.member_need(ty, n)))
                .map(|(n, _)| n.clone())
                .collect::<Vec<_>>(),
        });
        // Its values are from the last sync that passed, because the newest row failed a rule.
        if quarantined {
            out["quarantined"] = json!(true);
        }
        self.provenance(call, ty, id, &mut out)?;
        Ok(out)
    }

    pub(super) fn open_links(&mut self, call: &mut Call<'_>, ty: &str, id: &str, object: &str) -> Result<Value, Refusal> {
        let mut links = Map::new();
        for name in self.checker.member_names(ty) {
            let target = match self.checker.member(ty, &name) {
                Mem::One(_) => {
                    let column = self.column(call, ty, "r", &name, &name, true)?;
                    let mut value = self.select_one(call, ty, id, object, std::slice::from_ref(&column))?;
                    links.insert(name.clone(), value.remove(&name).unwrap_or(Value::Null));
                    continue;
                }
                Mem::Many(target) => target,
                _ => continue,
            };
            if !call.actor.clearance.covers(&self.checker.member_need(ty, &name)) {
                call.withheld.push(format!("{object}.{name}"));
                links.insert(name.clone(), withheld());
                continue;
            }
            let root = Self::root(ty, "r");
            let value = self.guarded(call, Some(root)).translate(&name).map_err(cant_translate)?;
            let V::List(list) = value else { continue };
            let (count, first) = preview_sql(&list, LINK_PREVIEW).map_err(cant_translate)?;
            let level = call.actor.clearance.level as i32;
            let rows = self.rows(&format!("SELECT {count}, {first} FROM {} r WHERE r._id = $1 AND r._level <= $2", table(ty)), &[&id, &level])?;
            let row = rows.first().ok_or_else(Refusal::not_found)?;
            let shown: Value = row.get(1);
            if let Some(ids) = shown.as_array() {
                call.records.extend(ids.iter().filter_map(Value::as_str).map(str::to_string));
            }
            links.insert(name.clone(), json!({ "to": target, "count": row.get::<_, i64>(0), "first": shown }));
        }
        Ok(Value::Object(links))
    }

    /// Flags from rules are worked out as they're read, so they close when their condition stops being
    /// true. A flag is seen by actors who can read everything its rule reads, or the path that explains it, when it has
    /// one (evidence clearance per path), as the last refresh found it.
    pub(super) fn open_flags(&mut self, call: &mut Call<'_>, ty: &str, id: &str) -> Result<Value, Refusal> {
        let t = self.object_type(ty).expect("the caller checked");
        let ids = self.ids_of(ty, id)?;
        let level = call.actor.clearance.level as i32;
        let held: Vec<String> = call.actor.clearance.compartments.iter().cloned().collect();
        let mut flags = Vec::new();
        for (name, rule) in &t.rules {
            let Some(when) = rule.when.as_deref().filter(|_| rule.kind == "flag") else { continue };
            let mut seen = false;
            if call.actor.clearance.covers(&self.checker.member_need(ty, name)) {
                let column = self.column(call, ty, "r", name, when, true)?;
                if let Some(value) = column.value {
                    // One that reaches a record the actor can't read isn't seen this way.
                    let hidden = column.reach.unwrap_or_else(|| "FALSE".to_string());
                    let rows = self.rows(&format!("SELECT {value}, {hidden} FROM {} r WHERE r._id = $1", table(ty)), &[&id])?;
                    let Some(row) = rows.first() else { continue };
                    // Its condition no longer holds, whatever the last refresh found.
                    if row.get::<_, Option<Value>>(0) != Some(Value::Bool(true)) {
                        continue;
                    }
                    seen = !row.get::<_, bool>(1);
                }
            }
            let path_seen = self.path_seen(call);
            let stored = self.rows(
                &format!(
                    "SELECT f.evidence -> 'path' FROM sepia.flags f WHERE f.object_type = $1 AND f.object_id = ANY($2) AND f.rule = $3 AND f.kind = 'rule'
                     AND f.closed_at IS NULL AND f.level <= $4 AND f.compartments <@ $5 AND {path_seen} ORDER BY f.id LIMIT 1"
                ),
                &[&ty, &ids, &name, &level, &held],
            )?;
            let path: Option<Value> = stored.first().map(|r| r.get(0));
            if !seen && path.is_none() {
                continue;
            }
            let mut flag = json!({ "rule": name, "severity": rule.severity, "meaning": rule.meaning, "suggests": rule.suggests });
            if let Some(path) = path {
                call.records.extend(path.as_array().into_iter().flatten().filter_map(|s| s["object"].as_str()).filter_map(|o| o.split_once('/')).map(|(_, id)| id.to_string()));
                flag["path"] = path;
            }
            flags.push(flag);
        }
        flags.extend(self.raised_flags_on(call, ty, id)?);
        Ok(json!(flags))
    }

    /// How many eyes an action needs from this actor, before its values are known. With a map, it's the entry for
    /// the highest level at or below its own. With cases that depend on the values, it's the most any case asks.
    pub(crate) fn eyes_for(&self, call: &Call<'_>, ty: &str, name: &str) -> i64 {
        eyes_at_level(&self.compiled.ontology, ty, name, call.actor.clearance.level)
    }

    fn open_actions(&mut self, call: &mut Call<'_>, ty: &str, id: &str) -> Result<Value, Refusal> {
        let t = self.object_type(ty).expect("the caller checked");
        let mut actions = Vec::new();
        for (name, action) in &t.actions {
            if !call.actor.clearance.covers(&self.run_need(ty, name)) {
                continue;
            }
            let eyes = self.eyes_for(call, ty, name);
            let allowed = match action.allowed_if.as_deref() {
                None => json!(true),
                Some(condition) => self.allowed_now(ty, name, id, condition)?,
            };
            let mut entry = json!({ "action": name, "meaning": action.meaning, "use_when": action.use_when, "allowed_now": allowed, "eyes": eyes });
            if let Some(run) = self.run_in_progress(ty, id, name)? {
                entry["in_progress"] = json!(run);
                entry["allowed_now"] = json!(false);
            }
            actions.push(entry);
        }
        Ok(json!(actions))
    }

    /// `allowed_if` is worked out on the full data, and the actor only learns whether it passed.
    pub(super) fn allowed_now(&mut self, ty: &str, action: &str, id: &str, condition: &str) -> Result<Value, Refusal> {
        let t = self.object_type(ty).expect("the caller checked");
        let params = t.actions.get(action).map(|a| &a.params);
        let scope = Scope { ty: Some(ty), params, ..Default::default() };
        let checked = self.checker.expression(condition, scope, "allowed_if");
        *self.checker.diags.borrow_mut() = Default::default();
        let reads = checked.map(|(_, reads, _, _)| reads).unwrap_or_default();
        if reads.iter().any(|r| matches!(r, Read::Param { .. })) {
            return Ok(json!("depends on its parameters"));
        }
        let value = Translator::new(&self.compiled.ontology, Mode::Full, Some(Self::root(ty, "r")), &self.next)
            .translate(condition)
            .map_err(cant_translate)?;
        let sql = format!("SELECT COALESCE({}, FALSE) FROM {} r WHERE r._id = $1", bool_sql(&value).map_err(cant_translate)?, table(ty));
        let rows = self.rows(&sql, &[&id])?;
        Ok(json!(rows.first().map(|r| r.get::<_, bool>(0)).unwrap_or(false)))
    }

    pub(super) fn linked(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let link = string_arg(args, "link")?;
        let (ty, id) = self.visible(call, string_arg(args, "object")?)?;
        let id = id.as_str();
        let object = format!("{ty}/{id}");
        let object = object.as_str();
        let target = match self.checker.member(ty, link) {
            Mem::One(target) | Mem::Many(target) => target,
            _ => {
                // A function that gives records reads like a link, so a list such as open_orders opens the same way.
                let gives_records = self
                    .object_type(ty)
                    .and_then(|t| t.functions.get(link))
                    .filter(|f| f.returns == "list" && f.over != "set")
                    .and_then(|f| f.of.clone())
                    .filter(|of| self.compiled.ontology.object_types.contains_key(of));
                return match gives_records {
                    Some(target) => self.linked_by_function(call, args, ty, id, link, &target),
                    None => Err(Refusal::new("unknown_link", format!("{ty} has no link `{link}`."), "Use `open` to see the record's links.")),
                };
            }
        };
        if !call.actor.clearance.covers(&self.checker.member_need(ty, link)) {
            call.withheld.push(format!("{object}.{link}"));
            return Ok(json!({ "object": object, "link": link, "value": withheld() }));
        }
        // A link to documents leads to the ones filed on the record.
        if target == "Document" {
            let mut asked = args.clone();
            asked["type"] = json!(target);
            asked["via"] = json!({ "type": ty, "ids": [id], "link": document_records::ABOUT });
            return self.own_tool(call, "query", &asked).unwrap_or_else(|| Err(Refusal::not_found()));
        }
        // An empty one link and one into a hidden record must not look the same.
        if matches!(self.checker.member(ty, link), Mem::One(_)) {
            let column = self.column(call, ty, "r", link, link, true)?;
            let value = self.select_one(call, ty, id, object, std::slice::from_ref(&column))?;
            if value.get(link).is_some_and(Value::is_object) {
                return Ok(json!({ "object": object, "link": link, "value": withheld() }));
            }
        }
        let translator = Translator::new(&self.compiled.ontology, Mode::Guarded(call.actor.clearance.level), None, &self.next);
        let (_, ids) = translator.link_ids(ty, link, &text(id)).map_err(cant_translate)?;
        let t = self.object_type(&target).expect("links point at known types");
        let (limit, offset) = Self::limits(args)?;
        let fields = Self::fields_arg(args, t);
        call.records.push(object.to_string());
        self.list(
            call,
            Listing {
                ty: &target,
                wheres: vec![format!("r._id IN ({ids})")],
                filter: optional_string(args, "filter"),
                fields,
                sort: None,
                descending: false,
                limit,
                offset,
            },
        )
    }

    /// The records a function gives, listed like a link's. The function is worked out the same way `compute` does, so
    /// the same clearance applies, and each record it gives is checked again on the way out.
    fn linked_by_function(&mut self, call: &mut Call<'_>, args: &Value, ty: &str, id: &str, function: &str, target: &str) -> Result<Value, Refusal> {
        let object = format!("{ty}/{id}");
        let computed = self.compute(call, &json!({ "object": object, "function": function }))?;
        let value = &computed["value"];
        if value.get("withheld").is_some() {
            return Ok(json!({ "object": object, "link": function, "value": withheld() }));
        }
        let items = value.as_array().or_else(|| value["first"].as_array()).cloned().unwrap_or_default();
        let prefix = format!("{target}/");
        let ids: Vec<String> = items.iter().filter_map(Value::as_str).filter_map(|o| o.strip_prefix(prefix.as_str())).map(text).collect();
        let wheres = if ids.is_empty() { vec!["FALSE".to_string()] } else { vec![format!("r._id IN ({})", ids.join(", "))] };
        let t = self.object_type(target).expect("checked when the function was found");
        let (limit, offset) = Self::limits(args)?;
        let fields = Self::fields_arg(args, t);
        self.list(call, Listing { ty: target, wheres, filter: optional_string(args, "filter"), fields, sort: None, descending: false, limit, offset })
    }

    pub(super) fn history(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let (ty, id) = self.visible(call, string_arg(args, "object")?)?;
        let object = format!("{ty}/{id}");
        let object = object.as_str();
        let t = self.object_type(ty).expect("visible checked");
        call.records.push(object.to_string());
        // A merged record's past includes the records it replaced.
        let mut ids: Vec<String> = self.rows("SELECT from_id FROM sepia.merges WHERE object_type = $1 AND into_id = $2", &[&ty, &id])?.iter().map(|r| r.get(0)).collect();
        ids.push(id.clone());

        // Only what's in the model and the actor can read. A property since removed from the model has
        // no requirement left to check, so nothing says the actor may see it.
        let readable = |name: &str| call.actor.clearance.covers(&self.checker.member_need(ty, name));
        let mut allowed = vec!["source_missing".to_string(), "merged_from".to_string(), "merge_undone".to_string()];
        allowed.extend(t.properties.keys().filter(|n| readable(n)).cloned());
        allowed.extend(t.links.keys().filter(|n| readable(n)).map(|n| format!("link:{n}")));

        let only = optional_string(args, "property");
        let wanted = match only {
            None => allowed.clone(),
            Some(name) => {
                if !["source_missing", "merged_from", "merge_undone"].contains(&name) && matches!(self.checker.member(ty, name), Mem::Missing) {
                    return Err(Refusal::new("unknown_member", format!("{ty} has no `{name}`."), "Use `open` to see the record's properties and links."));
                }
                if !readable(name) {
                    call.withheld.push(format!("{object}.{name}"));
                    return Ok(json!({ "object": object, "property": name, "changes": withheld() }));
                }
                let stored = if t.links.contains_key(name) { format!("link:{name}") } else { name.to_string() };
                if !allowed.contains(&stored) {
                    return Err(Refusal::new(
                        "no_history",
                        format!("`{name}` has no history of its own on {ty}."),
                        "A function is worked out rather than stored. An inverse link's history is on the record that declares it.",
                    ));
                }
                vec![stored]
            }
        };
        // Nothing that changed while the record was above the actor shows, and it's left out before anything is counted,
        // so it can't make the history say there's more. They're read a page at a time until one more is kept.
        let levels = self.levels(ty, &id)?;
        let level = call.actor.clearance.level as i32;
        let mut changes = Vec::new();
        let (mut more, mut before) = (false, i64::MAX);
        'pages: loop {
            let rows = self.rows(
                &format!(
                    "SELECT h.property, h.old_value, h.new_value, COALESCE(h.at, s.started_at)::text, h.source, (extract(epoch FROM COALESCE(h.at, s.started_at)) * 1000000)::bigint, h.id
                     FROM sepia.history h LEFT JOIN sepia.syncs s ON s.id = h.sync_id
                     WHERE h.object_type = $1 AND h.object_id = ANY($2) AND h.property = ANY($3) AND h.id < $4 ORDER BY h.id DESC LIMIT {CHANGES_PAGE}",
                ),
                &[&ty, &ids, &wanted, &before],
            )?;
            for row in &rows {
                before = row.get(6);
                if !levels.readable(row.get(5), level) {
                    continue;
                }
                if changes.len() == MOST_CHANGES {
                    more = true;
                    break 'pages;
                }
                let stored: String = row.get(0);
                let mut old = row.get::<_, Option<Value>>(1).unwrap_or(Value::Null);
                let mut new = row.get::<_, Option<Value>>(2).unwrap_or(Value::Null);
                let name = match stored.strip_prefix("link:") {
                    Some(link) => {
                        old = self.linked_value(call, ty, link, old)?;
                        new = self.linked_value(call, ty, link, new)?;
                        link
                    }
                    None => {
                        if let Mem::Property(p) = self.checker.member(ty, &stored)
                            && holds_text(&p)
                        {
                            (old, new) = (untrusted(old), untrusted(new));
                        }
                        // Undoing a merge names the other record, which is its own again, so only a reader who may read it sees it.
                        if (stored == "merge_undone" || stored == "merged_from")
                            && let Some(other) = new.as_str().map(str::to_string)
                            && self.current_id(ty, &other)? != id
                        {
                            let other_id = self.current_id(ty, &other)?;
                            if self.rows(&format!("SELECT 1 FROM {} WHERE _id = $1 AND _level <= $2", table(ty)), &[&other_id, &level])?.is_empty() {
                                new = withheld();
                                call.withheld.push(format!("{object}.history"));
                            }
                        }
                        stored.as_str()
                    }
                };
                changes.push(json!({ "property": name, "from": old, "to": new, "at": row.get::<_, String>(3), "source": row.get::<_, Option<String>>(4) }));
            }
            if (rows.len() as i64) < CHANGES_PAGE {
                break;
            }
        }
        let mut out = json!({ "object": object, "changes": changes });
        if more {
            out["more_changes"] = json!(true);
        }
        if only.is_none() {
            let hidden = self.rows(
                "SELECT 1 FROM sepia.history h WHERE h.object_type = $1 AND h.object_id = ANY($2) AND NOT h.property = ANY($3) AND h.property <> '_level' LIMIT 1",
                &[&ty, &ids, &allowed],
            )?;
            // A change to a value the actor can't read isn't marked, because the mark would move when only that value
            // changed. The audit log still says something was left out, as the record's own history does.
            if !hidden.is_empty() {
                call.withheld.push(format!("{object}.history"));
            }
        }
        Ok(out)
    }

    /// A linked record's id from history, unless the actor can't read that record.
    pub(super) fn linked_value(&mut self, call: &mut Call<'_>, ty: &str, link: &str, id: Value) -> Result<Value, Refusal> {
        let Some(id) = id.as_str().map(str::to_string) else { return Ok(Value::Null) };
        let (Mem::One(target) | Mem::Many(target)) = self.checker.member(ty, link) else { return Ok(Value::Null) };
        let id = self.current_id(&target, &id)?;
        let level = call.actor.clearance.level as i32;
        let found = self.rows(&format!("SELECT 1 FROM {} WHERE _id = $1 AND _level <= $2", table(&target)), &[&id, &level])?;
        if found.is_empty() {
            return Ok(withheld());
        }
        let object = format!("{target}/{id}");
        call.records.push(object.clone());
        Ok(json!(object))
    }

    pub(super) fn compute(&mut self, call: &mut Call<'_>, args: &Value) -> Result<Value, Refusal> {
        let function = string_arg(args, "function")?;
        let (ty, id) = self.visible(call, string_arg(args, "object")?)?;
        let id = id.as_str();
        let object = format!("{ty}/{id}");
        let object = object.as_str();
        let t = self.object_type(ty).expect("visible checked");
        let Some(f) = t.functions.get(function) else {
            return Err(Refusal::new("unknown_function", format!("{ty} has no function `{function}`."), "Use `search_model` or `open` to see its functions."));
        };
        if f.over == "set" {
            return Err(Refusal::new("is_a_metric", format!("`{function}` is a metric, so it works on many records."), format!("Use `metric` with {ty}.{function}.")));
        }
        call.records.push(object.to_string());
        let column = self.column(call, ty, "r", function, function, true)?;
        let mut value = self.select_one(call, ty, id, object, std::slice::from_ref(&column))?;
        let mut out = json!({ "object": object, "function": function, "meaning": f.meaning, "returns": f.returns, "value": value.remove(function).unwrap_or(Value::Null) });
        if let Some(unit) = &f.unit {
            out["unit"] = json!(unit);
        }
        Ok(out)
    }
}
